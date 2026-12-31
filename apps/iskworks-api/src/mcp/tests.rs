//! The endpoint around the tools: who gets in, both protocol generations,
//! and what surrounds each call.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use axum::body::Body;
use axum::http::{header, HeaderMap, Request, StatusCode};
use axum::Router;
use chrono::{DateTime, Utc};
use iskworks_core::{
    AccessToken, AccessTokenId, AccessTokenRepository, AccessTokenSummary, AuthError,
    AuthenticatedUser, InsertAccessToken, NewAccessToken, ResolvedAccessToken, UserId, WorkspaceId,
};
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::{tool, tool_router};
use serde_json::{json, Value};
use tower::ServiceExt;

use super::response::ToolFailure;
use super::{endpoint, tools, McpServer};
use crate::test_support::EmptyWorkspaceRepository;
use crate::{build_router, AppState, CURRENT_USER};

mod isolation;

/// Knows exactly the tokens it was given.
#[derive(Default)]
struct KnownTokens {
    by_hash: Mutex<HashMap<String, ResolvedAccessToken>>,
    broken: bool,
}

#[async_trait]
impl AccessTokenRepository for KnownTokens {
    async fn insert(&self, _: NewAccessToken, _: i64) -> Result<InsertAccessToken, AuthError> {
        panic!("MCP never creates tokens")
    }

    async fn list(&self, _: UserId) -> Result<Vec<AccessTokenSummary>, AuthError> {
        panic!("MCP never lists tokens")
    }

    async fn delete(&self, _: UserId, _: AccessTokenId) -> Result<bool, AuthError> {
        panic!("MCP never revokes tokens")
    }

    async fn resolve(
        &self,
        hash: &str,
        _: DateTime<Utc>,
    ) -> Result<Option<ResolvedAccessToken>, AuthError> {
        if self.broken {
            return Err(AuthError::Persistence("secret detail".to_string()));
        }
        Ok(self.by_hash.lock().unwrap().get(hash).cloned())
    }
}

fn token_for(tokens: &KnownTokens, name: &str) -> String {
    let token = AccessToken::generate();
    tokens.by_hash.lock().unwrap().insert(
        token.hash(),
        ResolvedAccessToken {
            token_id: AccessTokenId::new(),
            user: AuthenticatedUser {
                user_id: UserId::new(),
                workspace_id: WorkspaceId::new(),
                eve_character_id: 1,
                eve_character_name: name.to_string(),
            },
        },
    );
    token.expose().to_string()
}

fn state(tokens: KnownTokens) -> AppState {
    AppState::new(Arc::new(EmptyWorkspaceRepository)).with_access_token_repository(Arc::new(tokens))
}

/// `test_watched` calls stopped before they were done. Only one test may
/// call that tool.
static STOPPED: AtomicUsize = AtomicUsize::new(0);

struct StopCounter;

impl Drop for StopCounter {
    fn drop(&mut self) {
        STOPPED.fetch_add(1, Ordering::SeqCst);
    }
}

#[derive(serde::Deserialize, schemars::JsonSchema)]
struct EchoArgs {
    text: String,
}

const TEST_TOOLS: &[&str] = &[
    "test_echo",
    "test_slow",
    "test_watched",
    "test_panic",
    "test_broken",
];

#[tool_router(router = test_router)]
impl McpServer {
    /// Who it runs for, and what it was told.
    #[tool(name = "test_echo", description = "Echo")]
    async fn test_echo(&self, Parameters(args): Parameters<EchoArgs>) -> String {
        let user = CURRENT_USER
            .try_with(|user| user.as_ref().map(|user| user.eve_character_name.clone()))
            .ok()
            .flatten();
        format!("{user:?} said {}", args.text)
    }

    #[tool(name = "test_slow", description = "Slow")]
    async fn test_slow(&self) -> String {
        tokio::time::sleep(std::time::Duration::from_secs(3600)).await;
        "done".to_string()
    }

    #[tool(name = "test_watched", description = "Slow, and counts being stopped")]
    async fn test_watched(&self) -> String {
        let _counter = StopCounter;
        self.test_slow().await
    }

    #[tool(name = "test_panic", description = "Panics")]
    async fn test_panic(&self) -> String {
        panic!("secret panic")
    }

    #[tool(name = "test_broken", description = "Fails through our own fault")]
    async fn test_broken(&self) -> Result<String, ToolFailure> {
        Err(ToolFailure {
            message: "A storage error occurred.".to_string(),
            internal: true,
        })
    }
}

/// The endpoint with tools made for these tests, and a valid token.
fn test_app() -> (Router, String) {
    let tokens = KnownTokens::default();
    let token = token_for(&tokens, "Kira");
    let state = state(tokens);
    let tools: ToolRouter<McpServer> = McpServer::test_router();
    let server = McpServer {
        tools: Arc::new(tools),
        names: TEST_TOOLS,
        ..McpServer::new(state.clone())
    };
    (endpoint(server).with_state(state), token)
}

fn request(token: Option<&str>, body: &Value) -> Request<Body> {
    let mut request = Request::post("/api/mcp")
        .header(header::HOST, "isk-works.example")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ACCEPT, "application/json, text/event-stream");
    if let Some(token) = token {
        request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    request.body(Body::from(body.to_string())).unwrap()
}

async fn send(app: &Router, request: Request<Body>) -> (StatusCode, HeaderMap, Value) {
    let response = app.clone().oneshot(request).await.unwrap();
    let (parts, body) = response.into_parts();
    let bytes = axum::body::to_bytes(body, usize::MAX).await.unwrap();
    (
        parts.status,
        parts.headers,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn call(tool: &str, arguments: Value) -> Value {
    json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": {"name": tool, "arguments": arguments},
    })
}

#[tokio::test]
async fn every_bad_token_gets_the_same_401() {
    let tokens = KnownTokens::default();
    let good = token_for(&tokens, "Kira");
    let app = {
        let state = state(tokens);
        endpoint(McpServer::new(state.clone())).with_state(state)
    };
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"});
    let with = |value: &str| {
        let mut request = request(None, &body);
        let headers = request.headers_mut();
        headers.append(header::AUTHORIZATION, value.parse().unwrap());
        request
    };

    // An unknown token stands for expired, revoked and disabled ones too:
    // the repository answers all of them with `None`.
    let mut twice = with(&format!("Bearer {good}"));
    let again = format!("Bearer {good}").parse().unwrap();
    twice.headers_mut().append(header::AUTHORIZATION, again);
    let mut in_query = request(None, &body);
    *in_query.uri_mut() = format!("/api/mcp?access_token={good}").parse().unwrap();
    let mut answers = Vec::new();
    for bad in [
        request(None, &body),
        with(&format!("Basic {good}")),
        with("Bearer nonsense"),
        with(&format!("Bearer {}", AccessToken::generate().expose())),
        with("Bearer"),
        twice,
        in_query,
    ] {
        answers.push(send(&app, bad).await);
    }
    for (status, headers, answer) in &answers {
        assert_eq!(*status, StatusCode::UNAUTHORIZED);
        assert_eq!(headers[header::WWW_AUTHENTICATE], "Bearer");
        assert_eq!(headers, &answers[0].1);
        assert_eq!(answer, &answers[0].2);
    }

    let (status, _, _) = send(&app, with(&format!("bearer {good}"))).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn a_token_that_cannot_be_checked_is_not_called_bad() {
    let state = state(KnownTokens {
        broken: true,
        ..KnownTokens::default()
    });
    let app = endpoint(McpServer::new(state.clone())).with_state(state);
    let token = AccessToken::generate();
    let (status, _, body) = send(&app, request(Some(token.expose()), &json!({}))).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(!body.to_string().contains("secret detail"));
}

#[tokio::test]
async fn older_and_current_clients_can_both_connect_and_call() {
    let (app, token) = test_app();
    let hello = json!({
        "jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {
            "protocolVersion": "2025-11-25", "capabilities": {},
            "clientInfo": {"name": "test", "version": "1"},
        },
    });
    let (status, _, body) = send(&app, request(Some(&token), &hello)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["result"]["protocolVersion"], "2025-11-25");
    assert_eq!(body["result"]["serverInfo"]["name"], "isk-works");
    assert!(body["result"]["instructions"]
        .as_str()
        .unwrap()
        .contains("read-only"));

    let mut older = request(Some(&token), &call("test_echo", json!({"text": "hi"})));
    let headers = older.headers_mut();
    headers.insert("mcp-protocol-version", "2025-11-25".parse().unwrap());
    let (_, _, body) = send(&app, older).await;
    assert_eq!(
        body["result"]["content"][0]["text"],
        "Some(\"Kira\") said hi"
    );

    let mut current = call("test_echo", json!({"text": "hi"}));
    current["params"]["_meta"] = json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientInfo": {"name": "test", "version": "1"},
        "io.modelcontextprotocol/clientCapabilities": {},
    });
    let mut current = request(Some(&token), &current);
    for (name, value) in [
        ("mcp-protocol-version", "2026-07-28"),
        ("mcp-method", "tools/call"),
        ("mcp-name", "test_echo"),
    ] {
        current.headers_mut().insert(name, value.parse().unwrap());
    }
    let (_, _, body) = send(&app, current).await;
    assert_eq!(
        body["result"]["content"][0]["text"],
        "Some(\"Kira\") said hi"
    );
}

#[tokio::test]
async fn the_sixty_first_request_in_a_minute_is_refused() {
    let (app, token) = test_app();
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"});
    for _ in 0..super::limits::REQUESTS_PER_MINUTE {
        let (status, _, _) = send(&app, request(Some(&token), &body)).await;
        assert_eq!(status, StatusCode::OK);
    }
    let (status, headers, body) = send(&app, request(Some(&token), &body)).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(headers[header::RETRY_AFTER], "1");
    assert_eq!(body["error"]["code"], "rate_limited");
}

/// With the real tools: these fail for lack of data, but only after the
/// limit let them through.
#[tokio::test]
async fn the_eleventh_heavy_call_in_a_minute_is_refused() {
    let tokens = KnownTokens::default();
    let token = token_for(&tokens, "Kira");
    let state = state(tokens);
    let app = endpoint(McpServer::new(state.clone())).with_state(state);
    let refused = |tool: &'static str, arguments: Value| {
        let (app, token) = (app.clone(), token.clone());
        async move {
            let (status, _, body) = send(&app, request(Some(&token), &call(tool, arguments))).await;
            assert_eq!(status, StatusCode::OK);
            let text = body["result"]["content"][0]["text"].as_str().unwrap();
            text.contains("10 times a minute")
        }
    };
    let scope = || json!({"scope": "t1-frigates"});
    for _ in 0..5 {
        assert!(!refused("find_opportunities", scope()).await);
        assert!(!refused("get_build_plan", json!({"build": "Rifters"})).await);
    }
    assert!(refused("find_opportunities", scope()).await);
    assert!(refused("get_build_plan", json!({"build": "Rifters"})).await);
    assert!(!refused("get_build_plan", json!({})).await);
    assert!(!refused("lookup_item", json!({"item": "Rifter"})).await);
}

#[tokio::test(start_paused = true)]
async fn a_tool_that_takes_too_long_is_stopped() {
    let (app, token) = test_app();
    let started = tokio::time::Instant::now();
    let (_, _, body) = send(&app, request(Some(&token), &call("test_slow", json!({})))).await;
    assert_eq!(started.elapsed().as_secs(), 20);
    assert_eq!(body["result"]["isError"], true);
    let text = body["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("longer than 20s"), "{text}");
}

#[tokio::test]
async fn a_tool_stops_when_the_client_leaves() {
    let (app, token) = test_app();
    let slow = request(Some(&token), &call("test_watched", json!({})));
    let mut pending = Box::pin(app.oneshot(slow));
    let wait = std::time::Duration::from_millis(100);
    let response = tokio::time::timeout(wait, &mut pending).await;
    assert!(response.is_err(), "it should still be running");
    assert_eq!(STOPPED.load(Ordering::SeqCst), 0);
    drop(response);
    drop(pending);
    for _ in 0..50 {
        if STOPPED.load(Ordering::SeqCst) == 1 {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("the tool kept running");
}

/// Outcomes by tool, from the metrics these calls recorded.
fn outcomes(recorder: &metrics_util::debugging::DebuggingRecorder) -> Vec<(String, String)> {
    let mut outcomes: Vec<_> = recorder
        .snapshotter()
        .snapshot()
        .into_vec()
        .into_iter()
        .filter(|(key, ..)| key.key().name() == "iskworks_mcp_tool_calls_total")
        .map(|(key, ..)| {
            let label = |name: &str| {
                let mut labels = key.key().labels();
                let label = labels.find(|label| label.key() == name).unwrap();
                label.value().to_string()
            };
            (label("tool"), label("outcome"))
        })
        .collect();
    outcomes.sort();
    outcomes
}

/// Plain `#[test]`s with a current-thread runtime: the recorder and the log
/// capture are both per thread.
fn block_on(test: impl std::future::Future<Output = ()>) {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(test);
}

#[test]
fn each_call_is_counted_under_its_outcome() {
    let recorder = metrics_util::debugging::DebuggingRecorder::new();
    metrics::with_local_recorder(&recorder, || {
        block_on(async {
            let (app, token) = test_app();
            let run = |tool: &str, args| send(&app, request(Some(&token), &call(tool, args)));
            run("test_echo", json!({"text": "hi"})).await;
            let (_, _, wrong) = run("test_echo", json!({"text": 5})).await;
            assert_eq!(wrong["result"]["isError"], true);
            let (_, _, broken) = run("test_broken", json!({})).await;
            assert_eq!(broken["result"]["isError"], true);
            let (_, _, panicked) = run("test_panic", json!({})).await;
            assert!(!panicked.to_string().contains("secret panic"));
            let (_, _, missing) = run("drop_tables", json!({})).await;
            assert_eq!(missing["error"]["code"], -32602);
        });
    });
    let expected = [
        ("test_broken", "internal"),
        ("test_echo", "ok"),
        ("test_echo", "tool_error"),
        ("test_panic", "internal"),
        ("unknown", "tool_error"),
    ];
    let expected = expected.map(|(tool, outcome)| (tool.to_string(), outcome.to_string()));
    assert_eq!(outcomes(&recorder), expected);
}

#[test]
fn even_a_trace_log_has_no_arguments_answers_or_tokens() {
    let (log, _guard) = crate::logging::tests::capture("trace");
    block_on(async {
        let (app, token) = test_app();
        let ask = call("test_echo", json!({"text": "PRIVATE-ARGUMENT"}));
        let (_, _, body) = send(&app, request(Some(&token), &ask)).await;
        assert!(body.to_string().contains("PRIVATE-ARGUMENT"));
        let text = log.text();
        assert!(!text.contains("PRIVATE-ARGUMENT"), "{text}");
        assert!(!text.contains(&token) && !text.contains("Kira"), "{text}");
        assert!(
            text.contains("mcp tool call") && text.contains("test_echo") && text.contains("bytes="),
            "{text}"
        );
    });
}

#[tokio::test]
async fn a_body_over_64_kib_is_refused() {
    let (app, token) = test_app();
    let big = call("test_echo", json!({"text": "a".repeat(70_000)}));
    let (status, _, _) = send(&app, request(Some(&token), &big)).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
}

/// `build_router` serves the route only when it is on and EVE sign-in is
/// configured. No query runs, so the pool never connects.
#[tokio::test]
async fn the_route_exists_only_when_on_and_sign_in_is_configured() {
    let auth = || {
        let pool = sqlx::PgPool::connect_lazy("postgres://localhost/unused").unwrap();
        Some(crate::auth::tests::service_with_identity(pool, 1, "Pilot"))
    };
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"});
    for (on, service, expected) in [
        (true, auth(), StatusCode::UNAUTHORIZED),
        (false, auth(), StatusCode::NOT_FOUND),
        (true, None, StatusCode::NOT_FOUND),
    ] {
        let state = state(KnownTokens::default())
            .with_auth(service)
            .with_mcp_enabled(on);
        let (status, _, _) = send(&build_router(state), request(None, &body)).await;
        assert_eq!(status, expected);
    }
}

#[tokio::test]
async fn a_page_on_another_site_is_refused() {
    let tokens = KnownTokens::default();
    let token = token_for(&tokens, "Kira");
    let pool = sqlx::PgPool::connect_lazy("postgres://localhost/unused").unwrap();
    let state = state(tokens)
        .with_auth(Some(crate::auth::tests::service_with_identity(
            pool, 1, "Pilot",
        )))
        .with_mcp_enabled(true);
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"});
    let mut foreign = request(Some(&token), &body);
    let origin = "https://evil.example".parse().unwrap();
    foreign.headers_mut().insert(header::ORIGIN, origin);
    let app = build_router(state);
    assert_eq!(send(&app, foreign).await.0, StatusCode::FORBIDDEN);
    let (status, _, _) = send(&app, request(Some(&token), &body)).await;
    assert_eq!(status, StatusCode::OK);
}

/// Every tool, including ones added later, says it is read-only and
/// describes itself and its inputs.
#[test]
fn every_tool_is_read_only_and_described() {
    let router = tools::router();
    let mut routed: Vec<String> = router
        .list_all()
        .iter()
        .map(|tool| tool.name.to_string())
        .collect();
    let mut named: Vec<String> = tools::NAMES.iter().map(ToString::to_string).collect();
    routed.sort();
    named.sort();
    assert_eq!(routed, named, "NAMES must list exactly the routed tools");

    let listed = McpServer::new(state(KnownTokens::default())).listed_tools();
    let formats = serde_json::to_string(&listed).unwrap();
    assert!(formats.contains(r#""format":"date-time""#));
    assert!(!formats.contains(r#""format":"uint"#) && !formats.contains(r#""format":"int"#));
    assert!(!formats.contains(r#""format":"double""#));
    for tool in listed {
        let name = &tool.name;
        let hints = tool.annotations.as_ref().expect(name);
        assert_eq!(hints.read_only_hint, Some(true), "{name}");
        assert_eq!(hints.open_world_hint, Some(false), "{name}");
        assert!(tool.output_schema.is_some(), "{name}");
        assert!(tool
            .description
            .as_ref()
            .is_some_and(|text| text.len() > 40));
        let input = serde_json::to_value(&tool.input_schema).unwrap();
        for (field, schema) in input["properties"].as_object().into_iter().flatten() {
            assert!(schema["description"].is_string(), "{name}.{field}");
        }
    }
}
