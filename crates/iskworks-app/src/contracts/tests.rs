use std::collections::BTreeMap;
use std::sync::Mutex;

use iskworks_core::contracts::{ContractAvailability, StoredContract};
use iskworks_core::{
    ConnectedCharacterId, InventoryBalance, InventoryEventId, InventoryHistory, InventoryItemKey,
    InventoryPosting, MarketOrderView, Money, PriceSourceId,
};
use iskworks_core::{MarketCoverageRegistration, MarketLocationClassification, MarketOrderSide};
use iskworks_sde::{ActiveSde, ImportCounts, NpcStationSearchResult, SdeTypeClassification};
use uuid::Uuid;

use super::*;

const FORGE: i64 = 10_000_002;
const JITA: i64 = 30_000_142;
const PERIMETER: i64 = 30_000_144;
const JITA_4_4: i64 = 60_003_760;
const PERIMETER_STATION: i64 = 60_000_001;
const UNKNOWN_CITADEL: i64 = 1_040_000_000_001;
const ISHTAR: i64 = 12_005;
const ISHTAR_BLUEPRINT: i64 = 12_006;
const ANA: i64 = 2_119_000_001;
const RHO: i64 = 2_119_000_002;
const OUTSIDER: i64 = 2_119_999_999;
const OUTSIDER_CORP: i64 = 98_999_999;
const SCOPE: MarketScope = MarketScope {
    region_id: FORGE,
    location_id: Some(JITA_4_4),
};

fn workspace() -> WorkspaceId {
    WorkspaceId(Uuid::from_u128(1))
}

fn owner() -> OwnerId {
    OwnerId(Uuid::from_u128(2))
}

fn connection(character: i64) -> ConnectedCharacterId {
    ConnectedCharacterId(Uuid::from_u128(u128::try_from(character).unwrap()))
}

fn now() -> DateTime<Utc> {
    "2026-12-16T12:00:00Z".parse().unwrap()
}

fn d(value: &str) -> Decimal {
    value.parse().unwrap()
}

fn character(id: i64, name: &str) -> ContractCharacter {
    ContractCharacter {
        connection_id: connection(id),
        eve_character_id: id,
        character_name: name.to_string(),
        corporation_id: Some(98_000_001),
        alliance_id: None,
        contracts_scope_missing: false,
        contracts_synced_at: Some(now()),
        contracts_sync_error: None,
    }
}

fn contract(
    contract_id: i64,
    contract_type: ContractType,
    status: ContractStatus,
) -> CharacterContract {
    CharacterContract {
        contract_id,
        contract_type,
        status,
        availability: ContractAvailability::Public,
        for_corporation: false,
        title: None,
        issuer_id: ANA,
        issuer_corporation_id: 98_000_001,
        assignee_id: None,
        acceptor_id: None,
        date_issued: "2026-12-14T00:00:00Z".parse().unwrap(),
        date_expired: "2026-12-28T00:00:00Z".parse().unwrap(),
        date_accepted: None,
        date_completed: None,
        days_to_complete: None,
        start_location_id: Some(JITA_4_4),
        end_location_id: Some(JITA_4_4),
        price: Some(d("300000000")),
        buyout: None,
        reward: None,
        collateral: None,
        volume: Some(d("10")),
    }
}

use iskworks_core::contracts::CharacterContract;

fn copy(seen_by: i64, contract: CharacterContract) -> StoredContract {
    StoredContract {
        connection_id: connection(seen_by),
        contract,
        status_changed_at: None,
        items_fetched: true,
    }
}

fn item(record_id: i64, type_id: i64) -> ContractItem {
    ContractItem {
        record_id,
        type_id,
        quantity: 1,
        raw_quantity: None,
        is_singleton: true,
        is_included: true,
    }
}

#[derive(Default)]
struct FakeContracts {
    stored: Vec<StoredContract>,
    items: HashMap<i64, Vec<ContractItem>>,
    bids: HashMap<i64, Vec<ContractBid>>,
}

#[async_trait]
impl CharacterContractRepository for FakeContracts {
    async fn workspace_contracts(&self, _: WorkspaceId) -> Result<Vec<StoredContract>, StoreError> {
        Ok(self.stored.clone())
    }
    async fn contract_items(
        &self,
        _: WorkspaceId,
        contract_ids: &[i64],
    ) -> Result<HashMap<i64, Vec<ContractItem>>, StoreError> {
        Ok(self
            .items
            .iter()
            .filter(|(id, _)| contract_ids.contains(id))
            .map(|(id, items)| (*id, items.clone()))
            .collect())
    }
    async fn contract_bids(
        &self,
        _: WorkspaceId,
        contract_ids: &[i64],
    ) -> Result<HashMap<i64, Vec<ContractBid>>, StoreError> {
        Ok(self
            .bids
            .iter()
            .filter(|(id, _)| contract_ids.contains(id))
            .map(|(id, bids)| (*id, bids.clone()))
            .collect())
    }
    async fn contract_characters(
        &self,
        _: WorkspaceId,
    ) -> Result<Vec<ContractCharacter>, StoreError> {
        Ok(vec![character(ANA, "Ana"), character(RHO, "Rho")])
    }
}

#[derive(Default)]
struct FakeMarket {
    /// Lowest-sell prices by type; empty means no books at all.
    sells: HashMap<i64, Decimal>,
    public_demand: Mutex<Vec<Vec<i64>>>,
    coverage: Mutex<Vec<Vec<i64>>>,
}

fn sell(type_id: i64, price: Decimal) -> MarketOrderView {
    MarketOrderView {
        observation_id: None,
        import_batch_id: None,
        imported_file_id: None,
        order_id: type_id,
        type_id,
        type_name: String::new(),
        side: MarketOrderSide::Sell,
        price: Money(price),
        remaining_volume: 1,
        entered_volume: 1,
        minimum_volume: 1,
        order_range: -1,
        issued_at: now(),
        duration_days: 90,
        observed_at: now(),
        revalidated_at: None,
        location_id: JITA_4_4,
        solar_system_id: JITA,
        region_id: FORGE,
        jumps: 0,
    }
}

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
            .filter_map(|type_id| {
                self.sells
                    .get(type_id)
                    .map(|price| (*type_id, vec![sell(*type_id, *price)]))
            })
            .collect())
    }
    async fn register_public_market_demand(
        &self,
        _: i64,
        items: Vec<MarketCoverageRegistration>,
        _: bool,
        _: DateTime<Utc>,
    ) -> Result<(), MarketError> {
        self.public_demand
            .lock()
            .unwrap()
            .push(items.iter().map(|item| item.type_id).collect());
        Ok(())
    }
    async fn ensure_esi_price_source_for_scope(
        &self,
        _: WorkspaceId,
        _: MarketScope,
    ) -> Result<PriceSourceId, MarketError> {
        Ok(PriceSourceId(Uuid::from_u128(7)))
    }
    async fn upsert_market_coverage(
        &self,
        _: WorkspaceId,
        _: PriceSourceId,
        items: Vec<MarketCoverageRegistration>,
    ) -> Result<(), MarketError> {
        self.coverage
            .lock()
            .unwrap()
            .push(items.iter().map(|item| item.type_id).collect());
        Ok(())
    }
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
    async fn active_sde(&self) -> Result<Option<ActiveSde>, SdeError> {
        Ok(Some(ActiveSde {
            import_id: Uuid::from_u128(5),
            source_version: "test".to_string(),
            source_label: "test".to_string(),
            source_checksum: "test".to_string(),
            completed_at: now(),
            counts: ImportCounts::default(),
        }))
    }
    async fn stargate_edges(&self) -> Result<Vec<(i64, i64)>, SdeError> {
        Ok(vec![(JITA, PERIMETER)])
    }
    async fn system_security(&self, systems: &[i64]) -> Result<HashMap<i64, Decimal>, SdeError> {
        Ok(systems.iter().map(|system| (*system, d("0.9"))).collect())
    }
    async fn type_names(&self, type_ids: &[i64]) -> Result<BTreeMap<i64, String>, SdeError> {
        Ok(type_ids
            .iter()
            .map(|id| (*id, format!("Type {id}")))
            .collect())
    }
    async fn type_classifications(
        &self,
        type_ids: &[i64],
    ) -> Result<BTreeMap<i64, SdeTypeClassification>, SdeError> {
        Ok(type_ids
            .iter()
            .map(|id| {
                let category_id = if *id == ISHTAR_BLUEPRINT { 9 } else { 6 };
                (
                    *id,
                    SdeTypeClassification {
                        category_id: Some(category_id),
                        category_name: None,
                        group_id: None,
                        group_name: None,
                    },
                )
            })
            .collect())
    }
    async fn resolve_npc_stations(
        &self,
        station_ids: &[i64],
    ) -> Result<Vec<NpcStationSearchResult>, SdeError> {
        Ok(station_ids
            .iter()
            .map(|id| {
                let system = if *id == PERIMETER_STATION {
                    PERIMETER
                } else {
                    JITA
                };
                NpcStationSearchResult {
                    station_id: *id,
                    station_name: format!("Station {id}"),
                    station_type_id: 1,
                    station_type_name: None,
                    solar_system_id: system,
                    solar_system_name: format!("System {system}"),
                    region_id: FORGE,
                    region_name: "The Forge".to_string(),
                    security_class: "high".to_string(),
                }
            })
            .collect())
    }
}

struct FakeInventory;

#[async_trait]
impl InventoryRepository for FakeInventory {
    async fn list_balances(
        &self,
        workspace_id: WorkspaceId,
        owner_id: OwnerId,
    ) -> Result<Vec<InventoryBalance>, InventoryError> {
        Ok(vec![InventoryBalance {
            key: InventoryItemKey {
                workspace_id,
                owner_id,
                type_id: ISHTAR,
            },
            type_name: String::new(),
            quantity: 1,
            total_historical_cost: Money(d("231000000")),
            average_unit_cost: Some(Money(d("231000000"))),
            revision: 1,
            last_activity_at: None,
        }])
    }
    async fn get_history(&self, _: &InventoryItemKey) -> Result<InventoryHistory, InventoryError> {
        unimplemented!()
    }
    async fn post(&self, _: InventoryPosting) -> Result<InventoryHistory, InventoryError> {
        unimplemented!()
    }
    async fn reverse_latest(
        &self,
        _: &InventoryItemKey,
        _: InventoryEventId,
        _: u64,
        _: String,
    ) -> Result<InventoryHistory, InventoryError> {
        unimplemented!()
    }
    async fn rebuild(
        &self,
        _: WorkspaceId,
        _: OwnerId,
    ) -> Result<Vec<InventoryBalance>, InventoryError> {
        unimplemented!()
    }
}

#[derive(Default)]
struct RecordingNames(Mutex<Vec<Vec<i64>>>);

#[async_trait]
impl EntityNameSource for RecordingNames {
    async fn entity_names(&self, ids: &[i64]) -> HashMap<i64, String> {
        self.0.lock().unwrap().push(ids.to_vec());
        ids.iter()
            .filter(|id| **id != OUTSIDER_CORP)
            .map(|id| (*id, format!("Entity {id}")))
            .collect()
    }
}

#[derive(Default)]
struct RecordingResolver(Mutex<Vec<Vec<i64>>>);

#[async_trait]
impl StructureLocationResolver for RecordingResolver {
    async fn resolve_structure_locations(&self, _: WorkspaceId, ids: &[i64]) {
        self.0.lock().unwrap().push(ids.to_vec());
    }
}

struct Harness {
    service: ContractsService,
    market: Arc<FakeMarket>,
    names: Arc<RecordingNames>,
    resolver: Arc<RecordingResolver>,
}

fn harness(contracts: FakeContracts, market: FakeMarket) -> Harness {
    let market = Arc::new(market);
    let names = Arc::new(RecordingNames::default());
    let resolver = Arc::new(RecordingResolver::default());
    let sde: Arc<dyn SdeReadRepository> = Arc::new(FakeSde);
    let service = ContractsService::new(
        Arc::new(contracts),
        market.clone(),
        sde.clone(),
        Arc::new(FakeInventory),
        names.clone(),
        Arc::new(UniverseJumpGraph::new(sde)),
    )
    .with_structure_resolver(resolver.clone());
    Harness {
        service,
        market,
        names,
        resolver,
    }
}

fn priced_market() -> FakeMarket {
    FakeMarket {
        sells: HashMap::from([(ISHTAR, d("278000000"))]),
        ..FakeMarket::default()
    }
}

#[tokio::test]
async fn an_issued_exchange_is_valued_with_its_margin() {
    let harness = harness(
        FakeContracts {
            stored: vec![copy(
                ANA,
                contract(1, ContractType::ItemExchange, ContractStatus::Outstanding),
            )],
            items: HashMap::from([(1, vec![item(10, ISHTAR)])]),
            ..FakeContracts::default()
        },
        priced_market(),
    );
    let overview = harness
        .service
        .overview(workspace(), owner(), SCOPE, now())
        .await
        .unwrap();
    let row = &overview.rows[0];
    assert_eq!(row.section, ContractSection::Issued);
    assert_eq!(row.value.as_ref().unwrap().value, d("278000000"));
    assert_eq!(row.sale.as_ref().unwrap().margin, Some(d("69000000")));
    assert_eq!(row.items_summary.as_ref().unwrap().more, 0);
    assert_eq!(row.issuer.name.as_deref(), Some("Ana"));
    assert!(row.issuer.mine);
    assert_eq!(overview.summary.listed_count, 1);
    // A station scope reads the region's public book.
    assert_eq!(
        *harness.market.public_demand.lock().unwrap(),
        vec![vec![ISHTAR]]
    );
    assert!(harness.market.coverage.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_finished_transfer_between_my_characters_has_no_margin() {
    let transfer = CharacterContract {
        acceptor_id: Some(RHO),
        price: Some(Decimal::ZERO),
        date_completed: Some("2026-12-15T00:00:00Z".parse().unwrap()),
        ..contract(1, ContractType::ItemExchange, ContractStatus::Finished)
    };
    let harness = harness(
        FakeContracts {
            stored: vec![copy(ANA, transfer.clone()), copy(RHO, transfer)],
            items: HashMap::from([(1, vec![item(10, ISHTAR)])]),
            ..FakeContracts::default()
        },
        priced_market(),
    );
    let overview = harness
        .service
        .overview(workspace(), owner(), SCOPE, now())
        .await
        .unwrap();
    let row = &overview.rows[0];
    assert_eq!(row.section, ContractSection::History);
    assert_eq!(row.sale.as_ref().unwrap().margin, None);
}

#[tokio::test]
async fn nothing_is_registered_for_history_contracts() {
    let harness = harness(
        FakeContracts {
            stored: vec![copy(
                ANA,
                contract(1, ContractType::ItemExchange, ContractStatus::Finished),
            )],
            items: HashMap::from([(1, vec![item(10, ISHTAR)])]),
            ..FakeContracts::default()
        },
        priced_market(),
    );
    let overview = harness
        .service
        .overview(workspace(), owner(), SCOPE, now())
        .await
        .unwrap();
    assert_eq!(overview.rows[0].section, ContractSection::History);
    // Still valued, at today's prices.
    assert!(overview.rows[0].value.is_some());
    assert!(harness.market.coverage.lock().unwrap().is_empty());
    assert!(harness.market.public_demand.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_public_scope_registers_public_demand_without_blueprints() {
    let harness = harness(
        FakeContracts {
            stored: vec![copy(
                ANA,
                contract(1, ContractType::ItemExchange, ContractStatus::Outstanding),
            )],
            items: HashMap::from([(1, vec![item(10, ISHTAR), item(11, ISHTAR_BLUEPRINT)])]),
            ..FakeContracts::default()
        },
        priced_market(),
    );
    let scope = MarketScope {
        region_id: FORGE,
        location_id: None,
    };
    let overview = harness
        .service
        .overview(workspace(), owner(), scope, now())
        .await
        .unwrap();
    assert_eq!(
        *harness.market.public_demand.lock().unwrap(),
        vec![vec![ISHTAR]]
    );
    let value = overview.rows[0].value.as_ref().unwrap();
    assert_eq!(value.unvalued_blueprints, 1);
    assert!(value.is_partial());
}

#[tokio::test]
async fn names_are_resolved_in_one_batch_without_workspace_characters() {
    let assigned = CharacterContract {
        issuer_id: OUTSIDER,
        issuer_corporation_id: OUTSIDER_CORP,
        assignee_id: Some(RHO),
        ..contract(1, ContractType::ItemExchange, ContractStatus::Outstanding)
    };
    let issued = CharacterContract {
        acceptor_id: Some(OUTSIDER),
        ..contract(2, ContractType::ItemExchange, ContractStatus::Finished)
    };
    let harness = harness(
        FakeContracts {
            stored: vec![copy(RHO, assigned), copy(ANA, issued)],
            ..FakeContracts::default()
        },
        FakeMarket::default(),
    );
    let overview = harness
        .service
        .overview(workspace(), owner(), SCOPE, now())
        .await
        .unwrap();
    let calls = harness.names.0.lock().unwrap();
    assert_eq!(calls.len(), 1);
    let mut asked = calls[0].clone();
    asked.sort_unstable();
    assert_eq!(asked, vec![98_000_001, OUTSIDER_CORP, OUTSIDER]);
    let row = &overview.rows[0];
    assert_eq!(row.section, ContractSection::AssignedToMe);
    assert_eq!(
        row.issuer.name.as_deref(),
        Some(&*format!("Entity {OUTSIDER}"))
    );
    assert_eq!(row.issuer_corporation.name, None);
    assert_eq!(row.assignee.as_ref().unwrap().name.as_deref(), Some("Rho"));
}

#[tokio::test]
async fn an_unresolved_structure_does_not_fail_the_page() {
    let at_citadel = CharacterContract {
        start_location_id: Some(UNKNOWN_CITADEL),
        end_location_id: Some(UNKNOWN_CITADEL),
        ..contract(1, ContractType::ItemExchange, ContractStatus::Outstanding)
    };
    let harness = harness(
        FakeContracts {
            stored: vec![copy(ANA, at_citadel)],
            ..FakeContracts::default()
        },
        FakeMarket::default(),
    );
    let overview = harness
        .service
        .overview(workspace(), owner(), SCOPE, now())
        .await
        .unwrap();
    assert_eq!(
        *harness.resolver.0.lock().unwrap(),
        vec![vec![UNKNOWN_CITADEL]]
    );
    let location = overview.rows[0].start_location.as_ref().unwrap();
    assert_eq!(location.location_id, UNKNOWN_CITADEL);
    assert_eq!(location.name, None);
    assert_eq!(location.solar_system_id, None);
}

#[tokio::test]
async fn without_any_prices_every_value_is_unknown_and_the_page_loads() {
    let harness = harness(
        FakeContracts {
            stored: vec![copy(
                ANA,
                contract(1, ContractType::ItemExchange, ContractStatus::Outstanding),
            )],
            items: HashMap::from([(1, vec![item(10, ISHTAR)])]),
            ..FakeContracts::default()
        },
        FakeMarket::default(),
    );
    let overview = harness
        .service
        .overview(workspace(), owner(), SCOPE, now())
        .await
        .unwrap();
    let row = &overview.rows[0];
    assert_eq!(row.value, None);
    // The cost basis is still known, but there's no vs value.
    let sale = row.sale.as_ref().unwrap();
    assert_eq!(sale.vs_value, None);
    assert_eq!(sale.margin, Some(d("69000000")));
}

#[tokio::test]
async fn an_alt_to_alt_courier_shows_once_with_its_route() {
    let courier = CharacterContract {
        status: ContractStatus::InProgress,
        acceptor_id: Some(RHO),
        reward: Some(d("10000000")),
        collateral: Some(d("500000000")),
        date_accepted: Some("2026-12-15T00:00:00Z".parse().unwrap()),
        days_to_complete: Some(3),
        end_location_id: Some(PERIMETER_STATION),
        price: None,
        ..contract(1, ContractType::Courier, ContractStatus::InProgress)
    };
    let harness = harness(
        FakeContracts {
            stored: vec![
                StoredContract {
                    items_fetched: true,
                    ..copy(ANA, courier.clone())
                },
                copy(RHO, courier),
            ],
            ..FakeContracts::default()
        },
        FakeMarket::default(),
    );
    let overview = harness
        .service
        .overview(workspace(), owner(), SCOPE, now())
        .await
        .unwrap();
    assert_eq!(overview.rows.len(), 1);
    let row = &overview.rows[0];
    assert_eq!(row.section, ContractSection::BetweenMyCharacters);
    let courier = row.courier.as_ref().unwrap();
    assert_eq!(courier.jumps, Some(1));
    assert_eq!(courier.reward_per_jump, Some(d("10000000")));
    assert_eq!(courier.via_low_sec, Some(false));
    assert!(!row.items_pending);

    let detail = harness
        .service
        .detail(workspace(), owner(), SCOPE, 1, now())
        .await
        .unwrap();
    let route = detail.route.unwrap();
    assert_eq!(
        route
            .iter()
            .map(|system| system.solar_system_id)
            .collect::<Vec<_>>(),
        vec![JITA, PERIMETER]
    );
}

#[tokio::test]
async fn the_detail_lists_item_lines_and_bids_and_404s_unknown_contracts() {
    let auction = CharacterContract {
        buyout: Some(d("400000000")),
        ..contract(1, ContractType::Auction, ContractStatus::Outstanding)
    };
    let harness = harness(
        FakeContracts {
            stored: vec![copy(ANA, auction)],
            items: HashMap::from([(1, vec![item(10, ISHTAR)])]),
            bids: HashMap::from([(
                1,
                vec![ContractBid {
                    bid_id: 5,
                    bidder_id: OUTSIDER,
                    amount: d("310000000"),
                    date_bid: now(),
                }],
            )]),
        },
        priced_market(),
    );
    let detail = harness
        .service
        .detail(workspace(), owner(), SCOPE, 1, now())
        .await
        .unwrap();
    assert_eq!(detail.row.top_bid, Some(d("310000000")));
    assert_eq!(detail.items[0].line_value, Some(d("278000000")));
    assert_eq!(detail.items[0].line_cost, Some(d("231000000")));
    assert_eq!(
        detail.bids[0].bidder.name.as_deref(),
        Some(&*format!("Entity {OUTSIDER}"))
    );
    assert!(matches!(
        harness
            .service
            .detail(workspace(), owner(), SCOPE, 99, now())
            .await,
        Err(ContractsError::NotFound(99))
    ));
}
