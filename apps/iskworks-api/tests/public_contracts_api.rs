//! Public contract search routes over in-memory fakes: query parsing,
//! paging, validation and demand registration.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use axum::body::{to_bytes, Body};
use axum::http::{Request, StatusCode};
use chrono::{DateTime, Duration, Utc};
use iskworks_api::{build_router, AppState};
use iskworks_app::{EntityNameSource, PublicContractsService, UniverseJumpGraph};
use iskworks_core::contracts::ContractType;
use iskworks_core::public_contract::{
    BlueprintFilter, BlueprintKind, ContractSearch, CoveredRegion, ListRunOutcome, PruneOutcome,
    PublicContract, PublicContractItem, PublicContractRepository, PublicContractSearchRepository,
    RegionClaim, SearchCursor, SearchHit, SearchSort, StoredPublicContract, TypeMatch,
};
use iskworks_core::{MarketError, MarketLocationClassification, StoreError, WorkspaceId};
use iskworks_sde::{SdeError, SdeReadRepository};
use rust_decimal::Decimal;
use tower::ServiceExt;

mod support;
use support::workspace::configured_workspace;

const FORGE: i64 = 10_000_002;
const DOMAIN: i64 = 10_000_043;
const ISHTAR: i64 = 12_005;
const JITA_4_4: i64 = 60_003_760;

fn d(value: &str) -> Decimal {
    value.parse().unwrap()
}

fn hit(contract_id: i64) -> SearchHit {
    SearchHit {
        contract: PublicContract {
            contract_id,
            region_id: FORGE,
            contract_type: ContractType::ItemExchange,
            issuer_id: 2_119_000_001,
            issuer_corporation_id: 98_000_001,
            for_corporation: false,
            title: None,
            date_issued: Utc::now() - Duration::hours(1),
            date_expired: Utc::now() + Duration::days(13),
            days_to_complete: None,
            start_location_id: Some(JITA_4_4),
            end_location_id: Some(JITA_4_4),
            price: Some(d("300000000")),
            buyout: None,
            reward: None,
            collateral: None,
            volume: Some(d("10000")),
        },
        start_system_id: Some(30_000_142),
        single_type_id: Some(ISHTAR),
        offered_quantity: Some(1),
        first_offered_type_id: Some(ISHTAR),
        first_offered_blueprint: None,
        offered_lines: 1,
        wanted_lines: 0,
        estimated_value: Some(d("250000000")),
        offers_blueprint_copy: false,
        unpriced_type_ids: vec![],
        sort_key: Some(Decimal::from(contract_id)),
    }
}

#[derive(Default)]
struct FakeContracts {
    hits: usize,
    demand: Mutex<Vec<i64>>,
    searches: Mutex<Vec<ContractSearch>>,
}

#[async_trait]
impl PublicContractRepository for FakeContracts {
    async fn register_region_demand(
        &self,
        region_id: i64,
        _: DateTime<Utc>,
    ) -> Result<(), StoreError> {
        self.demand.lock().unwrap().push(region_id);
        Ok(())
    }
    async fn claim_due_regions(
        &self,
        _: DateTime<Utc>,
        _: DateTime<Utc>,
        _: i64,
    ) -> Result<Vec<RegionClaim>, StoreError> {
        unimplemented!()
    }
    async fn store_list_page(
        &self,
        _: &[PublicContract],
        _: DateTime<Utc>,
    ) -> Result<(), StoreError> {
        unimplemented!()
    }
    async fn complete_list_run(
        &self,
        _: RegionClaim,
        _: &[i64],
        _: i32,
        _: DateTime<Utc>,
        _: DateTime<Utc>,
    ) -> Result<Option<ListRunOutcome>, StoreError> {
        unimplemented!()
    }
    async fn fail_list_run(
        &self,
        _: RegionClaim,
        _: &str,
        _: DateTime<Utc>,
        _: DateTime<Utc>,
    ) -> Result<bool, StoreError> {
        unimplemented!()
    }
    async fn covered_regions(&self, _: DateTime<Utc>) -> Result<Vec<CoveredRegion>, StoreError> {
        Ok(self
            .demand
            .lock()
            .unwrap()
            .iter()
            .map(|region_id| CoveredRegion {
                region_id: *region_id,
                listed_at: None,
                contracts: 0,
                items_pending: 0,
            })
            .collect())
    }
    async fn due_items(&self, _: i64, _: DateTime<Utc>, _: i64) -> Result<Vec<i64>, StoreError> {
        unimplemented!()
    }
    async fn store_items(
        &self,
        _: i64,
        _: &[PublicContractItem],
        _: DateTime<Utc>,
    ) -> Result<(), StoreError> {
        unimplemented!()
    }
    async fn mark_items_gone(&self, _: i64, _: DateTime<Utc>) -> Result<(), StoreError> {
        unimplemented!()
    }
    async fn mark_items_not_applicable(&self, _: i64, _: DateTime<Utc>) -> Result<(), StoreError> {
        unimplemented!()
    }
    async fn record_items_failure(&self, _: i64, _: DateTime<Utc>) -> Result<(), StoreError> {
        unimplemented!()
    }
    async fn prune(&self, _: DateTime<Utc>) -> Result<PruneOutcome, StoreError> {
        unimplemented!()
    }
}

#[async_trait]
impl PublicContractSearchRepository for FakeContracts {
    async fn search(
        &self,
        search: &ContractSearch,
        _: DateTime<Utc>,
    ) -> Result<Vec<SearchHit>, StoreError> {
        self.searches.lock().unwrap().push(search.clone());
        Ok((1..=self.hits as i64).map(hit).collect())
    }
    async fn contract(&self, _: i64) -> Result<Option<StoredPublicContract>, StoreError> {
        Ok(None)
    }
    async fn contract_items(&self, _: i64) -> Result<Vec<PublicContractItem>, StoreError> {
        Ok(vec![])
    }
    async fn average_prices(&self, _: &[i64]) -> Result<HashMap<i64, Decimal>, StoreError> {
        Ok(HashMap::new())
    }
}

struct FakeMarket;

#[async_trait]
impl iskworks_core::FakeMarketRepository for FakeMarket {
    async fn classify_location(
        &self,
        _: WorkspaceId,
        _: i64,
    ) -> Result<MarketLocationClassification, MarketError> {
        Ok(MarketLocationClassification::Unknown)
    }
    async fn resolve_order_location_names(
        &self,
        _: WorkspaceId,
        _: &[i64],
    ) -> Result<BTreeMap<i64, String>, MarketError> {
        Ok(BTreeMap::new())
    }
}

struct FakeSde;

#[async_trait]
impl iskworks_sde::FakeSdeRead for FakeSde {
    async fn type_names(&self, type_ids: &[i64]) -> Result<BTreeMap<i64, String>, SdeError> {
        Ok(type_ids
            .iter()
            .map(|id| (*id, "Ishtar".to_string()))
            .collect())
    }
    async fn resolve_npc_stations(
        &self,
        _: &[i64],
    ) -> Result<Vec<iskworks_sde::NpcStationSearchResult>, SdeError> {
        Ok(vec![])
    }
    async fn active_sde(&self) -> Result<Option<iskworks_sde::ActiveSde>, SdeError> {
        Ok(None)
    }
}

struct FakeNames;

#[async_trait]
impl EntityNameSource for FakeNames {
    async fn entity_names(&self, ids: &[i64]) -> HashMap<i64, String> {
        ids.iter().map(|id| (*id, format!("Entity {id}"))).collect()
    }
}

fn app(contracts: Arc<FakeContracts>) -> axum::Router {
    let sde: Arc<dyn SdeReadRepository> = Arc::new(FakeSde);
    let service = PublicContractsService::new(
        contracts.clone(),
        contracts,
        Arc::new(FakeMarket),
        sde.clone(),
        Arc::new(FakeNames),
        Arc::new(UniverseJumpGraph::new(sde)),
        Arc::new(iskworks_esi::UnusedEsiTransport),
    );
    build_router(
        AppState::new(Arc::new(configured_workspace("Contract Search Test")))
            .with_public_contracts_service(Arc::new(service)),
    )
}

async fn get(app: axum::Router, uri: &str) -> (StatusCode, serde_json::Value) {
    let response = app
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
async fn query_parameters_become_the_search() {
    let contracts = Arc::new(FakeContracts {
        hits: 1,
        ..FakeContracts::default()
    });

    let (status, body) = get(
        app(contracts.clone()),
        "/api/contracts/search?region=10000002,10000043&type=12005&match=contains\
         &blueprint=bpc&minMe=10&minRuns=5&minPrice=1000000&maxPrice=2.5e9\
         &excludeWanted=false&location=60003760&sort=price",
    )
    .await;

    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(*contracts.demand.lock().unwrap(), [FORGE, DOMAIN]);
    let search = contracts.searches.lock().unwrap()[0].clone();
    assert_eq!(search.region_ids, [FORGE, DOMAIN]);
    assert_eq!(search.type_ids, Some(vec![ISHTAR]));
    assert_eq!(search.type_match, TypeMatch::Contains);
    assert_eq!(
        search.blueprint,
        Some(BlueprintFilter {
            kind: BlueprintKind::Copy,
            min_material_efficiency: Some(10),
            min_time_efficiency: None,
            min_runs: Some(5),
        })
    );
    assert_eq!(search.min_price, Some(d("1000000")));
    assert_eq!(search.max_price, Some(d("2500000000")));
    assert!(!search.exclude_wanted);
    assert_eq!(search.location_id, Some(JITA_4_4));
    assert_eq!(search.sort, SearchSort::Price);
    let row = &body["rows"][0];
    assert_eq!(row["contractId"], 1);
    assert_eq!(row["offered"]["typeName"], "Ishtar");
    assert_eq!(row["vsMarket"], "0.2");
    assert_eq!(body["regions"][1]["regionName"], format!("Entity {DOMAIN}"));
    assert_eq!(body["regions"][1]["listedAt"], serde_json::Value::Null);
}

#[tokio::test]
async fn the_next_cursor_pages_on() {
    let contracts = Arc::new(FakeContracts {
        hits: 50,
        ..FakeContracts::default()
    });

    let (_, body) = get(
        app(contracts.clone()),
        "/api/contracts/search?region=10000002&sort=issued",
    )
    .await;
    let cursor = body["nextCursor"].as_str().unwrap().to_string();
    let (status, _) = get(
        app(contracts.clone()),
        &format!("/api/contracts/search?region=10000002&sort=issued&cursor={cursor}"),
    )
    .await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        contracts.searches.lock().unwrap()[1].after,
        Some(SearchCursor {
            sort: SearchSort::Issued,
            key: Some(Decimal::from(50)),
            contract_id: 50
        })
    );
}

#[tokio::test]
async fn bad_queries_are_400s() {
    for query in [
        "",
        "region=forge",
        "region=10000002&maxJumps=21",
        "region=10000002&nearSystem=30000142&maxJumps=300",
        "region=10000002&cursor=nope",
        "region=10000002&match=fuzzy",
        "region=10000002&contractType=loan",
        "region=10000002&minPrice=-5",
        "region=10000002&sort=cheapest",
        "region=10000002&colour=red",
    ] {
        let contracts = Arc::new(FakeContracts::default());
        let (status, body) = get(app(contracts), &format!("/api/contracts/search?{query}")).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{query}: {body}");
    }
}

#[tokio::test]
async fn an_unknown_contract_is_404_and_regions_list_the_searched_ones() {
    let contracts = Arc::new(FakeContracts::default());

    let (status, _) = get(app(contracts.clone()), "/api/contracts/public/239185769").await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    get(
        app(contracts.clone()),
        "/api/contracts/search?region=10000002",
    )
    .await;
    let (status, body) = get(app(contracts), "/api/contracts/public/regions").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body[0]["regionId"], FORGE);
    assert_eq!(body[0]["regionName"], format!("Entity {FORGE}"));
}

#[tokio::test]
async fn own_contract_routes_still_resolve_beside_search() {
    // `/api/contracts/search` must not be read as contract ID "search".
    let contracts = Arc::new(FakeContracts::default());
    let (status, _) = get(app(contracts), "/api/contracts/search?region=10000002").await;
    assert_eq!(status, StatusCode::OK);
}
