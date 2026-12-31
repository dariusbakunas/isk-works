//! Access tokens: credentials a user creates in ISK Works for a tool that
//! acts for them, such as an AI agent. Separate from sessions: they are named,
//! listed, revoked one by one, and they always expire.
//!
//! Only the SHA-256 of a token is stored. The raw value exists in the create
//! response and in requests that present it, and nowhere durable.

use async_trait::async_trait;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use chrono::{DateTime, Duration, Utc};
use rand::{rngs::OsRng, RngCore};
use sha2::{Digest, Sha256};
use std::sync::Arc;
use thiserror::Error;
use uuid::Uuid;

use crate::auth::{AuthError, AuthenticatedUser, UserId};

/// Lets people and secret scanners recognize a leaked token.
pub const ACCESS_TOKEN_PREFIX: &str = "iskw_";
pub const MAX_ACTIVE_ACCESS_TOKENS: i64 = 10;
pub const MAX_ACCESS_TOKEN_NAME_CHARS: usize = 60;
/// The lifetimes a user can choose from. There is no "never".
pub const ACCESS_TOKEN_EXPIRY_DAYS: [i64; 3] = [30, 90, 365];

const TOKEN_BYTES: usize = 32;
const HINT_CHARS: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AccessTokenId(pub Uuid);

impl AccessTokenId {
    #[must_use]
    pub fn new() -> Self {
        Self(Uuid::new_v4())
    }
}

impl Default for AccessTokenId {
    fn default() -> Self {
        Self::new()
    }
}

/// A raw token in the right format. Says nothing about whether it exists.
#[derive(Clone, PartialEq, Eq)]
pub struct AccessToken(String);

impl AccessToken {
    #[must_use]
    pub fn generate() -> Self {
        let mut bytes = [0_u8; TOKEN_BYTES];
        OsRng.fill_bytes(&mut bytes);
        Self(format!(
            "{ACCESS_TOKEN_PREFIX}{}",
            URL_SAFE_NO_PAD.encode(bytes)
        ))
    }

    /// `None` for anything `generate` could not have produced, so a malformed
    /// token is refused without a database read.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        let payload = raw.strip_prefix(ACCESS_TOKEN_PREFIX)?;
        let bytes = URL_SAFE_NO_PAD.decode(payload).ok()?;
        (bytes.len() == TOKEN_BYTES).then(|| Self(raw.to_string()))
    }

    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }

    #[must_use]
    pub fn hash(&self) -> String {
        format!("{:x}", Sha256::digest(self.0.as_bytes()))
    }

    /// The last characters, so a user can tell their tokens apart in a list.
    #[must_use]
    pub fn hint(&self) -> &str {
        // Always ASCII, so this is a character boundary.
        &self.0[self.0.len() - HINT_CHARS..]
    }
}

impl std::fmt::Debug for AccessToken {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("AccessToken([redacted])")
    }
}

/// What a user sees about a token after creating it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessTokenSummary {
    pub id: AccessTokenId,
    pub name: String,
    pub token_hint: String,
    pub created_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    pub last_used_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewAccessToken {
    pub id: AccessTokenId,
    pub user_id: UserId,
    pub name: String,
    pub token_hash: String,
    pub token_hint: String,
    pub created_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
}

/// The only time the raw token is available to show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreatedAccessToken {
    pub token: AccessToken,
    pub summary: AccessTokenSummary,
}

/// Who a valid token acts for. The id is for logs, which never carry the token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedAccessToken {
    pub token_id: AccessTokenId,
    pub user: AuthenticatedUser,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InsertAccessToken {
    Inserted(AccessTokenSummary),
    LimitReached,
    /// The user is gone or disabled.
    UserUnavailable,
}

#[derive(Debug, Error)]
pub enum AccessTokenError {
    #[error("{message}")]
    Invalid {
        field: &'static str,
        message: &'static str,
    },
    #[error("the limit of active access tokens is reached")]
    LimitReached,
    #[error("the user is gone or disabled")]
    UserUnavailable,
    #[error(transparent)]
    Store(#[from] AuthError),
}

#[async_trait]
pub trait AccessTokenRepository: Send + Sync {
    /// Refuses when the user already has `max_active` unexpired tokens. The
    /// check and the insert are atomic per user.
    async fn insert(
        &self,
        new: NewAccessToken,
        max_active: i64,
    ) -> Result<InsertAccessToken, AuthError>;

    /// Newest first, including expired tokens that aren't purged yet.
    async fn list(&self, user_id: UserId) -> Result<Vec<AccessTokenSummary>, AuthError>;

    /// `false` when the user has no such token, including another user's.
    async fn delete(&self, user_id: UserId, id: AccessTokenId) -> Result<bool, AuthError>;

    /// The user behind an unexpired token, unless they are disabled. Records
    /// the use, at most once every few minutes per token.
    async fn resolve(
        &self,
        token_hash: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<ResolvedAccessToken>, AuthError>;
}

#[async_trait]
impl<T> AccessTokenRepository for Arc<T>
where
    T: AccessTokenRepository + ?Sized,
{
    async fn insert(
        &self,
        new: NewAccessToken,
        max_active: i64,
    ) -> Result<InsertAccessToken, AuthError> {
        (**self).insert(new, max_active).await
    }

    async fn list(&self, user_id: UserId) -> Result<Vec<AccessTokenSummary>, AuthError> {
        (**self).list(user_id).await
    }

    async fn delete(&self, user_id: UserId, id: AccessTokenId) -> Result<bool, AuthError> {
        (**self).delete(user_id, id).await
    }

    async fn resolve(
        &self,
        token_hash: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<ResolvedAccessToken>, AuthError> {
        (**self).resolve(token_hash, now).await
    }
}

/// Token rules: format, naming, lifetimes and the per-user limit.
#[derive(Debug)]
pub struct AccessTokenService<R> {
    tokens: R,
}

impl<R> AccessTokenService<R>
where
    R: AccessTokenRepository,
{
    pub fn new(tokens: R) -> Self {
        Self { tokens }
    }

    pub async fn create(
        &self,
        user_id: UserId,
        name: &str,
        expires_in_days: i64,
        now: DateTime<Utc>,
    ) -> Result<CreatedAccessToken, AccessTokenError> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > MAX_ACCESS_TOKEN_NAME_CHARS {
            return Err(AccessTokenError::Invalid {
                field: "name",
                message: "Name must be 1 to 60 characters.",
            });
        }
        if !ACCESS_TOKEN_EXPIRY_DAYS.contains(&expires_in_days) {
            return Err(AccessTokenError::Invalid {
                field: "expiresInDays",
                message: "Expiry must be 30, 90 or 365 days.",
            });
        }

        let token = AccessToken::generate();
        let inserted = self
            .tokens
            .insert(
                NewAccessToken {
                    id: AccessTokenId::new(),
                    user_id,
                    name: name.to_string(),
                    token_hash: token.hash(),
                    token_hint: token.hint().to_string(),
                    created_at: now,
                    expires_at: now + Duration::days(expires_in_days),
                },
                MAX_ACTIVE_ACCESS_TOKENS,
            )
            .await?;
        match inserted {
            InsertAccessToken::Inserted(summary) => Ok(CreatedAccessToken { token, summary }),
            InsertAccessToken::LimitReached => Err(AccessTokenError::LimitReached),
            InsertAccessToken::UserUnavailable => Err(AccessTokenError::UserUnavailable),
        }
    }

    pub async fn list(&self, user_id: UserId) -> Result<Vec<AccessTokenSummary>, AuthError> {
        self.tokens.list(user_id).await
    }

    pub async fn revoke(&self, user_id: UserId, id: AccessTokenId) -> Result<bool, AuthError> {
        self.tokens.delete(user_id, id).await
    }

    pub async fn resolve(
        &self,
        raw: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<ResolvedAccessToken>, AuthError> {
        match AccessToken::parse(raw) {
            Some(token) => self.tokens.resolve(&token.hash(), now).await,
            None => Ok(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::WorkspaceId;
    use std::sync::Mutex;

    /// Records inserts and resolves only what it holds.
    #[derive(Default)]
    struct MemoryTokens {
        rows: Mutex<Vec<NewAccessToken>>,
        refuse_with: Option<InsertAccessToken>,
    }

    #[async_trait]
    impl AccessTokenRepository for MemoryTokens {
        async fn insert(
            &self,
            new: NewAccessToken,
            max_active: i64,
        ) -> Result<InsertAccessToken, AuthError> {
            assert_eq!(max_active, MAX_ACTIVE_ACCESS_TOKENS);
            if let Some(refusal) = &self.refuse_with {
                return Ok(refusal.clone());
            }
            let summary = AccessTokenSummary {
                id: new.id,
                name: new.name.clone(),
                token_hint: new.token_hint.clone(),
                created_at: new.created_at,
                expires_at: new.expires_at,
                last_used_at: None,
            };
            self.rows.lock().unwrap().push(new);
            Ok(InsertAccessToken::Inserted(summary))
        }

        async fn list(&self, _: UserId) -> Result<Vec<AccessTokenSummary>, AuthError> {
            unreachable!("not used by these tests")
        }

        async fn delete(&self, _: UserId, _: AccessTokenId) -> Result<bool, AuthError> {
            unreachable!("not used by these tests")
        }

        async fn resolve(
            &self,
            token_hash: &str,
            _now: DateTime<Utc>,
        ) -> Result<Option<ResolvedAccessToken>, AuthError> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .iter()
                .find(|row| row.token_hash == token_hash)
                .map(|row| ResolvedAccessToken {
                    token_id: row.id,
                    user: AuthenticatedUser {
                        user_id: row.user_id,
                        workspace_id: WorkspaceId::new(),
                        eve_character_id: 1,
                        eve_character_name: "Pilot".to_string(),
                    },
                }))
        }
    }

    /// Fails the test if a lookup reaches storage.
    struct NoLookups;

    #[async_trait]
    impl AccessTokenRepository for NoLookups {
        async fn insert(&self, _: NewAccessToken, _: i64) -> Result<InsertAccessToken, AuthError> {
            panic!("storage must not be reached")
        }
        async fn list(&self, _: UserId) -> Result<Vec<AccessTokenSummary>, AuthError> {
            panic!("storage must not be reached")
        }
        async fn delete(&self, _: UserId, _: AccessTokenId) -> Result<bool, AuthError> {
            panic!("storage must not be reached")
        }
        async fn resolve(
            &self,
            _: &str,
            _: DateTime<Utc>,
        ) -> Result<Option<ResolvedAccessToken>, AuthError> {
            panic!("storage must not be reached")
        }
    }

    #[test]
    fn a_generated_token_is_recognizable_and_parses_back() {
        let token = AccessToken::generate();
        assert!(token.expose().starts_with("iskw_"));
        assert_eq!(token.expose().len(), 48);
        assert!(token.expose().ends_with(token.hint()));
        assert_eq!(token.hint().len(), 4);
        assert_eq!(AccessToken::parse(token.expose()), Some(token.clone()));
        assert_ne!(token, AccessToken::generate());
    }

    #[test]
    fn hash_and_debug_do_not_leak_the_token() {
        let token = AccessToken::generate();
        assert_eq!(token.hash(), token.hash());
        assert_eq!(token.hash().len(), 64);
        assert_eq!(format!("{token:?}"), "AccessToken([redacted])");
    }

    #[test]
    fn malformed_tokens_do_not_parse() {
        let token = AccessToken::generate();
        let raw = token.expose();
        let payload = raw.strip_prefix("iskw_").unwrap();
        for bad in [
            String::new(),
            "iskw_".to_string(),
            payload.to_string(),
            format!("iska_{payload}"),
            raw[..raw.len() - 1].to_string(),
            format!("{raw}A"),
            format!("iskw_{}", "+".repeat(43)),
            format!("iskw_{}", "é".repeat(43)),
            format!(" {raw}"),
            format!("{raw} "),
        ] {
            assert_eq!(AccessToken::parse(&bad), None, "{bad:?}");
        }
    }

    #[tokio::test]
    async fn create_stores_the_hash_and_never_the_token() {
        let service = AccessTokenService::new(MemoryTokens::default());
        let user_id = UserId::new();
        let now = Utc::now();

        let created = service
            .create(user_id, "  Claude Code  ", 90, now)
            .await
            .unwrap();

        let rows = service.tokens.rows.lock().unwrap();
        let [row] = rows.as_slice() else {
            panic!("one row expected")
        };
        assert_eq!(row.user_id, user_id);
        assert_eq!(row.name, "Claude Code");
        assert_eq!(row.token_hash, created.token.hash());
        assert_eq!(row.token_hint, created.token.hint());
        assert_eq!(row.expires_at, now + Duration::days(90));
        assert!(!format!("{row:?}").contains(created.token.expose()));
        assert_eq!(created.summary.id, row.id);
    }

    #[tokio::test]
    async fn create_refuses_bad_names_and_lifetimes() {
        let service = AccessTokenService::new(NoLookups);
        let long = "x".repeat(61);
        for (name, days, expected) in [
            ("", 90, "name"),
            ("   ", 90, "name"),
            (long.as_str(), 90, "name"),
            ("ok", 0, "expiresInDays"),
            ("ok", 31, "expiresInDays"),
            ("ok", -1, "expiresInDays"),
        ] {
            match service.create(UserId::new(), name, days, Utc::now()).await {
                Err(AccessTokenError::Invalid { field, .. }) => assert_eq!(field, expected),
                other => panic!("{name:?}/{days}: {other:?}"),
            }
        }
    }

    #[tokio::test]
    async fn a_name_is_measured_in_characters() {
        let service = AccessTokenService::new(MemoryTokens::default());
        let name = "é".repeat(60);
        let created = service
            .create(UserId::new(), &name, 30, Utc::now())
            .await
            .unwrap();
        assert_eq!(created.summary.name, name);
    }

    #[tokio::test]
    async fn create_reports_why_storage_refused() {
        let create = |refusal| async move {
            AccessTokenService::new(MemoryTokens {
                refuse_with: Some(refusal),
                ..MemoryTokens::default()
            })
            .create(UserId::new(), "Agent", 30, Utc::now())
            .await
        };
        assert!(matches!(
            create(InsertAccessToken::LimitReached).await,
            Err(AccessTokenError::LimitReached)
        ));
        assert!(matches!(
            create(InsertAccessToken::UserUnavailable).await,
            Err(AccessTokenError::UserUnavailable)
        ));
    }

    #[tokio::test]
    async fn a_created_token_resolves_to_its_user() {
        let service = AccessTokenService::new(MemoryTokens::default());
        let user_id = UserId::new();
        let created = service
            .create(user_id, "Agent", 30, Utc::now())
            .await
            .unwrap();

        let resolved = service
            .resolve(created.token.expose(), Utc::now())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(resolved.user.user_id, user_id);
        assert_eq!(resolved.token_id, created.summary.id);
        assert_eq!(
            service
                .resolve(AccessToken::generate().expose(), Utc::now())
                .await
                .unwrap(),
            None
        );
    }

    #[tokio::test]
    async fn a_malformed_token_never_reaches_storage() {
        let service = AccessTokenService::new(NoLookups);
        assert_eq!(service.resolve("nope", Utc::now()).await.unwrap(), None);
    }
}
