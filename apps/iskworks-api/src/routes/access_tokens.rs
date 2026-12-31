//! The signed-in user's access tokens. Creating one returns the raw token,
//! once; bodies here must never be logged.

use axum::extract::{Path, State};
use axum::http::{header, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{delete, get};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use iskworks_core::{
    AccessTokenError, AccessTokenId, AccessTokenSummary, AppError, FieldErrors, UserId,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use uuid::Uuid;

use crate::{ApiError, AppState, AuthApplicationError, CURRENT_USER};

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/access-tokens",
            get(list_access_tokens).post(create_access_token),
        )
        .route("/api/access-tokens/:id", delete(revoke_access_token))
}

/// Tokens belong to a user, so unlike workspace routes there is no fallback
/// when EVE sign-in isn't configured.
fn current_user_id() -> Result<UserId, ApiError> {
    CURRENT_USER
        .try_with(|user| user.as_ref().map(|user| user.user_id))
        .ok()
        .flatten()
        .ok_or(ApiError::Unauthenticated)
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct AccessTokenDto {
    id: Uuid,
    name: String,
    token_hint: String,
    created_at: DateTime<Utc>,
    expires_at: DateTime<Utc>,
    last_used_at: Option<DateTime<Utc>>,
}

impl From<AccessTokenSummary> for AccessTokenDto {
    fn from(summary: AccessTokenSummary) -> Self {
        Self {
            id: summary.id.0,
            name: summary.name,
            token_hint: summary.token_hint,
            created_at: summary.created_at,
            expires_at: summary.expires_at,
            last_used_at: summary.last_used_at,
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct AccessTokensDto {
    /// `ISKWORKS_MCP_ENABLED`: whether these tokens open anything right now.
    mcp_enabled: bool,
    tokens: Vec<AccessTokenDto>,
}

// No `Debug`: it holds the raw token.
#[derive(Serialize)]
struct CreatedAccessTokenDto {
    token: String,
    #[serde(flatten)]
    summary: AccessTokenDto,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreateAccessTokenRequest {
    name: String,
    expires_in_days: i64,
}

fn token_error(error: AccessTokenError) -> ApiError {
    match error {
        AccessTokenError::Invalid { field, message } => {
            ApiError::Application(AppError::Validation(FieldErrors {
                fields: BTreeMap::from([(field.to_string(), message.to_string())]),
            }))
        }
        AccessTokenError::LimitReached => {
            ApiError::Conflict("You already have 10 active tokens. Revoke one first.")
        }
        AccessTokenError::UserUnavailable => ApiError::Unauthenticated,
        AccessTokenError::Store(error) => AuthApplicationError::Persistence(error).into(),
    }
}

async fn list_access_tokens(
    State(state): State<AppState>,
) -> Result<Json<AccessTokensDto>, ApiError> {
    let user_id = current_user_id()?;
    let tokens = state
        .access_token_service()?
        .list(user_id)
        .await
        .map_err(AuthApplicationError::Persistence)?;
    Ok(Json(AccessTokensDto {
        mcp_enabled: state.mcp_enabled,
        tokens: tokens.into_iter().map(Into::into).collect(),
    }))
}

async fn create_access_token(
    State(state): State<AppState>,
    Json(request): Json<CreateAccessTokenRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let user_id = current_user_id()?;
    let created = state
        .access_token_service()?
        .create(user_id, &request.name, request.expires_in_days, Utc::now())
        .await
        .map_err(token_error)?;
    Ok((
        StatusCode::CREATED,
        [(header::CACHE_CONTROL, "no-store")],
        Json(CreatedAccessTokenDto {
            token: created.token.expose().to_string(),
            summary: created.summary.into(),
        }),
    ))
}

async fn revoke_access_token(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    let user_id = current_user_id()?;
    let revoked = state
        .access_token_service()?
        .revoke(user_id, AccessTokenId(id))
        .await
        .map_err(AuthApplicationError::Persistence)?;
    if revoked {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::NotFound)
    }
}

#[cfg(test)]
mod tests;
