//! How much one user's agents may ask for. Kept in memory: a restart resets
//! it, and a second token doesn't buy more.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::extract::{Extension, Request};
use axum::http::{header, HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use iskworks_core::UserId;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use super::auth::McpCaller;
use crate::error::{ErrorBody, ErrorEnvelope};

pub(crate) const REQUESTS_PER_MINUTE: u32 = 60;
pub(crate) const CONCURRENT_CALLS: usize = 2;
pub(crate) const SLOT_WAIT: Duration = Duration::from_secs(5);
pub(crate) const CALL_TIMEOUT: Duration = Duration::from_secs(20);
const IDLE: Duration = Duration::from_secs(600);

struct Usage {
    /// Requests left. Refills steadily up to a full minute's worth.
    tokens: f64,
    updated: Instant,
    slots: Arc<Semaphore>,
}

impl Usage {
    /// Someone holds or waits for a slot, so the entry must stay.
    fn in_use(&self) -> bool {
        Arc::strong_count(&self.slots) > 1
    }
}

#[derive(Default)]
struct Users {
    by_id: HashMap<UserId, Usage>,
    pruned: Option<Instant>,
}

impl Users {
    fn entry(&mut self, user: UserId, now: Instant) -> &mut Usage {
        self.by_id.entry(user).or_insert_with(|| Usage {
            tokens: f64::from(REQUESTS_PER_MINUTE),
            updated: now,
            slots: Arc::new(Semaphore::new(CONCURRENT_CALLS)),
        })
    }
}

#[derive(Default)]
pub(crate) struct McpLimits {
    users: Mutex<Users>,
}

impl McpLimits {
    /// Counts a request. `Err` is how long to wait before the next one.
    pub(crate) fn admit(&self, user: UserId, now: Instant) -> Result<(), Duration> {
        let per_second = f64::from(REQUESTS_PER_MINUTE) / 60.0;
        let mut users = self.users.lock().unwrap_or_else(PoisonError::into_inner);
        if users
            .pruned
            .is_none_or(|at| now.saturating_duration_since(at) >= IDLE)
        {
            users.pruned = Some(now);
            users.by_id.retain(|_, usage| {
                usage.in_use() || now.saturating_duration_since(usage.updated) < IDLE
            });
        }
        let usage = users.entry(user, now);
        let elapsed = now.saturating_duration_since(usage.updated).as_secs_f64();
        usage.tokens = (usage.tokens + elapsed * per_second).min(f64::from(REQUESTS_PER_MINUTE));
        usage.updated = now;
        if usage.tokens < 1.0 {
            return Err(Duration::from_secs_f64((1.0 - usage.tokens) / per_second));
        }
        usage.tokens -= 1.0;
        Ok(())
    }

    /// A place to run one tool call; `None` when none came free in time.
    pub(crate) async fn slot(&self, user: UserId) -> Option<OwnedSemaphorePermit> {
        let slots = {
            let mut users = self.users.lock().unwrap_or_else(PoisonError::into_inner);
            users.entry(user, Instant::now()).slots.clone()
        };
        tokio::time::timeout(SLOT_WAIT, slots.acquire_owned())
            .await
            .ok()?
            .ok()
    }
}

/// Runs inside the token check, and counts every request, not only calls.
pub(crate) async fn limit_requests(
    Extension(limits): Extension<Arc<McpLimits>>,
    Extension(caller): Extension<McpCaller>,
    request: Request,
    next: Next,
) -> Response {
    match limits.admit(caller.user.user_id, Instant::now()) {
        Ok(()) => next.run(request).await,
        Err(wait) => too_many(wait),
    }
}

fn too_many(wait: Duration) -> Response {
    let seconds = (wait.as_secs_f64().ceil() as u64).max(1);
    let mut response = (
        StatusCode::TOO_MANY_REQUESTS,
        Json(ErrorEnvelope {
            error: ErrorBody::new(
                "rate_limited",
                format!("Too many requests. Try again in {seconds}s."),
                true,
            ),
        }),
    )
        .into_response();
    response
        .headers_mut()
        .insert(header::RETRY_AFTER, HeaderValue::from(seconds));
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_minute_of_requests_then_one_a_second() {
        let limits = McpLimits::default();
        let (user, now) = (UserId::new(), Instant::now());
        for _ in 0..REQUESTS_PER_MINUTE {
            limits.admit(user, now).unwrap();
        }
        let wait = limits.admit(user, now).unwrap_err();
        assert!(wait <= Duration::from_secs(1) && wait > Duration::from_millis(900));
        limits
            .admit(UserId::new(), now)
            .expect("another user has their own");

        let later = now + Duration::from_millis(1001);
        limits.admit(user, later).unwrap();
        limits.admit(user, later).unwrap_err();
    }

    #[tokio::test]
    async fn idle_users_are_forgotten_unless_a_call_is_running() {
        let limits = McpLimits::default();
        let (idle, busy, now) = (UserId::new(), UserId::new(), Instant::now());
        limits.admit(idle, now).unwrap();
        limits.admit(busy, now).unwrap();
        let _running = limits.slot(busy).await.unwrap();
        limits.admit(UserId::new(), now + IDLE * 2).unwrap();
        let users = limits.users.lock().unwrap();
        assert!(!users.by_id.contains_key(&idle));
        assert!(users.by_id.contains_key(&busy));
    }

    #[tokio::test(start_paused = true)]
    async fn a_third_call_waits_then_gives_up() {
        let limits = McpLimits::default();
        let user = UserId::new();
        let first = limits.slot(user).await.unwrap();
        let _second = limits.slot(user).await.unwrap();
        let started = tokio::time::Instant::now();
        assert!(limits.slot(user).await.is_none());
        assert_eq!(started.elapsed().as_secs(), SLOT_WAIT.as_secs());
        drop(first);
        assert!(limits.slot(user).await.is_some());
    }
}
