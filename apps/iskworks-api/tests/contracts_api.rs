use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use async_trait::async_trait;
use axum::body::{to_bytes, Body};
use axum::http::{Request, StatusCode};
use chrono::{DateTime, Duration, Utc};
use iskworks_api::{build_router, AppState};
use iskworks_app::{ContractsService, EntityNameSource, UniverseJumpGraph};
use iskworks_core::contracts::{
    CharacterContract, CharacterContractRepository, ContractAvailability, ContractBid,
    ContractCharacter, ContractItem, ContractStatus, ContractType, StoredContract,
};
use iskworks_core::{
    ConnectedCharacterId, MarketCoverageRegistration, MarketError, MarketLocationClassification,
    MarketOrderSide, MarketOrderView, MarketScope, Money, StoreError, WorkspaceId,
};
use iskworks_sde::{
    ActiveSde, ImportCounts, NpcStationSearchResult, SdeError, SdeReadRepository,
    SdeTypeClassification,
};
use rust_decimal::Decimal;
use tower::ServiceExt;
use uuid::Uuid;

mod support;
use support::inventory::SeededInventoryRepository;
use support::workspace::configured_workspace;

const FORGE: i64 = 10_000_002;
const JITA: i64 = 30_000_142;
const JITA_4_4: i64 = 60_003_760;
const ISHTAR: i64 = 12_005;
const KAEL: i64 = 90_000_001;
const OUTSIDER: i64 = 90_000_777;
/// Seen only by another workspace's character.
const FOREIGN_CONTRACT: i64 = 222;

fn d(value: &str) -> Decimal {
    value.parse().unwrap()
}

fn dec(value: &serde_json::Value) -> Decimal {
    value
        .as_str()
        .unwrap_or_else(|| panic!("{value}"))
        .parse()
        .unwrap()
}

fn connection() -> ConnectedCharacterId {
    ConnectedCharacterId(Uuid::from_u128(1))
}

fn contract(contract_id: i64) -> CharacterContract {
    CharacterContract {
        contract_id,
        contract_type: ContractType::ItemExchange,
        status: ContractStatus::Outstanding,
        availability: ContractAvailability::Public,
        for_corporation: false,
        title: Some("Ishtar".into()),
        issuer_id: KAEL,
        issuer_corporation_id: 98_000_001,
        assignee_id: None,
        acceptor_id: None,
        date_issued: Utc::now() - Duration::days(3),
        // Already past: the row is derived Expired.
        date_expired: Utc::now() - Duration::hours(1),
        date_accepted: None,
        date_completed: None,
        days_to_complete: None,
        start_location_id: Some(JITA_4_4),
        end_location_id: Some(JITA_4_4),
        price: Some(d("342000000")),
        buyout: None,
        reward: None,
        collateral: None,
        volume: Some(d("20000")),
    }
}

/// Contracts by workspace, as the Postgres repository scopes them.
struct FakeContracts(HashMap<WorkspaceId, Vec<StoredContract>>);

#[async_trait]
impl CharacterContractRepository for FakeContracts {
    async fn workspace_contracts(
        &self,
        workspace_id: WorkspaceId,
    ) -> Result<Vec<StoredContract>, StoreError> {
        Ok(self.0.get(&workspace_id).cloned().unwrap_or_default())
    }
    async fn contract_items(
        &self,
        _: WorkspaceId,
        contract_ids: &[i64],
    ) -> Result<HashMap<i64, Vec<ContractItem>>, StoreError> {
        Ok(contract_ids
            .iter()
            .map(|id| {
                (
                    *id,
                    vec![ContractItem {
                        record_id: 1,
                        type_id: ISHTAR,
                        quantity: 1,
                        raw_quantity: None,
                        is_singleton: true,
                        is_included: true,
                    }],
                )
            })
            .collect())
    }
    async fn contract_bids(
        &self,
        _: WorkspaceId,
        _: &[i64],
    ) -> Result<HashMap<i64, Vec<ContractBid>>, StoreError> {
        Ok(HashMap::new())
    }
    async fn contract_characters(
        &self,
        _: WorkspaceId,
    ) -> Result<Vec<ContractCharacter>, StoreError> {
        Ok(vec![ContractCharacter {
            connection_id: connection(),
            eve_character_id: KAEL,
            character_name: "Kael Varon".into(),
            corporation_id: Some(98_000_001),
            alliance_id: None,
            contracts_scope_missing: false,
            contracts_synced_at: Some(Utc::now()),
            contracts_sync_error: None,
        }])
    }
}

struct FakeMarket;

#[async_trait]
impl iskworks_core::FakeMarketRepository for FakeMarket {
    async fn scoped_order_books(
        &self,
        _: WorkspaceId,
        _: MarketScope,
        type_ids: &[i64],
    ) -> Result<BTreeMap<i64, Vec<MarketOrderView>>, MarketError> {
        Ok(type_ids
            .iter()
            .filter(|id| **id == ISHTAR)
            .map(|type_id| {
                (
                    *type_id,
                    vec![MarketOrderView {
                        observation_id: None,
                        import_batch_id: None,
                        imported_file_id: None,
                        order_id: 1,
                        type_id: *type_id,
                        type_name: String::new(),
                        side: MarketOrderSide::Sell,
                        price: Money(d("361000000")),
                        remaining_volume: 1,
                        entered_volume: 1,
                        minimum_volume: 1,
                        order_range: -1,
                        issued_at: Utc::now(),
                        duration_days: 90,
                        observed_at: Utc::now(),
                        revalidated_at: None,
                        location_id: JITA_4_4,
                        solar_system_id: JITA,
                        region_id: FORGE,
                        jumps: 0,
                    }],
                )
            })
            .collect())
    }
    async fn register_public_market_demand(
        &self,
        _: i64,
        _: Vec<MarketCoverageRegistration>,
        _: bool,
        _: DateTime<Utc>,
    ) -> Result<(), MarketError> {
        Ok(())
    }
    async fn classify_location(
        &self,
        _: WorkspaceId,
        _: i64,
    ) -> Result<MarketLocationClassification, MarketError> {
        Ok(MarketLocationClassification::Unknown)
    }
}

struct FakeSde;

#[async_trait]
impl iskworks_sde::FakeSdeRead for FakeSde {
    async fn active_sde(&self) -> Result<Option<ActiveSde>, SdeError> {
        Ok(Some(ActiveSde {
            import_id: Uuid::from_u128(5),
            source_version: "test".into(),
            source_label: "test".into(),
            source_checksum: "test".into(),
            completed_at: Utc::now(),
            counts: ImportCounts::default(),
        }))
    }
    async fn type_names(&self, type_ids: &[i64]) -> Result<BTreeMap<i64, String>, SdeError> {
        Ok(type_ids
            .iter()
            .map(|id| (*id, "Ishtar".to_string()))
            .collect())
    }
    async fn type_classifications(
        &self,
        _: &[i64],
    ) -> Result<BTreeMap<i64, SdeTypeClassification>, SdeError> {
        Ok(BTreeMap::new())
    }
    async fn system_security(&self, systems: &[i64]) -> Result<HashMap<i64, Decimal>, SdeError> {
        Ok(systems.iter().map(|id| (*id, d("0.9459"))).collect())
    }
    async fn resolve_npc_stations(
        &self,
        station_ids: &[i64],
    ) -> Result<Vec<NpcStationSearchResult>, SdeError> {
        Ok(station_ids
            .iter()
            .map(|id| NpcStationSearchResult {
                station_id: *id,
                station_name: "Jita IV - Moon 4 - Caldari Navy Assembly Plant".into(),
                station_type_id: 1,
                station_type_name: None,
                solar_system_id: JITA,
                solar_system_name: "Jita".into(),
                region_id: FORGE,
                region_name: "The Forge".into(),
                security_class: "high".into(),
            })
            .collect())
    }
}

struct FakeNames;

#[async_trait]
impl EntityNameSource for FakeNames {
    async fn entity_names(&self, ids: &[i64]) -> HashMap<i64, String> {
        ids.iter().map(|id| (*id, format!("Entity {id}"))).collect()
    }
}

fn app() -> axum::Router {
    let workspace = configured_workspace("Contracts Test");
    let workspace_id = workspace.state.workspace.as_ref().unwrap().id;
    let stored = |contract| StoredContract {
        connection_id: connection(),
        contract,
        status_changed_at: None,
        items_fetched: true,
    };
    let contracts = FakeContracts(HashMap::from([
        (workspace_id, vec![stored(contract(111))]),
        (
            WorkspaceId(Uuid::from_u128(999)),
            vec![stored(CharacterContract {
                issuer_id: OUTSIDER,
                ..contract(FOREIGN_CONTRACT)
            })],
        ),
    ]));
    let sde: Arc<dyn SdeReadRepository> = Arc::new(FakeSde);
    let service = ContractsService::new(
        Arc::new(contracts),
        Arc::new(FakeMarket),
        sde.clone(),
        Arc::new(
            SeededInventoryRepository::new([(ISHTAR, 1)]).with_unit_basis(ISHTAR, "300000000"),
        ),
        Arc::new(FakeNames),
        Arc::new(UniverseJumpGraph::new(sde)),
    );
    build_router(AppState::new(Arc::new(workspace)).with_contracts_service(Arc::new(service)))
}

async fn get(uri: &str) -> (StatusCode, serde_json::Value) {
    let response = app()
        .oneshot(Request::get(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
    )
}

#[tokio::test]
async fn contracts_are_listed_in_camel_case_with_section_state_and_figures() {
    let (status, body) = get("/api/contracts").await;

    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["rows"].as_array().unwrap().len(), 1);
    let row = &body["rows"][0];
    assert_eq!(row["contractId"], 111);
    assert_eq!(row["contractType"], "item_exchange");
    assert_eq!(row["section"], "issued");
    assert_eq!(row["derived"], "expired");
    assert_eq!(row["issuer"]["name"], "Kael Varon");
    assert_eq!(row["issuer"]["mine"], true);
    assert_eq!(row["itemsSummary"]["typeName"], "Ishtar");
    assert_eq!(dec(&row["value"]["value"]), d("361000000"));
    assert_eq!(dec(&row["sale"]["margin"]), d("42000000"));
    assert_eq!(
        row["startLocation"]["solarSystemName"], "Jita",
        "{}",
        row["startLocation"]
    );
    assert_eq!(body["priceScope"]["locationId"], JITA_4_4);
    assert_eq!(body["summary"]["expiredCount"], 1);
    assert_eq!(body["sections"][0]["section"], "issued");
    assert_eq!(body["characters"][0]["characterName"], "Kael Varon");
}

#[tokio::test]
async fn a_contract_shows_its_item_lines() {
    let (status, body) = get("/api/contracts/111").await;

    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["contractId"], 111);
    assert_eq!(dec(&body["items"][0]["lineValue"]), d("361000000"));
    assert_eq!(dec(&body["items"][0]["lineCost"]), d("300000000"));
}

#[tokio::test]
async fn another_workspaces_contract_is_not_found() {
    let (status, body) = get(&format!("/api/contracts/{FOREIGN_CONTRACT}")).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");

    let (status, _) = get("/api/contracts/4040").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn contracts_without_esi_are_unavailable() {
    let app = build_router(AppState::new(Arc::new(configured_workspace(
        "Contracts Test",
    ))));
    let response = app
        .oneshot(Request::get("/api/contracts").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
}
