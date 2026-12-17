use std::io::{self, Write};
use std::sync::{Arc, Mutex};

use super::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

#[derive(Clone, Default)]
struct CapturedLogs(Arc<Mutex<Vec<u8>>>);

impl CapturedLogs {
    fn text(&self) -> String {
        String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
    }
}

thread_local! {
    static THREAD_LOGS: std::cell::RefCell<Option<Arc<Mutex<Vec<u8>>>>> =
        const { std::cell::RefCell::new(None) };
}

/// Appends to the buffer the current thread is capturing into, if any.
struct ThreadLogWriter;

impl Write for ThreadLogWriter {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        THREAD_LOGS.with(|logs| {
            if let Some(logs) = &*logs.borrow() {
                logs.lock().unwrap().extend_from_slice(buffer);
            }
        });
        Ok(buffer.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Captures this test thread's `iskworks_esi` log output (debug and up). Every test
/// shares one global subscriber: per-test `set_default` subscribers
/// raced over which subscriber a log callsite was enabled for, so a
/// test running alongside others sometimes captured nothing.
fn capture_logs() -> CapturedLogs {
    static INSTALL: std::sync::Once = std::sync::Once::new();
    INSTALL.call_once(|| {
        let _ = tracing_subscriber::fmt()
            .with_ansi(false)
            .without_time()
            // Only this crate: reqwest's own debug logs carry full URLs.
            .with_env_filter("iskworks_esi=debug")
            .with_writer(|| ThreadLogWriter)
            .try_init();
    });
    let logs = CapturedLogs::default();
    THREAD_LOGS.with(|current| *current.borrow_mut() = Some(Arc::clone(&logs.0)));
    logs
}

#[test]
fn identity_claims_without_scope_deserialize_with_no_scopes() {
    let claims: Claims = serde_json::from_value(serde_json::json!({
        "sub": "CHARACTER:EVE:2112625428",
        "name": "Scope Free Pilot",
        "aud": ["client-id", "EVE Online"]
    }))
    .unwrap();

    assert!(claims.scp.into_set().is_empty());
}

#[test]
fn wallet_price_is_parsed_from_json_number_lexically() {
    let raw = serde_json::json!({
        "transaction_id": 11, "client_id": 22, "location_id": 33, "type_id": 34,
        "quantity": 100000, "unit_price": 4.2500, "is_buy": true, "is_personal": true,
        "journal_ref_id": 44, "date": "2026-07-25T12:00:00Z"
    });
    let value = parse_wallet(raw).unwrap();
    assert_eq!(value.unit_price, Decimal::from_str("4.25").unwrap());
    assert_eq!(
        value.unit_price * Decimal::from(100000),
        Decimal::from(425000)
    );
}

#[test]
fn wallet_journal_entries_keep_signed_exact_amounts_and_optional_fields() {
    let fee = parse_wallet_journal(serde_json::json!({
        "id": 1, "date": "2026-09-28T10:00:00Z", "ref_type": "brokers_fee",
        "amount": -12345.6700, "balance": 25240000000.1200,
        "first_party_id": 90000001, "second_party_id": 1000125,
        "context_id": 555, "context_id_type": "market_transaction_id",
        "description": "Broker fee", "tax": 0.5
    }))
    .unwrap();
    assert_eq!(fee.ref_type, "brokers_fee");
    assert_eq!(fee.amount, Decimal::from_str("-12345.67").unwrap());
    assert_eq!(
        fee.balance,
        Some(Decimal::from_str("25240000000.12").unwrap())
    );
    assert_eq!(
        fee.context_id_type.as_deref(),
        Some("market_transaction_id")
    );
    assert_eq!(fee.tax, Some(Decimal::from_str("0.5").unwrap()));

    let sparse = parse_wallet_journal(serde_json::json!({
        "id": 2, "date": "2026-09-28T10:00:00Z", "ref_type": "player_donation", "amount": 100
    }))
    .unwrap();
    assert_eq!(sparse.balance, None);
    assert_eq!(sparse.first_party_id, None);
    assert_eq!(sparse.description, None);
}

#[test]
fn wallet_journal_rejects_missing_or_overprecise_fields() {
    let base =
        serde_json::json!({"id": 3, "date": "2026-09-28T10:00:00Z", "ref_type": "x", "amount": 1});
    assert!(parse_wallet_journal(base.clone()).is_ok());
    for key in ["id", "date", "ref_type", "amount"] {
        let mut broken = base.clone();
        broken.as_object_mut().unwrap().remove(key);
        assert_eq!(
            parse_wallet_journal(broken),
            Err(EsiError::InvalidResponse),
            "{key}"
        );
    }
    let mut precise = base;
    precise["amount"] = serde_json::json!(1.23456);
    assert_eq!(
        parse_wallet_journal(precise),
        Err(EsiError::InvalidResponse)
    );
}

#[test]
fn wallet_balance_is_parsed_from_json_number_lexically() {
    let balance = parse_wallet_balance(serde_json::json!(25240000000.1200)).unwrap();
    assert_eq!(
        balance.balance,
        Decimal::from_str("25240000000.12").unwrap()
    );
    assert_eq!(
        parse_wallet_balance(serde_json::json!(-1)),
        Err(EsiError::InvalidResponse)
    );
}

#[test]
fn manufacturing_and_reaction_cost_indices_are_selected_from_industry_activities() {
    let raw = serde_json::json!({
        "solar_system_id": 30000772,
        "cost_indices": [
            { "activity": "copying", "cost_index": 0.0123 },
            { "activity": "manufacturing", "cost_index": 0.0979 },
            { "activity": "reaction", "cost_index": 0.0231 }
        ]
    });

    let value = parse_industry_system(raw).unwrap();
    assert_eq!(value.solar_system_id, 30_000_772);
    assert_eq!(value.manufacturing, Decimal::from_str("0.0979").unwrap());
    assert_eq!(value.reaction, Decimal::from_str("0.0231").unwrap());
}

#[test]
fn science_cost_indices_are_kept_when_present() {
    let raw = serde_json::json!({
        "solar_system_id": 30000772,
        "cost_indices": [
            { "activity": "copying", "cost_index": 0.0123 },
            { "activity": "invention", "cost_index": 0.076 },
            { "activity": "manufacturing", "cost_index": 0.0979 },
            { "activity": "reaction", "cost_index": 0.0231 }
        ]
    });

    let value = parse_industry_system(raw).unwrap();
    assert_eq!(value.invention, Some(Decimal::from_str("0.076").unwrap()));
    assert_eq!(value.copying, Some(Decimal::from_str("0.0123").unwrap()));
}

#[test]
fn a_missing_science_cost_index_is_not_an_invalid_response() {
    let raw = serde_json::json!({
        "solar_system_id": 30000772,
        "cost_indices": [
            { "activity": "manufacturing", "cost_index": 0.0979 },
            { "activity": "reaction", "cost_index": 0.0231 }
        ]
    });

    let value = parse_industry_system(raw).unwrap();
    assert_eq!(value.invention, None);
    assert_eq!(value.copying, None);
}

#[test]
fn industry_system_without_a_reaction_cost_index_is_an_invalid_response() {
    let raw = serde_json::json!({
        "solar_system_id": 30000772,
        "cost_indices": [
            { "activity": "manufacturing", "cost_index": 0.0979 }
        ]
    });

    assert!(matches!(
        parse_industry_system(raw),
        Err(EsiError::InvalidResponse)
    ));
}

#[test]
fn market_adjusted_price_keeps_average_price() {
    let raw = serde_json::json!({
        "type_id": 34,
        "adjusted_price": 3.689123456,
        "average_price": 4.25
    });

    let value = parse_adjusted_price(raw).unwrap();
    assert_eq!(value.type_id, 34);
    assert_eq!(
        value.adjusted_price,
        Decimal::from_str("3.689123456").unwrap()
    );
    assert_eq!(
        value.average_price,
        Some(Decimal::from_str("4.25").unwrap())
    );
}

#[test]
fn market_adjusted_price_without_average_price_has_none() {
    let raw = serde_json::json!({ "type_id": 34, "adjusted_price": 3.5 });

    assert_eq!(parse_adjusted_price(raw).unwrap().average_price, None);
}

#[test]
fn market_record_without_adjusted_price_is_not_an_eiv_observation() {
    let raw = serde_json::json!({
        "type_id": 35,
        "average_price": 12.5
    });

    assert_eq!(parse_adjusted_price(raw), Err(EsiError::InvalidResponse));
}

#[test]
fn parse_market_order_preserves_buy_and_sell_book_fields() {
    let buy = parse_market_order(serde_json::json!({
        "order_id": 7_386_855_683_i64,
        "type_id": 34,
        "location_id": 60_003_760,
        "system_id": 30_000_142,
        "is_buy_order": true,
        "price": 4.2500,
        "volume_remain": 100_000,
        "volume_total": 250_000,
        "min_volume": 1_000,
        "range": "region",
        "issued": "2026-07-25T12:00:00Z",
        "duration": 90
    }))
    .unwrap();
    let sell = parse_market_order(serde_json::json!({
        "order_id": 7_386_855_684_i64,
        "type_id": 34,
        "location_id": 60_003_760,
        "system_id": 30_000_142,
        "is_buy_order": false,
        "price": 4.5000,
        "volume_remain": 50_000,
        "volume_total": 50_000,
        "min_volume": 1,
        "range": "station",
        "issued": "2026-07-25T13:00:00Z",
        "duration": 30
    }))
    .unwrap();

    assert!(buy.is_buy_order);
    assert!(!sell.is_buy_order);
    assert_eq!(buy.price, Decimal::from_str("4.25").unwrap());
    assert_eq!(sell.price, Decimal::from_str("4.5").unwrap());
    assert_eq!(buy.volume_remain, 100_000);
    assert_eq!(buy.volume_total, 250_000);
    assert_eq!(buy.min_volume, 1_000);
    assert_eq!(buy.order_range, "region");
    assert_eq!(sell.order_range, "station");
    assert_eq!(
        buy.issued_at,
        DateTime::parse_from_rfc3339("2026-07-25T12:00:00Z")
            .unwrap()
            .with_timezone(&Utc)
    );
    assert_eq!(buy.duration_days, 90);
}

#[test]
fn parse_market_order_rejects_invalid_volumes_and_dates() {
    let invalid_volume = serde_json::json!({
        "order_id": 1,
        "type_id": 34,
        "location_id": 60_003_760,
        "system_id": 30_000_142,
        "is_buy_order": false,
        "price": 4.5,
        "volume_remain": -1,
        "volume_total": 1,
        "min_volume": 1,
        "range": "station",
        "issued": "2026-07-25T13:00:00Z",
        "duration": 30
    });
    let invalid_date = serde_json::json!({
        "order_id": 1,
        "type_id": 34,
        "location_id": 60_003_760,
        "system_id": 30_000_142,
        "is_buy_order": false,
        "price": 4.5,
        "volume_remain": 1,
        "volume_total": 1,
        "min_volume": 1,
        "range": "station",
        "issued": "not-a-date",
        "duration": 30
    });

    assert_eq!(
        parse_market_order(invalid_volume),
        Err(EsiError::InvalidResponse)
    );
    assert_eq!(
        parse_market_order(invalid_date),
        Err(EsiError::InvalidResponse)
    );
}

#[test]
fn parse_structure_market_order_fills_in_known_solar_system_id() {
    // Deliberately no "system_id" field -- structure order JSON never
    // has one, unlike region orders.
    let order = parse_structure_market_order(
        serde_json::json!({
            "order_id": 7_386_855_683_i64,
            "type_id": 34,
            "location_id": 1_050_487_654_321_i64,
            "is_buy_order": true,
            "price": 4.2500,
            "volume_remain": 100_000,
            "volume_total": 250_000,
            "min_volume": 1_000,
            "range": "region",
            "issued": "2026-07-25T12:00:00Z",
            "duration": 90
        }),
        30_000_505,
    )
    .unwrap();

    assert_eq!(order.system_id, 30_000_505);
    assert_eq!(order.location_id, 1_050_487_654_321);
    assert!(order.is_buy_order);
}

#[tokio::test]
async fn regional_market_orders_uses_public_filtered_endpoint_and_metadata() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = vec![0_u8; 4096];
        let read = socket.read(&mut request).await.unwrap();
        let request = String::from_utf8(request[..read].to_vec()).unwrap();
        assert!(request.starts_with(
            "GET /latest/markets/10000002/orders/?order_type=all&page=2&type_id=34 HTTP/1.1"
        ));
        assert!(request
            .to_ascii_lowercase()
            .contains("if-none-match: prior-etag"));
        let body = serde_json::json!([{
            "order_id": 7_386_855_683_i64,
            "type_id": 34,
            "location_id": 60_003_760,
            "system_id": 30_000_142,
            "is_buy_order": true,
            "price": 4.25,
            "volume_remain": 100_000,
            "volume_total": 250_000,
            "min_volume": 1_000,
            "range": "region",
            "issued": "2026-07-25T12:00:00Z",
            "duration": 90
        }])
        .to_string();
        let response = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\netag: next-etag\r\nexpires: Sat, 25 Jul 2026 12:05:00 GMT\r\nx-pages: 3\r\nx-esi-error-limit-remain: 97\r\nx-esi-error-limit-reset: 42\r\nconnection: close\r\n\r\n{body}",
            body.len()
        );
        socket.write_all(response.as_bytes()).await.unwrap();
    });
    let transport = HttpEsiTransport::public(format!("http://{address}"));

    let response = transport
        .regional_market_orders(10_000_002, 34, 2, Some("prior-etag"))
        .await
        .unwrap();
    server.await.unwrap();

    assert_eq!(response.records.len(), 1);
    assert_eq!(response.records[0].order_id, 7_386_855_683);
    assert_eq!(response.metadata.etag.as_deref(), Some("next-etag"));
    assert_eq!(response.metadata.pages, Some(3));
    assert_eq!(response.metadata.error_limit_remain, Some(97));
    assert_eq!(response.metadata.error_limit_reset, Some(42));
    assert_eq!(
        response.metadata.expires.as_deref(),
        Some("Sat, 25 Jul 2026 12:05:00 GMT")
    );
    assert_eq!(
        response.metadata.expires_at(),
        Some("2026-07-25T12:05:00Z".parse().unwrap())
    );
}

#[tokio::test]
async fn every_request_identifies_the_app_and_pins_the_compatibility_date() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = vec![0_u8; 4096];
        let read = socket.read(&mut request).await.unwrap();
        let request = String::from_utf8(request[..read].to_vec())
            .unwrap()
            .to_ascii_lowercase();
        let body = "[]";
        let response = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        );
        socket.write_all(response.as_bytes()).await.unwrap();
        request
    });
    let transport = HttpEsiTransport::public(format!("http://{address}"));

    transport.market_prices().await.unwrap();
    let request = server.await.unwrap();

    let user_agent = crate::client_identity::process_user_agent().to_ascii_lowercase();
    assert!(user_agent.starts_with("iskworks/"));
    assert!(
        request.contains(&format!("user-agent: {user_agent}\r\n")),
        "missing user-agent in {request}"
    );
    assert!(
        request.contains("x-compatibility-date: 2020-01-01\r\n"),
        "missing compatibility date in {request}"
    );
}

/// A fake ESI that answers each connection in turn with the next
/// canned response and records the request lines it saw.
async fn spawn_scripted_esi(
    responses: Vec<&'static str>,
) -> (String, tokio::task::JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        let mut seen = Vec::new();
        for response in responses {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = vec![0_u8; 4096];
            let read = socket.read(&mut request).await.unwrap();
            let request = String::from_utf8(request[..read].to_vec()).unwrap();
            seen.push(request.lines().next().unwrap_or_default().to_string());
            socket.write_all(response.as_bytes()).await.unwrap();
        }
        seen
    });
    (format!("http://{address}"), handle)
}

const UNAVAILABLE: &str =
    "HTTP/1.1 503 Service Unavailable\r\ncontent-length: 0\r\nconnection: close\r\n\r\n";
const EMPTY_LIST: &str = "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 2\r\nconnection: close\r\n\r\n[]";
const STATUS_OK: &str = concat!(
    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 70\r\nconnection: close\r\n\r\n",
    r#"{"players":0,"server_version":"1","start_time":"2026-10-07T11:00:40Z"}"#
);
// A cached answer from before downtime: 200, but the old server.
const STATUS_STALE: &str = concat!(
    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 70\r\nconnection: close\r\n\r\n",
    r#"{"players":0,"server_version":"1","start_time":"2026-10-06T11:04:12Z"}"#
);

fn during_downtime() -> DateTime<Utc> {
    "2026-10-07T11:01:00Z".parse().unwrap()
}

fn just_before_downtime() -> DateTime<Utc> {
    "2026-10-07T10:59:00Z".parse().unwrap()
}

#[tokio::test]
async fn nothing_is_sent_to_esi_just_before_downtime() {
    let transport = HttpEsiTransport::public("http://127.0.0.1:9".to_string())
        .with_downtime_guard(Arc::default(), just_before_downtime);

    assert_eq!(
        transport.market_prices().await,
        Err(EsiError::ServerDowntime {
            retry_after_seconds: Some(60)
        })
    );
}

#[tokio::test]
async fn downtime_checks_status_and_holds_requests_until_esi_is_back() {
    // One connection: the status check. A second request would find no
    // server and fail as `TemporaryFailure`, not `ServerDowntime`.
    let (base_url, server) = spawn_scripted_esi(vec![UNAVAILABLE]).await;
    let transport =
        HttpEsiTransport::public(base_url).with_downtime_guard(Arc::default(), during_downtime);

    assert!(matches!(
        transport.market_prices().await,
        Err(EsiError::ServerDowntime { .. })
    ));
    assert!(matches!(
        transport.market_prices().await,
        Err(EsiError::ServerDowntime { .. })
    ));
    assert_eq!(server.await.unwrap(), vec!["GET /latest/status/ HTTP/1.1"]);
}

#[tokio::test]
async fn a_healthy_status_check_ends_the_downtime_pause() {
    let (base_url, server) = spawn_scripted_esi(vec![STATUS_OK, EMPTY_LIST]).await;
    let transport =
        HttpEsiTransport::public(base_url).with_downtime_guard(Arc::default(), during_downtime);

    assert!(transport.market_prices().await.is_ok());
    assert_eq!(
        server.await.unwrap(),
        vec![
            "GET /latest/status/ HTTP/1.1",
            "GET /latest/markets/prices/ HTTP/1.1"
        ]
    );
}

#[tokio::test]
async fn a_status_answer_from_before_the_restart_keeps_the_pause() {
    // One connection: the status check. Sending the market request too would
    // find no server and fail as `TemporaryFailure`, not `ServerDowntime`.
    let (base_url, server) = spawn_scripted_esi(vec![STATUS_STALE]).await;
    let transport =
        HttpEsiTransport::public(base_url).with_downtime_guard(Arc::default(), during_downtime);

    assert!(matches!(
        transport.market_prices().await,
        Err(EsiError::ServerDowntime { .. })
    ));
    assert_eq!(server.await.unwrap(), vec!["GET /latest/status/ HTTP/1.1"]);
}

fn mid_morning() -> DateTime<Utc> {
    "2026-10-07T08:00:00Z".parse().unwrap()
}

#[tokio::test]
async fn a_gateway_error_outside_downtime_pauses_until_status_is_healthy() {
    // An emergency downtime: the market call gets a 503, so the next call
    // checks /status/ (still down) instead of sending, and the one after
    // waits for the next check. A third connection would find no server.
    let (base_url, server) = spawn_scripted_esi(vec![UNAVAILABLE, UNAVAILABLE]).await;
    let transport =
        HttpEsiTransport::public(base_url).with_downtime_guard(Arc::default(), mid_morning);

    assert!(transport.market_prices().await.is_err());
    for _ in 0..2 {
        assert!(matches!(
            transport.market_prices().await,
            Err(EsiError::ServerDowntime { .. })
        ));
    }
    assert_eq!(
        server.await.unwrap(),
        vec![
            "GET /latest/markets/prices/ HTTP/1.1",
            "GET /latest/status/ HTTP/1.1"
        ]
    );
}

#[tokio::test]
async fn availability_reports_downtime_without_extra_esi_requests() {
    let (base_url, server) = spawn_scripted_esi(vec![UNAVAILABLE]).await;
    let transport =
        HttpEsiTransport::public(base_url).with_downtime_guard(Arc::default(), during_downtime);

    // The first check probes; the second reuses its answer.
    for _ in 0..2 {
        let availability = transport.availability().await;
        assert!(availability.downtime);
        assert!(availability.retry_after_seconds.is_some());
    }
    assert_eq!(server.await.unwrap().len(), 1);

    let outside = HttpEsiTransport::public("http://127.0.0.1:9".to_string());
    assert_eq!(outside.availability().await, EsiAvailability::default());
}

#[tokio::test]
async fn a_429_holds_further_requests_to_that_route_group_until_retry_after() {
    // One connection only: a second request reaching the network would
    // fail as `TemporaryFailure`, not `RateLimited`.
    let (base_url, server) = spawn_scripted_esi(vec![
        "HTTP/1.1 429 Too Many Requests\r\nretry-after: 45\r\nx-ratelimit-group: market-order\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
    ])
    .await;
    let transport = HttpEsiTransport::public(base_url);

    assert_eq!(
        transport
            .regional_market_orders(10_000_002, 34, 1, None)
            .await,
        Err(EsiError::RateLimited {
            retry_after_seconds: Some(45)
        })
    );
    assert!(matches!(
        transport
            .regional_market_orders(10_000_043, 35, 1, None)
            .await,
        Err(EsiError::RateLimited {
            retry_after_seconds: Some(1..=45)
        })
    ));
    assert_eq!(server.await.unwrap().len(), 1);
}

#[test]
fn retry_after_is_whatever_wait_esi_asked_for() {
    let seconds = std::time::Duration::from_secs;
    assert_eq!(
        EsiError::RateLimited {
            retry_after_seconds: Some(30)
        }
        .retry_after(),
        Some(seconds(30))
    );
    assert_eq!(
        EsiError::EsiErrorLimit {
            reset_seconds: Some(12)
        }
        .retry_after(),
        Some(seconds(12))
    );
    assert_eq!(
        EsiError::ServerDowntime {
            retry_after_seconds: Some(90)
        }
        .retry_after(),
        Some(seconds(90))
    );
    assert_eq!(EsiError::TemporaryFailure.retry_after(), None);
    assert_eq!(
        EsiError::RateLimited {
            retry_after_seconds: None
        }
        .retry_after(),
        None
    );
}

#[test]
fn only_the_real_esi_host_waits_out_tranquility_downtime() {
    assert!(downtime_guard_for("https://esi.evetech.net").is_some());
    assert!(downtime_guard_for("http://127.0.0.1:8080").is_none());
    assert!(downtime_guard_for("not a url").is_none());
}

#[tokio::test]
async fn character_industry_jobs_asks_for_completed_jobs_too() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = vec![0_u8; 4096];
        let read = socket.read(&mut request).await.unwrap();
        let request = String::from_utf8(request[..read].to_vec()).unwrap();
        assert!(request.starts_with(
            "GET /latest/characters/2119000001/industry/jobs/?include_completed=true HTTP/1.1"
        ));
        let body = serde_json::json!([{
            "job_id": 1,
            "activity_id": 1,
            "blueprint_id": 1_040_000_000_001_i64,
            "blueprint_type_id": 691,
            "facility_id": 60_003_760,
            "runs": 2,
            "successful_runs": 2,
            "status": "delivered",
            "start_date": "2026-09-09T00:00:00Z",
            "end_date": "2026-09-09T01:00:00Z",
            "completed_date": "2026-09-09T02:00:00Z",
        }])
        .to_string();
        let response = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        );
        socket.write_all(response.as_bytes()).await.unwrap();
    });
    let transport = HttpEsiTransport::public(format!("http://{address}"));

    let response = transport
        .character_industry_jobs("jobs-token", 2_119_000_001)
        .await
        .unwrap();
    server.await.unwrap();

    assert_eq!(response.records.len(), 1);
    assert_eq!(response.records[0].status, "delivered");
    assert_eq!(response.records[0].blueprint_id, Some(1_040_000_000_001));
}

#[tokio::test]
async fn structure_market_orders_uses_bearer_auth_and_paginates() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = vec![0_u8; 4096];
        let read = socket.read(&mut request).await.unwrap();
        let request = String::from_utf8(request[..read].to_vec()).unwrap();
        assert!(
            request.starts_with("GET /latest/markets/structures/1050487654321/?page=2 HTTP/1.1")
        );
        assert!(request
            .to_ascii_lowercase()
            .contains("authorization: bearer structure-market-token"));
        // No type_id filter -- the structure endpoint returns every type
        // in the structure, unlike the region endpoint.
        let body = serde_json::json!([{
            "order_id": 7_386_855_683_i64,
            "type_id": 34,
            "location_id": 1_050_487_654_321_i64,
            "is_buy_order": false,
            "price": 4.2500,
            "volume_remain": 100_000,
            "volume_total": 250_000,
            "min_volume": 1_000,
            "range": "station",
            "issued": "2026-07-25T12:00:00Z",
            "duration": 90
        }])
        .to_string();
        let response = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nx-pages: 1\r\nconnection: close\r\n\r\n{body}",
            body.len()
        );
        socket.write_all(response.as_bytes()).await.unwrap();
    });
    let transport = HttpEsiTransport::public(format!("http://{address}"));

    let response = transport
        .structure_market_orders(
            "structure-market-token",
            1_050_487_654_321,
            30_000_505,
            2,
            None,
        )
        .await
        .unwrap();
    server.await.unwrap();

    assert_eq!(response.records.len(), 1);
    assert_eq!(response.records[0].order_id, 7_386_855_683);
    assert_eq!(response.records[0].system_id, 30_000_505);
    assert_eq!(response.metadata.pages, Some(1));
}

#[tokio::test]
async fn universe_names_posts_ids_and_accepts_partial_results() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = vec![0_u8; 4096];
        let read = socket.read(&mut request).await.unwrap();
        let request = String::from_utf8(request[..read].to_vec()).unwrap();
        assert!(request.starts_with("POST /latest/universe/names/ HTTP/1.1"));
        assert!(request.contains("[2119000222,9999999999]"));
        let body = serde_json::json!([{
            "id": 2_119_000_222_i64,
            "name": "Caldari Navy",
            "category": "corporation"
        }])
        .to_string();
        let response = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        );
        socket.write_all(response.as_bytes()).await.unwrap();
    });
    let transport = HttpEsiTransport::public(format!("http://{address}"));

    let names = transport
        .universe_names(&[2_119_000_222, 9_999_999_999])
        .await
        .unwrap();
    server.await.unwrap();

    assert_eq!(
        names,
        vec![EveEntityName {
            id: 2_119_000_222,
            name: "Caldari Navy".into(),
            category: "corporation".into(),
        }]
    );
}

#[tokio::test]
async fn market_http_failure_logs_safe_request_context() {
    const SENSITIVE_BODY: &str = "sensitive upstream response";
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = vec![0_u8; 4096];
        let _ = socket.read(&mut request).await.unwrap();
        let response = format!(
            "HTTP/1.1 503 Service Unavailable\r\ncontent-type: text/plain\r\ncontent-length: {}\r\nx-esi-error-limit-remain: 12\r\nx-esi-error-limit-reset: 41\r\nconnection: close\r\n\r\n{body}",
            SENSITIVE_BODY.len(),
            body = SENSITIVE_BODY
        );
        socket.write_all(response.as_bytes()).await.unwrap();
    });
    let logs = capture_logs();
    let transport = HttpEsiTransport::public(format!("http://{address}"));

    let result = transport
        .regional_market_orders(10_000_002, 34, 2, None)
        .await;
    server.await.unwrap();

    assert_eq!(result, Err(EsiError::TemporaryFailure));
    let output = logs.text();
    assert!(output.contains("esi market request failed"), "{output}");
    assert!(output.contains("region_id=10000002"), "{output}");
    assert!(output.contains("type_id=34"), "{output}");
    assert!(output.contains("page=2"), "{output}");
    assert!(output.contains("status=503"), "{output}");
    assert!(output.contains("category=\"http_server\""), "{output}");
    assert!(!output.contains(SENSITIVE_BODY), "{output}");
}

#[tokio::test]
async fn closed_market_connection_logs_normalized_request_cause() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = vec![0_u8; 4096];
        let _ = socket.read(&mut request).await.unwrap();
        drop(socket);
    });
    let logs = capture_logs();
    let transport = HttpEsiTransport::public(format!("http://{address}"));

    let result = transport
        .regional_market_orders(10_000_002, 621, 1, None)
        .await;
    server.await.unwrap();

    assert_eq!(result, Err(EsiError::TemporaryFailure));
    let output = logs.text();
    assert!(output.contains("esi market request failed"), "{output}");
    assert!(output.contains("type_id=621"), "{output}");
    assert!(
        output.contains("cause=\"connection_closed\"")
            || output.contains("cause=\"connection_reset\"")
            || output.contains("cause=\"incomplete_message\""),
        "{output}"
    );
    assert!(output.contains("is_request=true"), "{output}");
    assert!(!output.contains(&format!("http://{address}")), "{output}");
}

#[tokio::test]
async fn market_request_builder_failure_is_permanent() {
    let transport = HttpEsiTransport::public(String::new());

    let result = transport
        .regional_market_orders(10_000_002, 587, 1, None)
        .await;

    assert_eq!(result, Err(EsiError::PermanentFailure));
}

#[tokio::test]
async fn successful_market_request_is_logged_at_debug() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = vec![0_u8; 4096];
        let _ = socket.read(&mut request).await.unwrap();
        let body = "[]";
        let response = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nx-pages: 1\r\nx-esi-error-limit-remain: 99\r\nx-esi-error-limit-reset: 7\r\nconnection: close\r\n\r\n{body}",
            body.len()
        );
        socket.write_all(response.as_bytes()).await.unwrap();
    });
    let logs = capture_logs();
    let transport = HttpEsiTransport::public(format!("http://{address}"));

    let result = transport
        .regional_market_orders(10_000_002, 34, 1, None)
        .await
        .unwrap();
    server.await.unwrap();

    assert!(result.records.is_empty());
    let output = logs.text();
    assert!(output.contains("esi market request completed"), "{output}");
    assert!(output.contains("type_id=34"), "{output}");
    assert!(output.contains("page=1"), "{output}");
    assert!(output.contains("status=200"), "{output}");
    assert!(output.contains("page_count=1"), "{output}");
}

#[test]
fn token_debug_is_redacted() {
    let token = RefreshedToken {
        access_token: "access-secret".into(),
        rotated_refresh_token: Some("refresh-secret".into()),
        expires_at: Utc::now(),
        identity: Identity {
            character_id: 1,
            character_name: "Pilot".into(),
            scopes: BTreeSet::new(),
        },
    };
    let debug = format!("{token:?}");
    assert!(!debug.contains("access-secret"));
    assert!(!debug.contains("refresh-secret"));
}

#[test]
fn parse_character_public_info_reads_identity_corp_and_security_status() {
    let raw = serde_json::json!({
        "name": "Aeva Stark",
        "corporation_id": 98_000_001,
        "security_status": -0.283_45,
    });
    let info = parse_character_public_info(2_119_000_001, raw).unwrap();
    assert_eq!(info.character_id, 2_119_000_001);
    assert_eq!(info.name, "Aeva Stark");
    assert_eq!(info.corporation_id, 98_000_001);
    assert_eq!(info.alliance_id, None);
    assert_eq!(
        info.security_status,
        Some(rust_decimal::Decimal::from_str("-0.28345").unwrap())
    );
}

#[test]
fn parse_character_public_info_keeps_the_alliance() {
    let raw = serde_json::json!({
        "name": "Aeva Stark",
        "corporation_id": 98_000_001,
        "alliance_id": 99_000_001,
    });
    let info = parse_character_public_info(2_119_000_001, raw).unwrap();
    assert_eq!(info.alliance_id, Some(99_000_001));
}

#[test]
fn parse_character_public_info_rejects_a_missing_name() {
    let raw = serde_json::json!({ "corporation_id": 98_000_001 });
    assert!(parse_character_public_info(2_119_000_001, raw).is_err());
}

#[test]
fn parse_character_location_reads_solar_system_and_optional_docking_point() {
    let raw = serde_json::json!({
        "solar_system_id": 30_000_142,
        "station_id": 60_003_760,
    });
    let location = parse_character_location(raw).unwrap();
    assert_eq!(location.solar_system_id, 30_000_142);
    assert_eq!(location.station_id, Some(60_003_760));
    assert_eq!(location.structure_id, None);
}

#[test]
fn parse_character_skills_reads_total_sp_and_skill_entries() {
    let raw = serde_json::json!({
        "total_sp": 61_200_000_i64,
        "unallocated_sp": 500_000_i64,
        "skills": [
            {
                "skill_id": 3380,
                "active_skill_level": 5,
                "trained_skill_level": 5,
                "skillpoints_in_skill": 1_280_000_i64,
            }
        ],
    });
    let skills = parse_character_skills(raw).unwrap();
    assert_eq!(skills.total_sp, 61_200_000);
    assert_eq!(skills.unallocated_sp, Some(500_000));
    assert_eq!(skills.skills.len(), 1);
    assert_eq!(skills.skills[0].skill_id, 3380);
    assert_eq!(skills.skills[0].active_skill_level, 5);
}

#[test]
fn parse_character_skill_queue_entry_reads_finish_date_when_present() {
    let raw = serde_json::json!({
        "skill_id": 3327,
        "finished_level": 5,
        "queue_position": 0,
        "start_date": "2026-08-20T00:00:00Z",
        "finish_date": "2026-08-26T06:44:00Z",
    });
    let entry = parse_character_skill_queue_entry(raw).unwrap();
    assert_eq!(entry.skill_id, 3327);
    assert_eq!(entry.finished_level, 5);
    assert!(entry.finish_date.is_some());
}

#[test]
fn parse_character_skill_queue_entry_allows_an_unstarted_future_entry() {
    let raw = serde_json::json!({
        "skill_id": 3336,
        "finished_level": 5,
        "queue_position": 1,
    });
    let entry = parse_character_skill_queue_entry(raw).unwrap();
    assert!(entry.start_date.is_none());
    assert!(entry.finish_date.is_none());
}

#[test]
fn parse_character_skill_queue_entry_reads_sp_bounds_when_present() {
    let raw = serde_json::json!({
        "skill_id": 3327,
        "finished_level": 5,
        "queue_position": 0,
        "start_date": "2026-08-20T00:00:00Z",
        "finish_date": "2026-08-26T06:44:00Z",
        "training_start_sp": 45_000,
        "level_start_sp": 40_000,
        "level_end_sp": 256_000,
    });
    let entry = parse_character_skill_queue_entry(raw).unwrap();
    assert_eq!(entry.training_start_sp, Some(45_000));
    assert_eq!(entry.level_start_sp, Some(40_000));
    assert_eq!(entry.level_end_sp, Some(256_000));
}

#[test]
fn parse_character_skill_queue_entry_allows_missing_sp_bounds() {
    let raw = serde_json::json!({
        "skill_id": 3336,
        "finished_level": 5,
        "queue_position": 1,
    });
    let entry = parse_character_skill_queue_entry(raw).unwrap();
    assert_eq!(entry.training_start_sp, None);
    assert_eq!(entry.level_start_sp, None);
    assert_eq!(entry.level_end_sp, None);
}

#[test]
fn parse_character_planet_reads_the_colony_header() {
    let planet = parse_character_planet(serde_json::json!({
        "last_update": "2026-10-01T06:23:47Z",
        "num_pins": 14,
        "owner_id": 2_119_000_001_i64,
        "planet_id": 40_009_077,
        "planet_type": "barren",
        "solar_system_id": 30_000_142,
        "upgrade_level": 5
    }))
    .unwrap();
    assert_eq!(planet.planet_id, 40_009_077);
    assert_eq!(planet.planet_type, "barren");
    assert_eq!(planet.upgrade_level, 5);
    assert_eq!(
        planet.last_update,
        "2026-10-01T06:23:47Z".parse::<DateTime<Utc>>().unwrap()
    );
}

#[test]
fn parse_character_planet_detail_reads_extractors_factories_and_contents() {
    let detail = parse_character_planet_detail(&serde_json::json!({
        "links": [],
        "routes": [],
        "pins": [
            {
                "pin_id": 1, "type_id": 3_060, "latitude": 1.0, "longitude": 1.0,
                "install_time": "2026-09-28T06:00:00Z",
                "expiry_time": "2026-10-05T06:00:00Z",
                "last_cycle_start": "2026-10-01T06:00:00Z",
                "extractor_details": {
                    "cycle_time": 1_800, "head_radius": 0.01,
                    "heads": [{"head_id": 0, "latitude": 1.0, "longitude": 1.0},
                              {"head_id": 1, "latitude": 1.0, "longitude": 1.0}],
                    "product_type_id": 2_268, "qty_per_cycle": 6_000
                }
            },
            {
                "pin_id": 2, "type_id": 2_470, "latitude": 1.0, "longitude": 1.0,
                "factory_details": {"schematic_id": 65},
                "contents": [{"type_id": 2_389, "amount": 40}]
            },
            {
                "pin_id": 3, "type_id": 2_544, "latitude": 1.0, "longitude": 1.0,
                "schematic_id": null,
                "contents": [{"type_id": 9_838, "amount": 1_250}]
            }
        ]
    }))
    .unwrap();

    assert_eq!(detail.pins.len(), 3);
    assert_eq!(
        detail.pins[0].extractor,
        Some(PlanetExtractorObservation {
            product_type_id: 2_268,
            qty_per_cycle: 6_000,
            cycle_time_seconds: 1_800,
            head_count: 2,
        })
    );
    assert!(detail.pins[0].expiry_time.is_some());
    assert_eq!(detail.pins[1].schematic_id, Some(65));
    assert_eq!(detail.pins[1].extractor, None);
    assert_eq!(detail.pins[2].schematic_id, None);
    assert_eq!(
        detail.pins[2].contents,
        vec![PlanetPinContentObservation {
            type_id: 9_838,
            amount: 1_250
        }]
    );
}

#[test]
fn parse_character_industry_job_reads_the_full_esi_row_shape() {
    let raw = serde_json::json!({
        "job_id": 500_123,
        "activity_id": 8,
        "blueprint_id": 1_040_000_000_001_i64,
        "blueprint_type_id": 691,
        "blueprint_location_id": 1_030_000_000_001_i64,
        "output_location_id": 1_030_000_000_002_i64,
        "installer_id": 2_119_000_001_i64,
        "product_type_id": 11_378,
        "facility_id": 1_050_474_463_169_i64,
        "station_id": 60_003_760,
        "runs": 10,
        "licensed_runs": 200,
        "cost": 1_234_567.89,
        "probability": 0.462,
        "duration": 39_600,
        "status": "active",
        "start_date": "2026-09-09T00:00:00Z",
        "end_date": "2026-09-09T11:00:00Z",
    });
    let job = parse_character_industry_job(raw).unwrap();
    assert_eq!(job.job_id, 500_123);
    assert_eq!(job.blueprint_id, Some(1_040_000_000_001));
    assert_eq!(job.activity_id, 8);
    assert_eq!(job.product_type_id, Some(11_378));
    assert_eq!(job.station_id, Some(60_003_760));
    assert_eq!(job.runs, 10);
    assert_eq!(job.licensed_runs, Some(200));
    assert_eq!(job.cost, Some(Decimal::from_str("1234567.89").unwrap()));
    assert_eq!(job.probability, Some(Decimal::from_str("0.462").unwrap()));
    assert_eq!(job.duration_seconds, Some(39_600));
    assert!(job.pause_date.is_none());
}

#[test]
fn parse_character_industry_job_tolerates_a_minimal_active_row() {
    let raw = serde_json::json!({
        "job_id": 1,
        "activity_id": 1,
        "blueprint_type_id": 691,
        "facility_id": 60_003_760,
        "status": "active",
        "start_date": "2026-09-09T00:00:00Z",
        "end_date": "2026-09-09T01:00:00Z",
    });
    let job = parse_character_industry_job(raw).unwrap();
    assert_eq!(job.runs, 1);
    assert_eq!(job.product_type_id, None);
    assert_eq!(job.cost, None);
    assert_eq!(job.probability, None);
}

#[test]
fn sort_skill_queue_entries_normalizes_to_queue_position_ascending() {
    let make = |queue_position: i64| CharacterSkillQueueEntry {
        skill_id: queue_position,
        finished_level: 1,
        queue_position,
        start_date: None,
        finish_date: None,
        training_start_sp: None,
        level_start_sp: None,
        level_end_sp: None,
    };
    let out_of_order = vec![make(2), make(0), make(1)];
    let sorted = sort_skill_queue_entries(out_of_order);
    assert_eq!(
        sorted.iter().map(|e| e.queue_position).collect::<Vec<_>>(),
        vec![0, 1, 2]
    );
}

#[test]
fn parse_character_industry_job_reads_activity_and_lifecycle_dates() {
    let raw = serde_json::json!({
        "job_id": 500_001,
        "activity_id": 1,
        "blueprint_type_id": 691,
        "facility_id": 1_050_474_463_169_i64,
        "status": "active",
        "start_date": "2026-08-20T00:00:00Z",
        "end_date": "2026-08-20T04:12:00Z",
    });
    let job = parse_character_industry_job(raw).unwrap();
    assert_eq!(job.job_id, 500_001);
    assert_eq!(job.activity_id, 1);
    assert_eq!(job.status, "active");
}

// --- explicit HTTP failure bounds ---------------------------------------
//
// The shared client (`build_client`) carries ESI_CONNECT_TIMEOUT /
// ESI_REQUEST_TIMEOUT. These prove a wedged upstream resolves as the
// retryable `TemporaryFailure` -- including a stall that only surfaces
// while the response *body* is being read -- instead of occupying the
// caller (and a market/character concurrency slot) forever, while a
// genuinely malformed complete body still maps to `InvalidResponse`.
//
// `#[tokio::test(start_paused = true)]` freezes the clock and lets the
// runtime auto-advance virtual time to the next pending timer once every
// task is parked -- so the request-timeout deadline fires deterministically
// and no test waits a real 30 seconds.

/// Accepts the connection, reads the request, then holds the socket open
/// forever without writing a byte. Returns the base URL and the server
/// task (kept alive by the caller binding it).
async fn spawn_blackhole() -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut buffer = vec![0_u8; 4096];
        let _ = socket.read(&mut buffer).await;
        // Never respond; never close. The client must bail out on its
        // own request timeout, not on EOF.
        std::future::pending::<()>().await;
        drop(socket);
    });
    (format!("http://{address}"), handle)
}

#[tokio::test(start_paused = true)]
async fn hung_regional_market_request_is_bounded_as_temporary_failure() {
    let (base_url, _server) = spawn_blackhole().await;
    let transport = HttpEsiTransport::public(base_url);

    let result = transport
        .regional_market_orders(10_000_002, 34, 1, None)
        .await;

    assert!(
        matches!(result, Err(EsiError::TemporaryFailure)),
        "a never-answering upstream must time out as retryable, got {result:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn hung_public_json_helper_request_is_bounded_as_temporary_failure() {
    // character_public_info -> get_public_json
    let (base_url, _server) = spawn_blackhole().await;
    let transport = HttpEsiTransport::public(base_url);

    let result = transport.character_public_info(2_119_000_001).await;

    assert!(
        matches!(result, Err(EsiError::TemporaryFailure)),
        "get_public_json path must be bounded, got {result:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn hung_authenticated_json_helper_request_is_bounded_as_temporary_failure() {
    // character_location -> get_json (bearer auth)
    let (base_url, _server) = spawn_blackhole().await;
    let transport = HttpEsiTransport::public(base_url);

    let result = transport
        .character_location("dummy-access-token", 2_119_000_001)
        .await;

    assert!(
        matches!(result, Err(EsiError::TemporaryFailure)),
        "get_json path must be bounded, got {result:?}"
    );
}

/// Once ESI reports the error budget nearly spent, the next call fails
/// fast with `EsiErrorLimit` and never reaches the network -- the server
/// below only answers once and is gone by the second call, so reaching
/// it would surface as a connection failure instead.
#[tokio::test]
async fn a_nearly_exhausted_error_limit_pauses_further_esi_requests() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = vec![0_u8; 4096];
        let _ = socket.read(&mut request).await.unwrap();
        let response = "HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nx-esi-error-limit-remain: 5\r\nx-esi-error-limit-reset: 30\r\nconnection: close\r\n\r\n";
        socket.write_all(response.as_bytes()).await.unwrap();
    });
    let transport = HttpEsiTransport::public(format!("http://{address}"))
        .with_error_limit_guard(Arc::new(ErrorLimitGuard::default()));

    let first = transport.industry_systems().await;
    server.await.unwrap();
    assert!(
        matches!(first, Err(EsiError::PermanentFailure)),
        "{first:?}"
    );

    let second = transport.industry_systems().await;
    assert!(
        matches!(
            second,
            Err(EsiError::EsiErrorLimit {
                reset_seconds: Some(_)
            })
        ),
        "{second:?}"
    );
}

#[tokio::test]
async fn a_420_is_an_error_limit_failure() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = vec![0_u8; 4096];
        let _ = socket.read(&mut request).await.unwrap();
        let response = "HTTP/1.1 420 Enhance Your Calm\r\ncontent-length: 0\r\nx-esi-error-limit-remain: 0\r\nx-esi-error-limit-reset: 17\r\nconnection: close\r\n\r\n";
        socket.write_all(response.as_bytes()).await.unwrap();
    });
    let transport = HttpEsiTransport::public(format!("http://{address}"))
        .with_error_limit_guard(Arc::new(ErrorLimitGuard::default()));

    let result = transport.industry_systems().await;
    server.await.unwrap();
    assert!(
        matches!(
            result,
            Err(EsiError::EsiErrorLimit {
                reset_seconds: Some(17)
            })
        ),
        "{result:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn hung_oauth_token_request_is_bounded_as_temporary_failure() {
    // refresh -> token_request (the OAuth/SSO client shares the same bounds)
    let (base_url, _server) = spawn_blackhole().await;
    let transport = HttpEsiTransport::new(
        "client-id".to_string(),
        "http://localhost/callback".to_string(),
        format!("{base_url}/token"),
        format!("{base_url}/jwks"),
        base_url,
        "issuer".to_string(),
    );

    let result = transport.refresh("dummy-refresh-token").await;

    assert!(
        matches!(result, Err(EsiError::TemporaryFailure)),
        "OAuth token request must be bounded, got {result:?}"
    );
}

#[tokio::test]
async fn revoke_refresh_token_posts_to_the_sso_revoke_endpoint() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = vec![0_u8; 4096];
        let read = socket.read(&mut request).await.unwrap();
        let request = String::from_utf8(request[..read].to_vec()).unwrap();
        socket
            .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\nconnection: close\r\n\r\n")
            .await
            .unwrap();
        request
    });
    let base_url = format!("http://{address}");
    let transport = HttpEsiTransport::new(
        "client-id".to_string(),
        "http://localhost/callback".to_string(),
        format!("{base_url}/v2/oauth/token"),
        format!("{base_url}/jwks"),
        base_url,
        "issuer".to_string(),
    );

    transport
        .revoke_refresh_token("the-refresh-token")
        .await
        .unwrap();
    let request = server.await.unwrap();

    assert!(
        request.starts_with("POST /v2/oauth/revoke HTTP/1.1"),
        "{request}"
    );
    assert!(request.contains("token=the-refresh-token"), "{request}");
    assert!(
        request.contains("token_type_hint=refresh_token"),
        "{request}"
    );
    assert!(request.contains("client_id=client-id"), "{request}");
}

/// A revoked/expired refresh token (`invalid_grant`) means the user has to
/// reconnect; any other 400 from the token endpoint (e.g. `invalid_client`,
/// our own misconfiguration) must not be mistaken for that, or every
/// connection would be flagged for reconnection at once.
#[tokio::test]
async fn token_endpoint_invalid_grant_is_authorization_required() {
    for (error_code, expect_authorization_required) in
        [("invalid_grant", true), ("invalid_client", false)]
    {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = vec![0_u8; 4096];
            let _ = socket.read(&mut request).await.unwrap();
            let body = format!(
                r#"{{"error":"{error_code}","error_description":"Invalid refresh token. Token missing/expired."}}"#
            );
            let response = format!(
                "HTTP/1.1 400 Bad Request\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            socket.write_all(response.as_bytes()).await.unwrap();
        });
        let base_url = format!("http://{address}");
        let transport = HttpEsiTransport::new(
            "client-id".to_string(),
            "http://localhost/callback".to_string(),
            format!("{base_url}/token"),
            format!("{base_url}/jwks"),
            base_url,
            "issuer".to_string(),
        );

        let result = transport.refresh("revoked-refresh-token").await;
        server.await.unwrap();

        if expect_authorization_required {
            assert!(
                matches!(result, Err(EsiError::AuthorizationRequired)),
                "{error_code}: got {result:?}"
            );
        } else {
            assert!(
                matches!(result, Err(EsiError::PermanentFailure)),
                "{error_code}: got {result:?}"
            );
        }
    }
}

#[tokio::test(start_paused = true)]
async fn body_read_timeout_is_temporary_failure_not_invalid_response() {
    // 200 OK with headers promising more body than is ever delivered:
    // `send()` succeeds, `.json()` blocks on the missing bytes until the
    // request timeout elapses.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let _server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut buffer = vec![0_u8; 4096];
        let _ = socket.read(&mut buffer).await;
        socket
            .write_all(
                b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 4096\r\n\r\n[{",
            )
            .await
            .unwrap();
        std::future::pending::<()>().await;
        drop(socket);
    });
    let transport = HttpEsiTransport::public(format!("http://{address}"));

    let result = transport
        .regional_market_orders(10_000_002, 34, 1, None)
        .await;

    assert!(
        matches!(result, Err(EsiError::TemporaryFailure)),
        "a timeout during body read must be retryable, got {result:?}"
    );
}

#[tokio::test]
async fn complete_malformed_json_body_stays_invalid_response() {
    // A fully delivered but non-JSON body: a genuine decode failure that
    // the timeout classification must not swallow.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut buffer = vec![0_u8; 4096];
        let _ = socket.read(&mut buffer).await;
        let body = "not json at all";
        let response = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        );
        socket.write_all(response.as_bytes()).await.unwrap();
    });
    let transport = HttpEsiTransport::public(format!("http://{address}"));

    let result = transport
        .regional_market_orders(10_000_002, 34, 1, None)
        .await;
    server.await.unwrap();

    assert!(
        matches!(result, Err(EsiError::InvalidResponse)),
        "a complete malformed body must stay InvalidResponse, got {result:?}"
    );
}

#[test]
fn build_client_succeeds_with_bounds() {
    // build_client `.expect`s; this is the loud-failure guard rail.
    let _client = build_client();
    assert_eq!(ESI_CONNECT_TIMEOUT, std::time::Duration::from_secs(10));
    assert_eq!(ESI_REQUEST_TIMEOUT, std::time::Duration::from_secs(30));
}

// Throwaway 2048-bit RSA key (PKCS#1 DER) that only ever signs test JWTs.
const SSO_TEST_KEY_DER: &[u8] = include_bytes!("../testdata/sso_test_rsa_key.der");
const SSO_TEST_KEY_ID: &str = "JWT-Signature-Key";

/// Serves the test key's JWKS to a single request.
async fn spawn_jwks_server() -> (String, tokio::task::JoinHandle<()>) {
    let key = jsonwebtoken::EncodingKey::from_rsa_der(SSO_TEST_KEY_DER);
    let mut jwk = jsonwebtoken::jwk::Jwk::from_encoding_key(&key, Algorithm::RS256).unwrap();
    jwk.common.key_id = Some(SSO_TEST_KEY_ID.to_string());
    let body = serde_json::to_string(&JwkSet { keys: vec![jwk] }).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = vec![0_u8; 4096];
        let _ = socket.read(&mut request).await.unwrap();
        let response = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        );
        socket.write_all(response.as_bytes()).await.unwrap();
    });
    (format!("http://{address}"), handle)
}

fn sso_transport(base_url: String) -> HttpEsiTransport {
    HttpEsiTransport::new(
        "client-id".to_string(),
        "http://localhost/callback".to_string(),
        format!("{base_url}/v2/oauth/token"),
        format!("{base_url}/jwks"),
        base_url,
        "https://login.eveonline.com".to_string(),
    )
}

fn signed_sso_token(audience: serde_json::Value) -> String {
    let mut header = jsonwebtoken::Header::new(Algorithm::RS256);
    header.kid = Some(SSO_TEST_KEY_ID.to_string());
    let claims = serde_json::json!({
        "sub": "CHARACTER:EVE:2112625428",
        "name": "Test Pilot",
        "scp": ["esi-assets.read_assets.v1", "esi-industry.read_character_jobs.v1"],
        "aud": audience,
        "iss": "https://login.eveonline.com",
        "exp": (Utc::now() + Duration::minutes(20)).timestamp(),
        "owner": "owner-hash",
    });
    jsonwebtoken::encode(
        &header,
        &claims,
        &jsonwebtoken::EncodingKey::from_rsa_der(SSO_TEST_KEY_DER),
    )
    .unwrap()
}

#[tokio::test]
async fn validate_token_accepts_a_correctly_signed_sso_access_token() {
    let (base_url, _server) = spawn_jwks_server().await;
    let token = signed_sso_token(serde_json::json!(["client-id", "EVE Online"]));

    let (identity, owner_hash) = sso_transport(base_url)
        .validate_token(&token)
        .await
        .unwrap();

    assert_eq!(identity.character_id, 2_112_625_428);
    assert_eq!(identity.character_name, "Test Pilot");
    assert!(identity.scopes.contains("esi-assets.read_assets.v1"));
    assert_eq!(owner_hash.as_deref(), Some("owner-hash"));
}

#[tokio::test]
async fn sso_signing_keys_are_fetched_once_and_reused() {
    // The fake JWKS endpoint answers a single request.
    let (base_url, server) = spawn_jwks_server().await;
    let transport = sso_transport(base_url);
    let token = signed_sso_token(serde_json::json!(["client-id", "EVE Online"]));

    transport.validate_token(&token).await.unwrap();
    server.await.unwrap();
    let (identity, _) = transport.validate_token(&token).await.unwrap();
    assert_eq!(identity.character_id, 2_112_625_428);

    // An unknown key id doesn't trigger a refetch right after a fetch.
    let mut header = decode_header(&token).unwrap();
    header.kid = Some("rotated-key".to_string());
    let foreign = jsonwebtoken::encode(
        &header,
        &serde_json::json!({"sub": "CHARACTER:EVE:1"}),
        &jsonwebtoken::EncodingKey::from_rsa_der(SSO_TEST_KEY_DER),
    )
    .unwrap();
    assert_eq!(
        transport.validate_token(&foreign).await,
        Err(EsiError::InvalidIdentity)
    );
}

#[tokio::test]
async fn validate_token_rejects_a_tampered_signature() {
    let (base_url, _server) = spawn_jwks_server().await;
    let token = signed_sso_token(serde_json::json!(["client-id", "EVE Online"]));
    let (signed, signature) = token.rsplit_once('.').unwrap();
    let flipped = if signature.starts_with('A') { 'B' } else { 'A' };
    let tampered = format!("{signed}.{flipped}{}", &signature[1..]);

    let result = sso_transport(base_url).validate_token(&tampered).await;

    assert!(
        matches!(result, Err(EsiError::InvalidIdentity)),
        "{result:?}"
    );
}

#[tokio::test]
async fn validate_token_rejects_a_token_for_another_client() {
    let (base_url, _server) = spawn_jwks_server().await;
    let token = signed_sso_token(serde_json::json!(["other-client", "EVE Online"]));

    let result = sso_transport(base_url).validate_token(&token).await;

    assert!(
        matches!(result, Err(EsiError::InvalidIdentity)),
        "{result:?}"
    );
}

fn blueprint_with(material_efficiency: i16, time_efficiency: i16) -> BlueprintAssetObservation {
    BlueprintAssetObservation {
        item_id: 1,
        type_id: 691,
        location_id: 60_003_760,
        location_flag: "Hangar".to_string(),
        material_efficiency,
        time_efficiency,
        runs: -1,
        quantity: -1,
        raw: serde_json::json!({}),
    }
}

#[test]
fn blueprint_efficiency_must_be_within_the_games_ranges() {
    assert!(blueprint_with(0, 0).efficiency_in_range());
    assert!(blueprint_with(10, 20).efficiency_in_range());
    assert!(!blueprint_with(11, 20).efficiency_in_range());
    assert!(!blueprint_with(-1, 0).efficiency_in_range());
    assert!(!blueprint_with(10, 21).efficiency_in_range());
    assert!(!blueprint_with(0, -2).efficiency_in_range());
}

#[test]
fn an_out_of_range_blueprint_still_parses_so_the_caller_can_skip_it() {
    let parsed = parse_blueprint(serde_json::json!({
        "item_id": 1, "type_id": 691, "location_id": 60_003_760, "location_flag": "Hangar",
        "material_efficiency": 11, "time_efficiency": 20, "runs": -1, "quantity": -1,
    }))
    .unwrap();
    assert!(!parsed.efficiency_in_range());
}

mod metrics_recording {
    use super::*;
    use crate::metrics::test_support::Recorded;
    use metrics_util::debugging::DebuggingRecorder;

    const NOT_MODIFIED: &str =
        "HTTP/1.1 304 Not Modified\r\ncontent-length: 0\r\nconnection: close\r\n\r\n";
    const INVALID_GRANT: &str = concat!(
        "HTTP/1.1 400 Bad Request\r\ncontent-type: application/json\r\ncontent-length: 25\r\nconnection: close\r\n\r\n",
        r#"{"error":"invalid_grant"}"#
    );

    #[tokio::test]
    async fn every_request_is_counted_under_its_route_and_outcome() {
        let recorder = DebuggingRecorder::new();
        let snapshotter = recorder.snapshotter();
        let _guard = metrics::set_default_local_recorder(&recorder);
        let (base_url, server) =
            spawn_scripted_esi(vec![EMPTY_LIST, NOT_MODIFIED, UNAVAILABLE, INVALID_GRANT]).await;
        let transport = HttpEsiTransport::new(
            "client-id".to_string(),
            "http://localhost/callback".to_string(),
            format!("{base_url}/token"),
            format!("{base_url}/jwks"),
            base_url,
            "issuer".to_string(),
        );

        transport.market_prices().await.unwrap();
        transport
            .regional_market_orders(10_000_002, 34, 1, Some("\"etag\""))
            .await
            .unwrap();
        assert!(transport.industry_systems().await.is_err());
        assert!(transport.refresh("refresh-token").await.is_err());
        server.await.unwrap();
        // Nothing listens on port 9: no response at all.
        let unreachable = HttpEsiTransport::public("http://127.0.0.1:9".to_string());
        assert!(unreachable.universe_names(&[1]).await.is_err());

        let recorded = Recorded::take(&snapshotter);
        let requests = |route: &str, outcome: &str, status_class: &str| {
            recorded.counter(
                "iskworks_esi_requests_total",
                &[
                    ("route", route),
                    ("outcome", outcome),
                    ("status_class", status_class),
                ],
            )
        };
        assert_eq!(requests("/markets/prices/", "ok", "2xx"), 1);
        assert_eq!(
            requests("/markets/{region_id}/orders/", "not_modified", "3xx"),
            1
        );
        assert_eq!(requests("/industry/systems/", "server_error", "5xx"), 1);
        assert_eq!(requests("sso:token", "client_error", "4xx"), 1);
        assert_eq!(requests("/universe/names/", "transport_error", "none"), 1);
        assert_eq!(
            recorded.counter("iskworks_esi_requests_total", &[]),
            5,
            "nothing else was counted"
        );
        assert_eq!(
            recorded.counter(
                "iskworks_esi_pages_fetched_total",
                &[("route", "/markets/{region_id}/orders/")]
            ),
            1
        );
        assert_eq!(
            recorded.histogram_count("iskworks_esi_request_duration_seconds", &[]),
            5
        );
    }

    #[tokio::test]
    async fn a_request_a_guard_refuses_is_counted_as_blocked() {
        let recorder = DebuggingRecorder::new();
        let snapshotter = recorder.snapshotter();
        let _guard = metrics::set_default_local_recorder(&recorder);
        let (base_url, server) = spawn_scripted_esi(vec![
            "HTTP/1.1 429 Too Many Requests\r\nretry-after: 45\r\nx-ratelimit-group: market-order\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
        ])
        .await;
        let transport = HttpEsiTransport::public(base_url);

        for _ in 0..2 {
            assert!(transport
                .regional_market_orders(10_000_002, 34, 1, None)
                .await
                .is_err());
        }
        server.await.unwrap();

        let recorded = Recorded::take(&snapshotter);
        let route = ("route", "/markets/{region_id}/orders/");
        assert_eq!(
            recorded.counter(
                "iskworks_esi_requests_total",
                &[route, ("outcome", "rate_limited")]
            ),
            1
        );
        assert_eq!(
            recorded.counter(
                "iskworks_esi_requests_total",
                &[route, ("outcome", "blocked"), ("status_class", "none")]
            ),
            1
        );
        assert_eq!(
            recorded.histogram_count("iskworks_esi_request_duration_seconds", &[route]),
            1
        );
    }

    #[tokio::test]
    async fn downtime_pauses_and_status_probes_are_recorded() {
        let recorder = DebuggingRecorder::new();
        let snapshotter = recorder.snapshotter();
        let _guard = metrics::set_default_local_recorder(&recorder);
        let (base_url, server) = spawn_scripted_esi(vec![UNAVAILABLE]).await;
        let transport =
            HttpEsiTransport::public(base_url).with_downtime_guard(Arc::default(), during_downtime);

        // The first call probes /status/ (unhealthy); the second waits.
        for _ in 0..2 {
            assert!(transport.market_prices().await.is_err());
        }
        server.await.unwrap();

        let recorded = Recorded::take(&snapshotter);
        assert_eq!(
            recorded.counter(
                "iskworks_esi_downtime_probes_total",
                &[("result", "unhealthy")]
            ),
            1
        );
        assert_eq!(
            recorded.gauge("iskworks_esi_downtime_paused", &[]),
            Some(1.0)
        );
        assert_eq!(
            recorded.counter(
                "iskworks_esi_requests_total",
                &[("route", "/status/"), ("outcome", "server_error")]
            ),
            1
        );
        assert_eq!(
            recorded.counter(
                "iskworks_esi_requests_total",
                &[("route", "/markets/prices/"), ("outcome", "blocked")]
            ),
            2
        );
    }

    #[tokio::test]
    async fn token_refreshes_are_counted_by_result() {
        let recorder = DebuggingRecorder::new();
        let snapshotter = recorder.snapshotter();
        let _guard = metrics::set_default_local_recorder(&recorder);
        let (base_url, server) = spawn_scripted_esi(vec![INVALID_GRANT, UNAVAILABLE]).await;
        let transport = HttpEsiTransport::new(
            "client-id".to_string(),
            "http://localhost/callback".to_string(),
            format!("{base_url}/token"),
            format!("{base_url}/jwks"),
            base_url,
            "issuer".to_string(),
        );

        assert_eq!(
            transport.refresh("revoked").await,
            Err(EsiError::AuthorizationRequired)
        );
        assert_eq!(
            transport.refresh("refresh-token").await,
            Err(EsiError::TemporaryFailure)
        );
        server.await.unwrap();

        let recorded = Recorded::take(&snapshotter);
        let refreshes = |result: &str| {
            recorded.counter("iskworks_esi_token_refresh_total", &[("result", result)])
        };
        assert_eq!(refreshes("reauth_required"), 1);
        assert_eq!(refreshes("failed"), 1);
        assert_eq!(refreshes("success"), 0);
    }
}

#[test]
fn parse_calendar_event_reads_the_summary_and_response() {
    let event = parse_calendar_event(serde_json::json!({
        "event_date": "2026-10-20T18:00:00Z",
        "event_id": 1_234_567,
        "event_response": "tentative",
        "importance": 1,
        "title": "Fleet op"
    }))
    .unwrap();
    assert_eq!(event.event_id, 1_234_567);
    assert_eq!(event.title, "Fleet op");
    assert_eq!(event.importance, 1);
    assert_eq!(event.response, CalendarEventResponse::Tentative);
    assert_eq!(
        event.event_date,
        "2026-10-20T18:00:00Z".parse::<DateTime<Utc>>().unwrap()
    );
}

#[test]
fn parse_calendar_event_reads_unknown_or_missing_responses_as_not_responded() {
    let missing = parse_calendar_event(serde_json::json!({
        "event_date": "2026-10-20T18:00:00Z", "event_id": 1, "title": "x"
    }))
    .unwrap();
    let unknown = parse_calendar_event(serde_json::json!({
        "event_date": "2026-10-20T18:00:00Z", "event_id": 1, "title": "x",
        "event_response": "maybe"
    }))
    .unwrap();
    assert_eq!(missing.response, CalendarEventResponse::NotResponded);
    assert_eq!(unknown.response, CalendarEventResponse::NotResponded);
}

#[test]
fn parse_calendar_event_detail_keeps_the_raw_text_and_owner() {
    let detail = parse_calendar_event_detail(&serde_json::json!({
        "date": "2026-10-20T18:00:00Z",
        "duration": 90,
        "event_id": 1_234_567,
        "importance": 0,
        "owner_id": 98_000_001,
        "owner_name": "Test Corp",
        "owner_type": "corporation",
        "response": "accepted",
        "text": "<font size=\"12\">Form up</font><br>in Jita",
        "title": "Fleet op"
    }))
    .unwrap();
    assert_eq!(detail.duration_minutes, 90);
    assert_eq!(detail.owner_name.as_deref(), Some("Test Corp"));
    assert_eq!(detail.owner_type.as_deref(), Some("corporation"));
    assert_eq!(detail.text, "<font size=\"12\">Form up</font><br>in Jita");
}

#[tokio::test]
async fn character_calendar_pages_forward_with_from_event() {
    const PAGE: &str = concat!(
        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 109\r\nconnection: close\r\n\r\n",
        r#"[{"event_date":"2026-10-20T18:00:00Z","event_id":42,"event_response":"accepted","importance":0,"title":"Op"}]"#
    );
    let (base_url, server) = spawn_scripted_esi(vec![PAGE]).await;
    let transport = HttpEsiTransport::public(base_url);

    let response = transport
        .character_calendar("calendar-token", 2_119_000_001, Some(41))
        .await
        .unwrap();
    let seen = server.await.unwrap();

    assert_eq!(
        seen,
        vec!["GET /latest/characters/2119000001/calendar/?from_event=41 HTTP/1.1"]
    );
    assert_eq!(response.records.len(), 1);
    assert_eq!(response.records[0].event_id, 42);
    assert_eq!(
        response.records[0].response,
        CalendarEventResponse::Accepted
    );
}

#[test]
fn parse_character_order_reads_a_ranged_buy_order_with_escrow() {
    let order = parse_character_order(serde_json::json!({
        "duration": 90,
        "escrow": 1_105_200_000.0,
        "is_buy_order": true,
        "is_corporation": false,
        "issued": "2026-10-20T18:00:00Z",
        "location_id": 60_003_760,
        "min_volume": 1,
        "order_id": 6_512_345_678_i64,
        "price": 9210.0,
        "range": "5",
        "region_id": 10_000_002,
        "type_id": 40,
        "volume_remain": 120_000,
        "volume_total": 120_000
    }))
    .unwrap();
    assert!(order.is_buy_order);
    assert_eq!(order.order_range, "5");
    assert_eq!(order.region_id, 10_000_002);
    assert_eq!(
        order.escrow,
        Some(Decimal::from_str("1105200000.0").unwrap())
    );
    assert_eq!(order.price, Decimal::from_str("9210.0").unwrap());
    assert_eq!(order.duration_days, 90);
}

#[test]
fn parse_character_order_defaults_missing_buy_flag_and_min_volume_for_sell_orders() {
    // ESI omits `is_buy_order`, `escrow` and `min_volume` on sell orders.
    let order = parse_character_order(serde_json::json!({
        "duration": 90,
        "is_corporation": false,
        "issued": "2026-10-20T18:00:00Z",
        "location_id": 1_035_466_617_946_i64,
        "order_id": 6_512_345_679_i64,
        "price": 2_149_000_000.0,
        "range": "region",
        "region_id": 10_000_060,
        "type_id": 19_720,
        "volume_remain": 1,
        "volume_total": 2
    }))
    .unwrap();
    assert!(!order.is_buy_order);
    assert_eq!(order.escrow, None);
    assert_eq!(order.min_volume, 1);
    assert_eq!(order.volume_remain, 1);
    assert_eq!(order.volume_total, 2);
}

#[test]
fn parse_character_order_reads_the_price_lexically() {
    let order = parse_character_order(serde_json::json!({
        "duration": 30, "is_corporation": true, "issued": "2026-10-20T18:00:00Z",
        "location_id": 60_003_760, "order_id": 1, "price": 0.1,
        "range": "station", "region_id": 10_000_002, "type_id": 34,
        "volume_remain": 3, "volume_total": 3
    }))
    .unwrap();
    assert_eq!(order.price.to_string(), "0.1");
    assert!(order.is_corporation);
}

#[tokio::test]
async fn character_orders_reads_the_active_order_list() {
    const PAGE: &str = concat!(
        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 217\r\nconnection: close\r\n\r\n",
        r#"[{"duration":90,"is_corporation":false,"issued":"2026-10-20T18:00:00Z","location_id":60003760,"order_id":7,"price":312400000.0,"range":"region","region_id":10000002,"type_id":12005,"volume_remain":5,"volume_total":5}]"#
    );
    let (base_url, server) = spawn_scripted_esi(vec![PAGE]).await;
    let transport = HttpEsiTransport::public(base_url);

    let response = transport
        .character_orders("orders-token", 2_119_000_001)
        .await
        .unwrap();
    let seen = server.await.unwrap();

    assert_eq!(
        seen,
        vec!["GET /latest/characters/2119000001/orders/ HTTP/1.1"]
    );
    assert_eq!(response.records.len(), 1);
    assert_eq!(response.records[0].order_id, 7);
    assert_eq!(response.records[0].type_id, 12_005);
}

#[test]
fn parse_character_attributes_reads_every_field() {
    let raw = serde_json::json!({
        "charisma": 19,
        "intelligence": 20,
        "memory": 27,
        "perception": 27,
        "willpower": 17,
        "bonus_remaps": 1,
        "last_remap_date": "2026-03-01T12:00:00Z",
        "accrued_remap_cooldown_date": "2027-03-01T12:00:00Z",
    });
    let attributes = parse_character_attributes(raw).unwrap();
    assert_eq!(
        attributes,
        CharacterAttributesObservation {
            charisma: 19,
            intelligence: 20,
            memory: 27,
            perception: 27,
            willpower: 17,
            bonus_remaps: Some(1),
            last_remap_date: Some("2026-03-01T12:00:00Z".parse().unwrap()),
            accrued_remap_cooldown_date: Some("2027-03-01T12:00:00Z".parse().unwrap()),
        }
    );
}

#[test]
fn parse_character_attributes_allows_missing_remap_fields() {
    let raw = serde_json::json!({
        "charisma": 20,
        "intelligence": 20,
        "memory": 20,
        "perception": 20,
        "willpower": 20,
    });
    let attributes = parse_character_attributes(raw).unwrap();
    assert_eq!(attributes.bonus_remaps, None);
    assert_eq!(attributes.last_remap_date, None);
    assert_eq!(attributes.accrued_remap_cooldown_date, None);
}

#[test]
fn parse_character_attributes_rejects_a_missing_attribute() {
    let raw = serde_json::json!({
        "charisma": 20,
        "intelligence": 20,
        "memory": 20,
        "perception": 20,
    });
    assert!(matches!(
        parse_character_attributes(raw),
        Err(EsiError::InvalidResponse)
    ));
}

fn json_response(body: &str, extra_headers: &str) -> &'static str {
    Box::leak(
        format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\n{extra_headers}connection: close\r\n\r\n{body}",
            body.len()
        )
        .into_boxed_str(),
    )
}

#[test]
fn parse_character_contract_reads_an_item_exchange() {
    let contract = parse_character_contract(serde_json::json!({
        "acceptor_id": 0, "assignee_id": 0, "availability": "public",
        "buyout": 0.0, "collateral": 0.0, "contract_id": 803_052_961,
        "date_expired": "2026-12-25T18:00:00Z", "date_issued": "2026-12-15T18:00:00Z",
        "days_to_complete": 0, "end_location_id": 60_003_760, "for_corporation": false,
        "issuer_corporation_id": 98_000_001, "issuer_id": 2_119_000_001_i64,
        "price": 265_000_000.0, "reward": 0.0, "start_location_id": 60_003_760,
        "status": "outstanding", "title": "", "type": "item_exchange", "volume": 10_000.0
    }))
    .unwrap();
    assert_eq!(contract.contract_type, "item_exchange");
    assert_eq!(contract.status, "outstanding");
    assert_eq!(contract.assignee_id, None);
    assert_eq!(contract.acceptor_id, None);
    assert_eq!(contract.title, None);
    assert_eq!(
        contract.price,
        Some(Decimal::from_str("265000000.0").unwrap())
    );
    assert_eq!(contract.date_accepted, None);
}

#[test]
fn parse_character_contract_reads_an_accepted_courier() {
    let contract = parse_character_contract(serde_json::json!({
        "acceptor_id": 98_000_777, "assignee_id": 0, "availability": "public",
        "collateral": 450_000_000.0, "contract_id": 803_084_917,
        "date_accepted": "2026-12-15T09:09:00Z",
        "date_expired": "2026-12-29T09:00:00Z", "date_issued": "2026-12-14T23:09:00Z",
        "days_to_complete": 3, "end_location_id": 60_003_760, "for_corporation": false,
        "issuer_corporation_id": 98_000_001, "issuer_id": 2_119_000_001_i64,
        "reward": 18_000_000.0, "start_location_id": 1_035_466_617_946_i64,
        "status": "in_progress", "title": " Components for Jita ", "type": "courier",
        "volume": 12_500.0
    }))
    .unwrap();
    assert_eq!(contract.acceptor_id, Some(98_000_777));
    assert_eq!(contract.days_to_complete, Some(3));
    assert_eq!(contract.title.as_deref(), Some("Components for Jita"));
    assert_eq!(
        contract.date_accepted,
        Some("2026-12-15T09:09:00Z".parse().unwrap())
    );
    assert_eq!(contract.price, None);
}

#[test]
fn parse_character_contract_keeps_an_unknown_type_and_status() {
    let contract = parse_character_contract(serde_json::json!({
        "availability": "personal", "contract_id": 1,
        "date_expired": "2026-12-25T18:00:00Z", "date_issued": "2026-12-15T18:00:00Z",
        "for_corporation": true, "issuer_corporation_id": 2, "issuer_id": 3,
        "assignee_id": 4, "status": "brand_new_status", "type": "brand_new_type"
    }))
    .unwrap();
    assert_eq!(contract.contract_type, "brand_new_type");
    assert_eq!(contract.status, "brand_new_status");
    assert!(contract.for_corporation);
    assert_eq!(contract.assignee_id, Some(4));
}

#[test]
fn parse_character_contract_auction_keeps_buyout() {
    let contract = parse_character_contract(serde_json::json!({
        "availability": "public", "buyout": 55_000_000.0, "contract_id": 803_078_410,
        "date_expired": "2026-12-18T18:09:00Z", "date_issued": "2026-12-15T03:09:00Z",
        "issuer_corporation_id": 2, "issuer_id": 3, "price": 39_000_000.0,
        "status": "outstanding", "type": "auction"
    }))
    .unwrap();
    assert_eq!(
        contract.buyout,
        Some(Decimal::from_str("55000000.0").unwrap())
    );
    assert!(!contract.for_corporation);
}

#[test]
fn parse_character_contract_item_reads_a_bpc_and_an_asked_for_item() {
    let bpc = parse_character_contract_item(serde_json::json!({
        "is_included": true, "is_singleton": true, "quantity": 1,
        "raw_quantity": -2, "record_id": 5_395_171_885_i64, "type_id": 1151
    }))
    .unwrap();
    assert_eq!(bpc.raw_quantity, Some(-2));
    assert!(bpc.is_included);
    let wanted = parse_character_contract_item(serde_json::json!({
        "is_included": false, "is_singleton": false, "quantity": 1,
        "record_id": 7, "type_id": 626
    }))
    .unwrap();
    assert!(!wanted.is_included);
    assert_eq!(wanted.raw_quantity, None);
}

#[test]
fn parse_character_contract_bid_reads_the_amount_lexically() {
    let bid = parse_character_contract_bid(serde_json::json!({
        "amount": 41_200_000.1, "bid_id": 9, "bidder_id": 2_119_000_009_i64,
        "date_bid": "2026-12-16T13:57:00Z"
    }))
    .unwrap();
    assert_eq!(bid.amount.to_string(), "41200000.1");
    assert_eq!(bid.bidder_id, 2_119_000_009);
}

#[tokio::test]
async fn character_contracts_reads_one_page_and_reports_the_page_count() {
    let page = json_response(
        r#"[{"availability":"public","contract_id":1,"date_expired":"2026-12-25T18:00:00Z","date_issued":"2026-12-15T18:00:00Z","issuer_corporation_id":2,"issuer_id":3,"status":"outstanding","type":"item_exchange"}]"#,
        "x-pages: 3\r\n",
    );
    let (base_url, server) = spawn_scripted_esi(vec![page]).await;
    let transport = HttpEsiTransport::public(base_url);

    let response = transport
        .character_contracts("contracts-token", 2_119_000_001, 2)
        .await
        .unwrap();
    let seen = server.await.unwrap();

    assert_eq!(
        seen,
        vec!["GET /latest/characters/2119000001/contracts/?page=2 HTTP/1.1"]
    );
    assert_eq!(response.records.len(), 1);
    assert_eq!(response.metadata.pages, Some(3));
}

#[tokio::test]
async fn character_contract_items_and_bids_use_their_routes() {
    let items = json_response(
        r#"[{"is_included":true,"is_singleton":false,"quantity":20,"record_id":1,"type_id":21009}]"#,
        "",
    );
    let bids = json_response(
        r#"[{"amount":41200000.0,"bid_id":9,"bidder_id":4,"date_bid":"2026-12-16T13:57:00Z"}]"#,
        "",
    );
    let (base_url, server) = spawn_scripted_esi(vec![items, bids]).await;
    let transport = HttpEsiTransport::public(base_url);

    let items = transport
        .character_contract_items("token", 2_119_000_001, 803_071_005)
        .await
        .unwrap();
    let bids = transport
        .character_contract_bids("token", 2_119_000_001, 803_078_410)
        .await
        .unwrap();
    let seen = server.await.unwrap();

    assert_eq!(
        seen,
        vec![
            "GET /latest/characters/2119000001/contracts/803071005/items/ HTTP/1.1",
            "GET /latest/characters/2119000001/contracts/803078410/bids/ HTTP/1.1",
        ]
    );
    assert_eq!(items.records[0].quantity, 20);
    assert_eq!(bids.records[0].bid_id, 9);
}

/// Answers one request with `status` (e.g. `"204 No Content"`), `headers`
/// and `body`, and hands back the request line it received.
async fn serve_once(
    status: &'static str,
    headers: &'static str,
    body: String,
) -> (String, tokio::task::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = vec![0_u8; 4096];
        let read = socket.read(&mut request).await.unwrap();
        let request = String::from_utf8(request[..read].to_vec()).unwrap();
        let response = format!(
            "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\n{headers}connection: close\r\n\r\n{body}",
            body.len()
        );
        socket.write_all(response.as_bytes()).await.unwrap();
        request.lines().next().unwrap_or_default().to_string()
    });
    (format!("http://{address}"), server)
}

#[test]
fn public_contracts_parse_exchanges_auctions_and_couriers() {
    let exchange = parse_public_contract(serde_json::json!({
        "contract_id": 803_065_142_i64,
        "type": "item_exchange",
        "issuer_id": 2_119_000_001_i64,
        "issuer_corporation_id": 98_000_001,
        "for_corporation": false,
        "title": "  ",
        "date_issued": "2026-12-15T10:00:00Z",
        "date_expired": "2027-01-12T10:00:00Z",
        "start_location_id": 60_003_760,
        "end_location_id": 60_003_760,
        "price": 342000000.0,
        "buyout": 0.0,
        "reward": 0.0,
        "collateral": 0.0,
        "volume": 101000.0
    }))
    .unwrap();
    assert_eq!(exchange.contract_type, "item_exchange");
    assert_eq!(exchange.title, None);
    assert_eq!(exchange.price, Some(Decimal::from(342_000_000)));
    assert_eq!(exchange.days_to_complete, None);

    let auction = parse_public_contract(serde_json::json!({
        "contract_id": 1,
        "type": "auction",
        "issuer_id": 2,
        "issuer_corporation_id": 3,
        "for_corporation": true,
        "title": "Rare BPC",
        "date_issued": "2026-12-15T10:00:00Z",
        "date_expired": "2026-12-22T10:00:00Z",
        "price": 10000000.0,
        "buyout": 50000000.0
    }))
    .unwrap();
    assert!(auction.for_corporation);
    assert_eq!(auction.buyout, Some(Decimal::from(50_000_000)));

    let courier = parse_public_contract(serde_json::json!({
        "contract_id": 2,
        "type": "courier",
        "issuer_id": 2,
        "issuer_corporation_id": 3,
        "date_issued": "2026-12-15T10:00:00Z",
        "date_expired": "2026-12-22T10:00:00Z",
        "days_to_complete": 3,
        "start_location_id": 60_008_494,
        "end_location_id": 60_003_760,
        "reward": 6500000.0,
        "collateral": 450000000.0,
        "volume": 8900.0
    }))
    .unwrap();
    assert_eq!(courier.days_to_complete, Some(3));
    assert_eq!(courier.end_location_id, Some(60_003_760));
}

#[test]
fn public_contract_items_keep_blueprint_attributes_and_asked_for_lines() {
    let bpc = parse_public_contract_item(serde_json::json!({
        "record_id": 1, "type_id": 12006, "quantity": 1, "is_included": true,
        "item_id": 1_051_000_000_001_i64, "is_blueprint_copy": true,
        "material_efficiency": 10, "time_efficiency": 20, "runs": 5
    }))
    .unwrap();
    assert_eq!(bpc.is_blueprint_copy, Some(true));
    assert_eq!(
        (bpc.material_efficiency, bpc.time_efficiency, bpc.runs),
        (Some(10), Some(20), Some(5))
    );

    let bpo = parse_public_contract_item(serde_json::json!({
        "record_id": 2, "type_id": 12006, "quantity": 1, "is_included": true,
        "material_efficiency": 10, "time_efficiency": 20, "runs": -1
    }))
    .unwrap();
    assert_eq!(bpo.is_blueprint_copy, None);
    assert_eq!(bpo.runs, Some(-1));

    let wanted = parse_public_contract_item(serde_json::json!({
        "record_id": 3, "type_id": 626, "quantity": 2, "is_included": false
    }))
    .unwrap();
    assert!(!wanted.is_included);
    assert_eq!(wanted.material_efficiency, None);

    assert_eq!(
        parse_public_contract_item(
            serde_json::json!({ "record_id": 4, "type_id": 34, "quantity": 1 })
        ),
        Err(EsiError::InvalidResponse)
    );
}

#[tokio::test]
async fn public_contracts_read_a_page_and_its_page_count() {
    let body = serde_json::json!([{
        "contract_id": 7, "type": "item_exchange", "issuer_id": 1, "issuer_corporation_id": 2,
        "for_corporation": false, "date_issued": "2026-12-15T10:00:00Z",
        "date_expired": "2027-01-12T10:00:00Z", "start_location_id": 60_003_760,
        "end_location_id": 60_003_760, "price": 1.0, "volume": 1.0
    }])
    .to_string();
    let (base, server) = serve_once("200 OK", "x-pages: 33\r\n", body).await;

    let response = HttpEsiTransport::public(base)
        .public_contracts(10_000_002, 2)
        .await
        .unwrap();

    assert_eq!(
        server.await.unwrap(),
        "GET /latest/contracts/public/10000002/?page=2 HTTP/1.1"
    );
    assert_eq!(response.metadata.pages, Some(33));
    assert_eq!(response.records[0].contract_id, 7);
}

#[tokio::test]
async fn public_contract_items_read_items() {
    let body = serde_json::json!([{
        "record_id": 1, "type_id": 12005, "quantity": 1, "is_included": true
    }])
    .to_string();
    let (base, server) = serve_once("200 OK", "x-pages: 1\r\n", body).await;

    let items = HttpEsiTransport::public(base)
        .public_contract_items(803_065_142, 1)
        .await
        .unwrap();

    assert_eq!(
        server.await.unwrap(),
        "GET /latest/contracts/public/items/803065142/?page=1 HTTP/1.1"
    );
    let PublicContractItems::Items(response) = items else {
        panic!("expected items, got {items:?}");
    };
    assert_eq!(response.records[0].type_id, 12005);
}

#[tokio::test]
async fn a_gone_public_contract_answers_no_content() {
    let (base, server) = serve_once("204 No Content", "", String::new()).await;
    let items = HttpEsiTransport::public(base)
        .public_contract_items(1, 1)
        .await
        .unwrap();
    server.await.unwrap();
    assert_eq!(items, PublicContractItems::Gone);
}

#[tokio::test]
async fn a_courier_s_items_are_not_an_item_contract_rather_than_an_error() {
    let body =
        serde_json::json!({ "error": "Contract is not an item exchange or auction" }).to_string();
    let (base, server) =
        serve_once("400 Bad Request", "x-esi-error-limit-remain: 99\r\n", body).await;
    let items = HttpEsiTransport::public(base)
        .public_contract_items(2, 1)
        .await
        .unwrap();
    server.await.unwrap();
    assert_eq!(items, PublicContractItems::NotItemContract);
}

#[tokio::test]
async fn public_contract_items_server_errors_stay_temporary() {
    let (base, server) = serve_once("503 Service Unavailable", "", String::new()).await;
    let error = HttpEsiTransport::public(base)
        .public_contract_items(3, 1)
        .await
        .unwrap_err();
    server.await.unwrap();
    assert_eq!(error, EsiError::TemporaryFailure);
}

#[tokio::test]
async fn public_contract_bids_read_bids_and_an_empty_auction() {
    let body = serde_json::json!([{
        "bid_id": 9, "amount": 12500000.0, "date_bid": "2026-12-16T08:00:00Z"
    }])
    .to_string();
    let (base, server) = serve_once("200 OK", "", body).await;
    let bids = HttpEsiTransport::public(base)
        .public_contract_bids(5)
        .await
        .unwrap();
    assert_eq!(
        server.await.unwrap(),
        "GET /latest/contracts/public/bids/5/ HTTP/1.1"
    );
    assert_eq!(bids.records[0].amount, Decimal::from(12_500_000));

    let (base, server) = serve_once("204 No Content", "", String::new()).await;
    let none = HttpEsiTransport::public(base)
        .public_contract_bids(6)
        .await
        .unwrap();
    server.await.unwrap();
    assert!(none.records.is_empty());
}

#[tokio::test]
async fn a_contract_not_found_is_gone_rather_than_retried() {
    let body = serde_json::json!({ "error": "Contract not found" }).to_string();
    let (base, server) =
        serve_once("404 Not Found", "x-esi-error-limit-remain: 99\r\n", body).await;
    let items = HttpEsiTransport::public(base)
        .public_contract_items(239_185_769, 1)
        .await
        .unwrap();
    server.await.unwrap();
    assert_eq!(items, PublicContractItems::Gone);
}

#[tokio::test]
async fn an_empty_cached_200_is_gone() {
    let (base, server) = serve_once("200 OK", "x-esi-cache-status: HIT\r\n", String::new()).await;
    let items = HttpEsiTransport::public(base)
        .public_contract_items(239_261_439, 1)
        .await
        .unwrap();
    server.await.unwrap();
    assert_eq!(items, PublicContractItems::Gone);
}
