//! Two users, two tokens, one database: each tool answers only from its
//! own user's workspace, and changes nothing.

use std::collections::BTreeMap;

use chrono::Duration;
use iskworks_core::AccessTokenService;
use iskworks_storage::{
    PgAccessTokenRepository, PgEsiRepository, PgInventoryRepository, PgMarketRepository,
    PgOrderRepository, PgSdeRepository, PgWorkspaceRepository,
};
use sqlx::{PgPool, Row};
use uuid::Uuid;

use super::*;
use crate::auth::tests::{login_and_extract_cookie, service_with_identity};

/// What to call each tool with. A tool without an entry fails the test.
fn calls(tool: &str) -> Vec<Value> {
    match tool {
        "get_overview" => vec![json!({})],
        "list_jobs" => vec![json!({"state": "active"}), json!({"state": "finished"})],
        "list_market_orders" => vec![json!({})],
        other => panic!("add a case for {other}, and data for it in `seed`"),
    }
}

/// Tables a call may change: the token's last use, and the market demand
/// that opening the matching page registers as well.
const MAY_CHANGE: &[&str] = &[
    "access_tokens",
    "market_price_source_configs",
    "market_source_coverage",
    "price_sources",
    "public_market_coverage",
];

fn app(pool: &PgPool, character_id: i64, name: &str) -> Router {
    let esi = Arc::new(PgEsiRepository::new(pool.clone()));
    let orders = Arc::new(PgOrderRepository::new(pool.clone()));
    build_router(
        AppState::new(Arc::new(PgWorkspaceRepository::new(pool.clone())))
            .with_sde_repository(Arc::new(PgSdeRepository::new(pool.clone())))
            .with_inventory_repository(Arc::new(PgInventoryRepository::new(pool.clone())))
            .with_order_repository(orders.clone())
            .with_inventory_runway_repository(orders)
            .with_market_repository(Arc::new(PgMarketRepository::new(pool.clone())))
            .with_esi(esi, None)
            .with_auth(Some(service_with_identity(
                pool.clone(),
                character_id,
                name,
            )))
            .with_access_token_repository(Arc::new(PgAccessTokenRepository::new(pool.clone())))
            .with_mcp_enabled(true),
    )
}

async fn exec(pool: &PgPool, sql: String) {
    if let Err(error) = sqlx::raw_sql(&sql).execute(pool).await {
        panic!("{error}\n{sql}");
    }
}

/// Signs a user in and gives them a character, jobs, an order and an Epic,
/// all named after them. Returns their user id and token.
async fn seed(pool: &PgPool, character_id: i64, name: &str) -> (UserId, String) {
    login_and_extract_cookie(&app(pool, character_id, name), "any-code").await;
    let row = sqlx::query(
        "SELECT u.id AS user_id, w.id AS workspace_id, w.owner_id
         FROM users u JOIN workspaces w ON w.id = u.workspace_id
         WHERE u.eve_character_id = $1",
    )
    .bind(character_id)
    .fetch_one(pool)
    .await
    .unwrap();
    let user = UserId(row.get("user_id"));
    let (w, o): (Uuid, Uuid) = (row.get("workspace_id"), row.get("owner_id"));

    let connection = match sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM eve_connections WHERE workspace_id = $1",
    )
    .bind(w)
    .fetch_optional(pool)
    .await
    .unwrap()
    {
        Some(existing) => existing,
        None => {
            let id = Uuid::new_v4();
            exec(pool, format!("INSERT INTO eve_connections (id, workspace_id, owner_id, eve_character_id, character_name, status, granted_scopes, connected_at, updated_at, revision) VALUES ('{id}','{w}','{o}',{character_id},'{name}','connected',ARRAY[]::text[],now(),now(),1)")).await;
            id
        }
    };
    let facility = 1_050_000_000_000 + character_id;
    let running = json!({"activeCount": 1, "jobs": [{
        "job_id": character_id, "activity_id": 1, "status": "active", "blueprint_type_id": 691,
        "product_type_id": 587, "facility_id": facility, "runs": 1,
        "start_date": Utc::now().to_rfc3339(),
        "end_date": (Utc::now() + Duration::hours(2)).to_rfc3339(),
    }]});
    exec(pool, format!("INSERT INTO character_source_sync_state (connection_id, source_kind, refresh_state, summary, observed_at) VALUES ('{connection}','industry_jobs','current','{running}',now()) ON CONFLICT (connection_id, source_kind) DO UPDATE SET refresh_state = excluded.refresh_state, summary = excluded.summary, observed_at = excluded.observed_at")).await;
    exec(pool, format!("INSERT INTO market_location_names (workspace_id, location_id, location_name, owner_id, solar_system_id, resolved_at, updated_at) VALUES ('{w}',{facility},'{name} Factory',98000001,30000142,now(),now())")).await;
    exec(pool, format!("INSERT INTO character_industry_jobs (workspace_id, connection_id, job_id, activity_id, blueprint_type_id, product_type_id, facility_id, runs, status, start_date, end_date, completed_date, first_seen_at, last_seen_at) VALUES ('{w}','{connection}',{},1,691,587,{facility},1,'delivered',now() - interval '3 days',now() - interval '2 days',now() - interval '1 day',now(),now())", character_id + 1000)).await;
    exec(pool, format!("INSERT INTO character_market_orders (connection_id, order_id, type_id, region_id, location_id, order_side, is_corporation, price, volume_total, volume_remain, min_volume, order_range, issued_at, duration_days, first_seen_at, last_seen_at) VALUES ('{connection}',{character_id},587,10000002,{facility},'sell',false,1000000,5,5,1,32767,now(),90,now(),now())")).await;
    let (snapshot, order) = (Uuid::new_v4(), Uuid::new_v4());
    exec(pool, format!("INSERT INTO price_snapshots (id, workspace_id, captured_source_name, captured_source_revision, purpose, created_at) VALUES ('{snapshot}','{w}','Prices',1,'build_planning',now())")).await;
    exec(pool, format!("INSERT INTO orders (id, workspace_id, owner_id, source_build_revision, display_name, runs, recipe_fingerprint, price_snapshot_id, estimated_material_cost, missing_price_count, created_at, updated_at) VALUES ('{order}','{w}','{o}',1,'{name} Epic',1,'fp','{snapshot}',0,0,now(),now())")).await;
    exec(pool, format!("INSERT INTO order_requirements (id, order_id, type_id, captured_name, kind, required_quantity, fresh_quantity) VALUES ('{}','{order}',34,'Tritanium','buy',5,5)", Uuid::new_v4())).await;

    let created = AccessTokenService::new(PgAccessTokenRepository::new(pool.clone()))
        .create(user, "Agent", 30, Utc::now())
        .await
        .unwrap();
    (user, created.token.expose().to_string())
}

/// A hash of every table's rows.
async fn contents(pool: &PgPool) -> BTreeMap<String, Option<String>> {
    let tables: Vec<String> =
        sqlx::query_scalar("SELECT tablename::text FROM pg_tables WHERE schemaname = 'public'")
            .fetch_all(pool)
            .await
            .unwrap();
    let mut contents = BTreeMap::new();
    for table in tables {
        let hash = sqlx::query_scalar(&format!(
            "SELECT md5(string_agg(t::text, '|' ORDER BY t::text)) FROM \"{table}\" t"
        ))
        .fetch_one(pool)
        .await
        .unwrap();
        contents.insert(table, hash);
    }
    contents
}

#[ignore = "requires DATABASE_URL and a PostgreSQL test database"]
#[sqlx::test(migrations = "../../migrations")]
async fn each_token_sees_only_its_own_workspace_and_changes_nothing(pool: PgPool) {
    let (_, kira) = seed(&pool, 1001, "Kira").await;
    let (_, mox) = seed(&pool, 2002, "Mox").await;
    let app = app(&pool, 1001, "Kira");
    let before = contents(&pool).await;

    let list = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"});
    let (_, _, listed) = send(&app, request(Some(&kira), &list)).await;
    let listed = listed["result"]["tools"].as_array().unwrap().clone();
    assert!(!listed.is_empty());
    for tool in listed {
        let tool = tool["name"].as_str().unwrap();
        for arguments in calls(tool) {
            for (token, own, other) in [(&kira, "Kira", "Mox"), (&mox, "Mox", "Kira")] {
                let ask = request(Some(token), &call(tool, arguments.clone()));
                let (status, _, body) = send(&app, ask).await;
                assert_eq!(status, StatusCode::OK);
                assert_eq!(body["result"]["isError"], false, "{tool}: {body}");
                let data = body["result"]["structuredContent"]["data"].to_string();
                assert!(data.contains(own), "{tool} {arguments}: {body}");
                assert!(!body.to_string().contains(other), "{tool}: {body}");
                if tool == "get_overview" {
                    assert!(data.contains(&format!("{own} Epic")), "{body}");
                    assert!(!body.to_string().contains("could not be loaded"), "{body}");
                }
            }
        }
    }

    let after = contents(&pool).await;
    let changed: Vec<&String> = after
        .iter()
        .filter(|(table, hash)| before[*table] != **hash)
        .map(|(table, _)| table)
        .filter(|table| !MAY_CHANGE.contains(&table.as_str()))
        .collect();
    assert!(changed.is_empty(), "read-only tools changed {changed:?}");
    let used: i64 =
        sqlx::query_scalar("SELECT count(*) FROM access_tokens WHERE last_used_at IS NOT NULL")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(used, 2);
}

#[ignore = "requires DATABASE_URL and a PostgreSQL test database"]
#[sqlx::test(migrations = "../../migrations")]
async fn a_cookie_opens_nothing_and_a_disabled_user_is_locked_out(pool: PgPool) {
    let (user, token) = seed(&pool, 1001, "Kira").await;
    let app = app(&pool, 1001, "Kira");
    let list = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"});

    let cookie = login_and_extract_cookie(&app, "any-code").await;
    let mut with_cookie = request(None, &list);
    let headers = with_cookie.headers_mut();
    headers.insert(header::COOKIE, cookie.parse().unwrap());
    let (status, _, no_token) = send(&app, with_cookie).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let (status, _, _) = send(&app, request(Some(&token), &list)).await;
    assert_eq!(status, StatusCode::OK);
    // Only the flag, so the token row is still there to be refused.
    sqlx::query("UPDATE users SET disabled_at = now() WHERE id = $1")
        .bind(user.0)
        .execute(&pool)
        .await
        .unwrap();
    let (status, _, disabled) = send(&app, request(Some(&token), &list)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(disabled, no_token);
}
