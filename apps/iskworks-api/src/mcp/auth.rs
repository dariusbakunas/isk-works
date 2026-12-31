//! The MCP route's own gate: an access token, never the session cookie.

use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::Utc;
use iskworks_core::{AccessTokenId, AuthenticatedUser, ResolvedAccessToken};

use crate::error::{ErrorBody, ErrorEnvelope};
use crate::{ApiError, AppState, AuthApplicationError};

/// Who a request acts for, taken from its access token.
#[derive(Clone)]
pub(crate) struct McpCaller {
    pub(crate) token_id: AccessTokenId,
    pub(crate) user: AuthenticatedUser,
}

pub(crate) async fn require_access_token(
    State(state): State<AppState>,
    mut request: Request,
    next: Next,
) -> Response {
    let caller = match resolve(&state, request.headers()).await {
        Ok(Some(resolved)) => McpCaller {
            token_id: resolved.token_id,
            user: resolved.user,
        },
        Ok(None) => return refused(),
        Err(error) => return error.into_response(),
    };
    // The token has done its job; nothing further in gets to see it.
    request.headers_mut().remove(header::AUTHORIZATION);
    request.extensions_mut().insert(caller);
    next.run(request).await
}

async fn resolve(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<Option<ResolvedAccessToken>, ApiError> {
    let Some(raw) = bearer_token(headers) else {
        return Ok(None);
    };
    state
        .access_token_service()?
        .resolve(raw, Utc::now())
        .await
        .map_err(|error| ApiError::Auth(AuthApplicationError::Persistence(error)))
}

/// The token of a single well-formed `Authorization: Bearer` header.
fn bearer_token(headers: &HeaderMap) -> Option<&str> {
    let mut values = headers.get_all(header::AUTHORIZATION).iter();
    let value = values.next()?.to_str().ok()?;
    if values.next().is_some() {
        return None;
    }
    let (scheme, token) = value.split_once(' ')?;
    scheme
        .eq_ignore_ascii_case("bearer")
        .then(|| token.trim_start())
}

/// The same answer for every bad token, so it says nothing about why.
fn refused() -> Response {
    let mut response = (
        StatusCode::UNAUTHORIZED,
        Json(ErrorEnvelope {
            error: ErrorBody::new(
                "unauthenticated",
                "A valid ISK Works access token is required.",
                false,
            ),
        }),
    )
        .into_response();
    let headers = response.headers_mut();
    headers.insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}
