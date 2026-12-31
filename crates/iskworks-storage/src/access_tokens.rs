use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};
use iskworks_core::{
    AccessTokenId, AccessTokenRepository, AccessTokenSummary, AuthError, AuthenticatedUser,
    InsertAccessToken, NewAccessToken, ResolvedAccessToken, UserId, WorkspaceId,
};
use sqlx::PgPool;
use uuid::Uuid;

/// `last_used_at` is written at most this often per token, so a busy agent
/// doesn't cause a write on every request.
const LAST_USED_RESOLUTION_MINUTES: i64 = 5;

#[derive(Clone)]
pub struct PgAccessTokenRepository {
    pool: PgPool,
}

impl PgAccessTokenRepository {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    async fn record_use(&self, id: Uuid, now: DateTime<Utc>) -> Result<(), sqlx::Error> {
        // SKIP LOCKED: never make a request wait for a parallel one, or for a
        // workspace erase that already holds the row.
        sqlx::query(
            r#"
            UPDATE access_tokens SET last_used_at = $2
             WHERE id = (
                   SELECT id FROM access_tokens
                    WHERE id = $1 AND (last_used_at IS NULL OR last_used_at <= $3)
                      FOR UPDATE SKIP LOCKED)
            "#,
        )
        .bind(id)
        .bind(now)
        .bind(now - Duration::minutes(LAST_USED_RESOLUTION_MINUTES))
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}

#[derive(sqlx::FromRow)]
struct SummaryRow {
    id: Uuid,
    name: String,
    token_hint: String,
    created_at: DateTime<Utc>,
    expires_at: DateTime<Utc>,
    last_used_at: Option<DateTime<Utc>>,
}

impl From<SummaryRow> for AccessTokenSummary {
    fn from(row: SummaryRow) -> Self {
        Self {
            id: AccessTokenId(row.id),
            name: row.name,
            token_hint: row.token_hint,
            created_at: row.created_at,
            expires_at: row.expires_at,
            last_used_at: row.last_used_at,
        }
    }
}

#[derive(sqlx::FromRow)]
struct ResolvedRow {
    token_id: Uuid,
    last_used_at: Option<DateTime<Utc>>,
    user_id: Uuid,
    workspace_id: Uuid,
    eve_character_id: i64,
    eve_character_name: String,
}

#[async_trait]
impl AccessTokenRepository for PgAccessTokenRepository {
    async fn insert(
        &self,
        new: NewAccessToken,
        max_active: i64,
    ) -> Result<InsertAccessToken, AuthError> {
        let mut tx = self.pool.begin().await.map_err(map_error)?;
        // Locking the user serializes this with their other inserts, so the
        // count holds, and with an admin disabling them, so no token outlives
        // the disable.
        let user: Option<Uuid> = sqlx::query_scalar(
            "SELECT id FROM users WHERE id = $1 AND disabled_at IS NULL FOR UPDATE",
        )
        .bind(new.user_id.0)
        .fetch_optional(&mut *tx)
        .await
        .map_err(map_error)?;
        if user.is_none() {
            return Ok(InsertAccessToken::UserUnavailable);
        }
        let active: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM access_tokens WHERE user_id = $1 AND expires_at > $2",
        )
        .bind(new.user_id.0)
        .bind(new.created_at)
        .fetch_one(&mut *tx)
        .await
        .map_err(map_error)?;
        if active >= max_active {
            return Ok(InsertAccessToken::LimitReached);
        }
        // RETURNING, because Postgres stores microseconds: the caller must see
        // the same timestamps a later list shows.
        let row = sqlx::query_as::<_, SummaryRow>(
            r#"
            INSERT INTO access_tokens
                   (id, user_id, name, token_hash, token_hint, created_at, expires_at)
            VALUES ($1, $2, $3, $4, $5, $6, $7)
            RETURNING id, name, token_hint, created_at, expires_at, last_used_at
            "#,
        )
        .bind(new.id.0)
        .bind(new.user_id.0)
        .bind(new.name)
        .bind(new.token_hash)
        .bind(new.token_hint)
        .bind(new.created_at)
        .bind(new.expires_at)
        .fetch_one(&mut *tx)
        .await
        .map_err(map_error)?;
        tx.commit().await.map_err(map_error)?;
        Ok(InsertAccessToken::Inserted(row.into()))
    }

    async fn list(&self, user_id: UserId) -> Result<Vec<AccessTokenSummary>, AuthError> {
        let rows = sqlx::query_as::<_, SummaryRow>(
            r#"
            SELECT id, name, token_hint, created_at, expires_at, last_used_at
              FROM access_tokens
             WHERE user_id = $1
             ORDER BY created_at DESC, id
            "#,
        )
        .bind(user_id.0)
        .fetch_all(&self.pool)
        .await
        .map_err(map_error)?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    async fn delete(&self, user_id: UserId, id: AccessTokenId) -> Result<bool, AuthError> {
        let deleted = sqlx::query("DELETE FROM access_tokens WHERE id = $1 AND user_id = $2")
            .bind(id.0)
            .bind(user_id.0)
            .execute(&self.pool)
            .await
            .map_err(map_error)?
            .rows_affected();
        Ok(deleted > 0)
    }

    async fn resolve(
        &self,
        token_hash: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<ResolvedAccessToken>, AuthError> {
        let row = sqlx::query_as::<_, ResolvedRow>(
            r#"
            SELECT t.id AS token_id, t.last_used_at,
                   u.id AS user_id, u.workspace_id, u.eve_character_id, u.eve_character_name
              FROM access_tokens t
              JOIN users u ON u.id = t.user_id
             WHERE t.token_hash = $1 AND t.expires_at > $2 AND u.disabled_at IS NULL
            "#,
        )
        .bind(token_hash)
        .bind(now)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_error)?;
        let Some(row) = row else {
            return Ok(None);
        };

        let stale = row
            .last_used_at
            .is_none_or(|at| at <= now - Duration::minutes(LAST_USED_RESOLUTION_MINUTES));
        if stale {
            // A missed timestamp must not refuse a valid token.
            if let Err(error) = self.record_use(row.token_id, now).await {
                crate::pool_metrics::observe_error(&error);
                tracing::warn!(token_id = %row.token_id, %error, "could not record access token use");
            }
        }

        Ok(Some(ResolvedAccessToken {
            token_id: AccessTokenId(row.token_id),
            user: AuthenticatedUser {
                user_id: UserId(row.user_id),
                workspace_id: WorkspaceId(row.workspace_id),
                eve_character_id: row.eve_character_id,
                eve_character_name: row.eve_character_name,
            },
        }))
    }
}

fn map_error(error: sqlx::Error) -> AuthError {
    crate::pool_metrics::observe_error(&error);
    AuthError::Persistence(error.to_string())
}
