use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use axum::body::Body;
use axum::http::{header, HeaderMap, Method, Request, StatusCode};
use chrono::{DateTime, Utc};
use iskworks_core::{
    AccessToken, AccessTokenId, AccessTokenRepository, AccessTokenSummary, AuthError,
    AuthenticatedUser, InsertAccessToken, NewAccessToken, ResolvedAccessToken, UserId, WorkspaceId,
};
use serde_json::{json, Value};
use tower::ServiceExt;

use crate::test_support::EmptyWorkspaceRepository;
use crate::{build_router, AppState, CURRENT_USER};

#[derive(Default)]
struct MemoryTokens {
    rows: Mutex<Vec<NewAccessToken>>,
    broken: bool,
}

impl MemoryTokens {
    fn check(&self) -> Result<(), AuthError> {
        if self.broken {
            return Err(AuthError::Persistence("secret detail".to_string()));
        }
        Ok(())
    }
}

fn summary(row: &NewAccessToken) -> AccessTokenSummary {
    AccessTokenSummary {
        id: row.id,
        name: row.name.clone(),
        token_hint: row.token_hint.clone(),
        created_at: row.created_at,
        expires_at: row.expires_at,
        last_used_at: None,
    }
}

#[async_trait]
impl AccessTokenRepository for MemoryTokens {
    async fn insert(
        &self,
        new: NewAccessToken,
        max_active: i64,
    ) -> Result<InsertAccessToken, AuthError> {
        self.check()?;
        let mut rows = self.rows.lock().unwrap();
        let active = rows.iter().filter(|row| row.user_id == new.user_id).count();
        if active as i64 >= max_active {
            return Ok(InsertAccessToken::LimitReached);
        }
        let inserted = summary(&new);
        rows.push(new);
        Ok(InsertAccessToken::Inserted(inserted))
    }

    async fn list(&self, user_id: UserId) -> Result<Vec<AccessTokenSummary>, AuthError> {
        self.check()?;
        let rows = self.rows.lock().unwrap();
        Ok(rows
            .iter()
            .filter(|row| row.user_id == user_id)
            .map(summary)
            .collect())
    }

    async fn delete(&self, user_id: UserId, id: AccessTokenId) -> Result<bool, AuthError> {
        self.check()?;
        let mut rows = self.rows.lock().unwrap();
        let before = rows.len();
        rows.retain(|row| !(row.id == id && row.user_id == user_id));
        Ok(rows.len() < before)
    }

    async fn resolve(
        &self,
        _: &str,
        _: DateTime<Utc>,
    ) -> Result<Option<ResolvedAccessToken>, AuthError> {
        panic!("no route here resolves a token")
    }
}

fn user() -> AuthenticatedUser {
    AuthenticatedUser {
        user_id: UserId::new(),
        workspace_id: WorkspaceId::new(),
        eve_character_id: 1,
        eve_character_name: "Pilot".to_string(),
    }
}

fn state(tokens: &Arc<MemoryTokens>) -> AppState {
    AppState::new(Arc::new(EmptyWorkspaceRepository)).with_access_token_repository(tokens.clone())
}

async fn call(
    tokens: &Arc<MemoryTokens>,
    as_user: Option<&AuthenticatedUser>,
    method: Method,
    uri: &str,
    body: Value,
) -> (StatusCode, HeaderMap, Value) {
    let app = super::router().with_state(state(tokens));
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = CURRENT_USER
        .scope(as_user.cloned(), async {
            app.oneshot(request).await.unwrap()
        })
        .await;
    let (parts, body) = response.into_parts();
    let bytes = axum::body::to_bytes(body, usize::MAX).await.unwrap();
    (
        parts.status,
        parts.headers,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn create(tokens: &Arc<MemoryTokens>, user: &AuthenticatedUser) -> Value {
    let body = json!({ "name": "Claude Code", "expiresInDays": 90 });
    let (status, _, created) =
        call(tokens, Some(user), Method::POST, "/api/access-tokens", body).await;
    assert_eq!(status, StatusCode::CREATED);
    created
}

#[tokio::test]
async fn the_token_is_shown_once_and_only_on_create() {
    let tokens = Arc::new(MemoryTokens::default());
    let user = user();
    let (status, headers, created) = call(
        &tokens,
        Some(&user),
        Method::POST,
        "/api/access-tokens",
        json!({ "name": " Claude Code ", "expiresInDays": 90 }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(headers[header::CACHE_CONTROL], "no-store");
    let token = AccessToken::parse(created["token"].as_str().unwrap()).unwrap();
    assert_eq!(created["name"], "Claude Code");
    assert_eq!(created["tokenHint"], token.hint());

    let (status, _, listed) = call(
        &tokens,
        Some(&user),
        Method::GET,
        "/api/access-tokens",
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let mut expected = created.clone();
    expected.as_object_mut().unwrap().remove("token");
    assert_eq!(listed, json!({ "mcpEnabled": false, "tokens": [expected] }));
    let mut keys: Vec<_> = listed["tokens"][0].as_object().unwrap().keys().collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            "createdAt",
            "expiresAt",
            "id",
            "lastUsedAt",
            "name",
            "tokenHint"
        ]
    );
    let text = listed.to_string();
    assert!(!text.contains(token.expose()) && !text.contains(&token.hash()));
}

/// The page tells the user when the operator has turned the endpoint off.
#[tokio::test]
async fn the_list_says_whether_mcp_is_on() {
    for on in [true, false] {
        let app = super::router()
            .with_state(state(&Arc::new(MemoryTokens::default())).with_mcp_enabled(on));
        let request = Request::get("/api/access-tokens")
            .body(Body::empty())
            .unwrap();
        let response = CURRENT_USER
            .scope(Some(user()), app.oneshot(request))
            .await
            .unwrap();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let listed: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(listed, json!({ "mcpEnabled": on, "tokens": [] }));
    }
}

#[tokio::test]
async fn invalid_input_names_the_field() {
    let tokens = Arc::new(MemoryTokens::default());
    let user = user();
    for (body, field) in [
        (json!({ "name": " ", "expiresInDays": 90 }), "name"),
        (
            json!({ "name": "Agent", "expiresInDays": 7 }),
            "expiresInDays",
        ),
    ] {
        let (status, _, error) = call(
            &tokens,
            Some(&user),
            Method::POST,
            "/api/access-tokens",
            body,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(error["error"]["fields"][field].is_string(), "{error}");
    }
    assert!(tokens.rows.lock().unwrap().is_empty());
}

#[tokio::test]
async fn the_eleventh_token_is_a_conflict() {
    let tokens = Arc::new(MemoryTokens::default());
    let user = user();
    for _ in 0..10 {
        create(&tokens, &user).await;
    }
    let (status, _, error) = call(
        &tokens,
        Some(&user),
        Method::POST,
        "/api/access-tokens",
        json!({ "name": "One more", "expiresInDays": 30 }),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["error"]["code"], "conflict");
}

#[tokio::test]
async fn a_user_can_revoke_only_their_own_tokens() {
    let tokens = Arc::new(MemoryTokens::default());
    let (owner, other) = (user(), user());
    let id = create(&tokens, &owner).await["id"]
        .as_str()
        .unwrap()
        .to_string();
    let own = format!("/api/access-tokens/{id}");
    let unknown = format!("/api/access-tokens/{}", uuid::Uuid::new_v4());

    for (caller, uri) in [(&other, &own), (&owner, &unknown)] {
        let (status, _, _) = call(&tokens, Some(caller), Method::DELETE, uri, Value::Null).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }
    let (_, _, others) = call(
        &tokens,
        Some(&other),
        Method::GET,
        "/api/access-tokens",
        Value::Null,
    )
    .await;
    assert_eq!(others["tokens"], json!([]));

    let (status, _, _) = call(&tokens, Some(&owner), Method::DELETE, &own, Value::Null).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(tokens.rows.lock().unwrap().is_empty());
}

/// Through the whole router with EVE sign-in not configured, where the session
/// gate lets everything pass.
#[tokio::test]
async fn without_a_user_every_route_is_refused() {
    let tokens = Arc::new(MemoryTokens::default());
    let app = build_router(state(&tokens));
    let one = format!("/api/access-tokens/{}", uuid::Uuid::new_v4());
    for (method, uri) in [
        (Method::GET, "/api/access-tokens"),
        (Method::POST, "/api/access-tokens"),
        (Method::DELETE, one.as_str()),
    ] {
        let request = Request::builder()
            .method(method.clone())
            .uri(uri)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                json!({ "name": "Agent", "expiresInDays": 30 }).to_string(),
            ))
            .unwrap();
        let status = app.clone().oneshot(request).await.unwrap().status();
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{method} {uri}");
    }
    assert!(tokens.rows.lock().unwrap().is_empty());
}

#[tokio::test]
async fn storage_errors_are_redacted() {
    let tokens = Arc::new(MemoryTokens {
        broken: true,
        ..MemoryTokens::default()
    });
    let user = user();
    for (method, body) in [
        (Method::GET, Value::Null),
        (
            Method::POST,
            json!({ "name": "Agent", "expiresInDays": 30 }),
        ),
    ] {
        let (status, _, error) =
            call(&tokens, Some(&user), method, "/api/access-tokens", body).await;
        assert!(status.is_server_error(), "{status}");
        assert!(!error.to_string().contains("secret detail"), "{error}");
    }
}
