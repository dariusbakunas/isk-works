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
/// Calls that cost far more than a lookup; see `call::is_heavy`.
pub(crate) const HEAVY_PER_MINUTE: u32 = 10;
pub(crate) const CONCURRENT_CALLS: usize = 2;
pub(crate) const SLOT_WAIT: Duration = Duration::from_secs(5);
pub(crate) const CALL_TIMEOUT: Duration = Duration::from_secs(20);
const IDLE: Duration = Duration::from_secs(600);

/// Refills steadily, up to a full minute's worth.
struct Bucket {
    per_minute: f64,
    left: f64,
    updated: Instant,
}

impl Bucket {
    fn full(per_minute: u32, now: Instant) -> Self {
        let per_minute = f64::from(per_minute);
        Self {
            per_minute,
            left: per_minute,
            updated: now,
        }
    }

    /// `Err` is how long to wait before the next one.
    fn take(&mut self, now: Instant) -> Result<(), Duration> {
        let per_second = self.per_minute / 60.0;
        let elapsed = now.saturating_duration_since(self.updated).as_secs_f64();
        self.left = (self.left + elapsed * per_second).min(self.per_minute);
        self.updated = now;
        if self.left < 1.0 {
            return Err(Duration::from_secs_f64((1.0 - self.left) / per_second));
        }
        self.left -= 1.0;
        Ok(())
    }
}

struct Usage {
    requests: Bucket,
    heavy: Bucket,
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
            requests: Bucket::full(REQUESTS_PER_MINUTE, now),
            heavy: Bucket::full(HEAVY_PER_MINUTE, now),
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
        let mut users = self.users.lock().unwrap_or_else(PoisonError::into_inner);
        if users
            .pruned
            .is_none_or(|at| now.saturating_duration_since(at) >= IDLE)
        {
            users.pruned = Some(now);
            users.by_id.retain(|_, usage| {
                usage.in_use() || now.saturating_duration_since(usage.requests.updated) < IDLE
            });
        }
        users.entry(user, now).requests.take(now)
    }

    /// The same for one heavy call, on top of `admit`.
    pub(crate) fn admit_heavy(&self, user: UserId, now: Instant) -> Result<(), Duration> {
        let mut users = self.users.lock().unwrap_or_else(PoisonError::into_inner);
        users.entry(user, now).heavy.take(now)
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

/// Whole seconds, rounded up: waiting that long is always enough.
pub(crate) fn seconds(wait: Duration) -> u64 {
    (wait.as_secs_f64().ceil() as u64).max(1)
}

fn too_many(wait: Duration) -> Response {
    let seconds = seconds(wait);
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

    #[test]
    fn heavy_calls_have_their_own_smaller_allowance() {
        let limits = McpLimits::default();
        let (user, now) = (UserId::new(), Instant::now());
        for _ in 0..HEAVY_PER_MINUTE {
            limits.admit_heavy(user, now).unwrap();
        }
        assert_eq!(seconds(limits.admit_heavy(user, now).unwrap_err()), 6);
        limits.admit(user, now).expect("ordinary calls still work");
        limits
            .admit_heavy(UserId::new(), now)
            .expect("another user has their own");

        let later = now + Duration::from_millis(6001);
        limits.admit_heavy(user, later).unwrap();
        limits.admit_heavy(user, later).unwrap_err();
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
