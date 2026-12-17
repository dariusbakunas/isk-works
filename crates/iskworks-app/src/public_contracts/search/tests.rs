use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex as StdMutex;

use async_trait::async_trait;
use chrono::Duration;
use iskworks_core::public_contract::{
    ListRunOutcome, PruneOutcome, PublicContract, PublicContractItem, RegionClaim,
    StoredPublicContract,
};
use iskworks_core::{MarketError, MarketLocationClassification};
use iskworks_esi::{
    AssetObservation, AuthenticatedToken, EsiError, EsiResponse, IndustrySystemCostIndex,
    PkceVerifier, PublicContractBidObservation, RefreshedToken, StructureInformation,
    WalletTransactionObservation,
};
use iskworks_sde::{ActiveSde, ImportCounts, MarketItemCandidate, NpcStationSearchResult};
use uuid::Uuid;

use super::*;

pub(crate) const FORGE: i64 = 10_000_002;
pub(crate) const DOMAIN: i64 = 10_000_043;
pub(crate) const JITA: i64 = 30_000_142;
pub(crate) const PERIMETER: i64 = 30_000_144;
pub(crate) const NEW_CALDARI: i64 = 30_000_145;
pub(crate) const AMARR: i64 = 30_002_187;
pub(crate) const JITA_4_4: i64 = 60_003_760;
pub(crate) const PERIMETER_STATION: i64 = 60_000_001;
pub(crate) const AMARR_STATION: i64 = 60_008_494;
pub(crate) const CITADEL: i64 = 1_040_000_000_001;
pub(crate) const ISHTAR: i64 = 12_005;
pub(crate) const ISHTAR_BLUEPRINT: i64 = 12_006;
pub(crate) const HAC_GROUP: i64 = 358;
pub(crate) const SHIPS_MARKET_GROUP: i64 = 4;
pub(crate) const ANA: i64 = 2_119_000_001;
pub(crate) const ANA_CORP: i64 = 98_000_001;

pub(crate) fn now() -> DateTime<Utc> {
    DateTime::parse_from_rfc3339("2026-12-17T12:00:00Z")
        .unwrap()
        .with_timezone(&Utc)
}

pub(crate) fn d(value: &str) -> Decimal {
    value.parse().unwrap()
}

fn workspace() -> WorkspaceId {
    WorkspaceId(Uuid::from_u128(1))
}

pub(crate) fn contract(contract_id: i64) -> PublicContract {
    PublicContract {
        contract_id,
        region_id: FORGE,
        contract_type: ContractType::ItemExchange,
        issuer_id: ANA,
        issuer_corporation_id: ANA_CORP,
        for_corporation: false,
        title: None,
        date_issued: now() - Duration::hours(1),
        date_expired: now() + Duration::days(13),
        days_to_complete: None,
        start_location_id: Some(JITA_4_4),
        end_location_id: Some(JITA_4_4),
        price: Some(d("300000000")),
        buyout: None,
        reward: None,
        collateral: None,
        volume: Some(d("10000")),
    }
}

pub(crate) fn hit(contract: PublicContract) -> SearchHit {
    SearchHit {
        start_system_id: Some(JITA),
        single_type_id: Some(ISHTAR),
        offered_quantity: Some(1),
        first_offered_type_id: Some(ISHTAR),
        first_offered_blueprint: None,
        offered_lines: 1,
        wanted_lines: 0,
        estimated_value: Some(d("250000000")),
        offers_blueprint_copy: false,
        unpriced_type_ids: vec![],
        sort_key: Some(d("1")),
        contract,
    }
}

// ---- fakes ---------------------------------------------------------------

#[derive(Default)]
pub(crate) struct FakeContracts {
    pub(crate) demand: StdMutex<Vec<i64>>,
    pub(crate) covered: Vec<CoveredRegion>,
    pub(crate) hits: Vec<SearchHit>,
    pub(crate) searches: StdMutex<Vec<ContractSearch>>,
    pub(crate) stored: HashMap<i64, StoredPublicContract>,
    pub(crate) items: HashMap<i64, Vec<PublicContractItem>>,
    pub(crate) averages: HashMap<i64, Decimal>,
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
        Ok(self.covered.clone())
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
        Ok(self.hits.clone())
    }
    async fn contract(&self, contract_id: i64) -> Result<Option<StoredPublicContract>, StoreError> {
        Ok(self.stored.get(&contract_id).cloned())
    }
    async fn contract_items(
        &self,
        contract_id: i64,
    ) -> Result<Vec<PublicContractItem>, StoreError> {
        Ok(self.items.get(&contract_id).cloned().unwrap_or_default())
    }
    async fn average_prices(&self, type_ids: &[i64]) -> Result<HashMap<i64, Decimal>, StoreError> {
        Ok(type_ids
            .iter()
            .filter_map(|id| self.averages.get(id).map(|price| (*id, *price)))
            .collect())
    }
}

#[derive(Default)]
pub(crate) struct FakeMarket {
    pub(crate) sells: HashMap<i64, Decimal>,
    pub(crate) public_demand: StdMutex<Vec<Vec<i64>>>,
}

#[async_trait]
impl iskworks_core::FakeMarketRepository for FakeMarket {
    async fn scoped_order_books(
        &self,
        _: WorkspaceId,
        _: iskworks_core::MarketScope,
        type_ids: &[i64],
    ) -> Result<BTreeMap<i64, Vec<iskworks_core::MarketOrderView>>, MarketError> {
        Ok(type_ids
            .iter()
            .filter_map(|type_id| {
                self.sells.get(type_id).map(|price| {
                    (
                        *type_id,
                        vec![iskworks_core::MarketOrderView {
                            observation_id: None,
                            import_batch_id: None,
                            imported_file_id: None,
                            order_id: *type_id,
                            type_id: *type_id,
                            type_name: String::new(),
                            side: iskworks_core::MarketOrderSide::Sell,
                            price: iskworks_core::Money(*price),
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
                        }],
                    )
                })
            })
            .collect())
    }
    async fn register_public_market_demand(
        &self,
        _: i64,
        items: Vec<iskworks_core::MarketCoverageRegistration>,
        _: bool,
        _: DateTime<Utc>,
    ) -> Result<(), MarketError> {
        self.public_demand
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

pub(crate) struct FakeSde;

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
    // Jita – Perimeter – New Caldari, and Amarr far away.
    async fn stargate_edges(&self) -> Result<Vec<(i64, i64)>, SdeError> {
        Ok(vec![
            (JITA, PERIMETER),
            (PERIMETER, NEW_CALDARI),
            (AMARR, 30_002_188),
        ])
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
    async fn published_type_ids_in(
        &self,
        groups: &[i64],
        categories: &[i64],
    ) -> Result<Vec<i64>, SdeError> {
        assert!(categories.is_empty());
        Ok(if groups == [HAC_GROUP] {
            vec![ISHTAR, 12_011]
        } else {
            vec![]
        })
    }
    async fn list_market_group_subtree_item_ids(
        &self,
        root: i64,
    ) -> Result<Vec<MarketItemCandidate>, SdeError> {
        assert_eq!(root, SHIPS_MARKET_GROUP);
        Ok(vec![MarketItemCandidate {
            type_id: 587,
            type_name: "Rifter".into(),
        }])
    }
    async fn resolve_npc_stations(
        &self,
        station_ids: &[i64],
    ) -> Result<Vec<NpcStationSearchResult>, SdeError> {
        Ok(station_ids
            .iter()
            .map(|id| {
                let system = match *id {
                    PERIMETER_STATION => PERIMETER,
                    AMARR_STATION => AMARR,
                    _ => JITA,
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

#[derive(Default)]
pub(crate) struct RecordingNames(pub(super) StdMutex<Vec<Vec<i64>>>);

#[async_trait]
impl EntityNameSource for RecordingNames {
    async fn entity_names(&self, ids: &[i64]) -> HashMap<i64, String> {
        self.0.lock().unwrap().push(ids.to_vec());
        ids.iter().map(|id| (*id, format!("Entity {id}"))).collect()
    }
}

#[derive(Default)]
pub(crate) struct BidsTransport {
    pub(crate) bids: Vec<PublicContractBidObservation>,
    pub(crate) calls: StdMutex<Vec<i64>>,
}

#[async_trait]
impl EsiTransport for BidsTransport {
    async fn exchange_code(
        &self,
        _: &str,
        _: &PkceVerifier,
    ) -> Result<AuthenticatedToken, EsiError> {
        unimplemented!()
    }
    async fn refresh(&self, _: &str) -> Result<RefreshedToken, EsiError> {
        unimplemented!()
    }
    async fn assets(
        &self,
        _: &str,
        _: i64,
        _: u32,
        _: Option<&str>,
    ) -> Result<EsiResponse<AssetObservation>, EsiError> {
        unimplemented!()
    }
    async fn wallet_transactions(
        &self,
        _: &str,
        _: i64,
        _: Option<i64>,
        _: Option<&str>,
    ) -> Result<EsiResponse<WalletTransactionObservation>, EsiError> {
        unimplemented!()
    }
    async fn structure(&self, _: &str, _: i64) -> Result<StructureInformation, EsiError> {
        unimplemented!()
    }
    async fn industry_systems(&self) -> Result<EsiResponse<IndustrySystemCostIndex>, EsiError> {
        unimplemented!()
    }
    async fn public_contract_bids(
        &self,
        contract_id: i64,
    ) -> Result<EsiResponse<PublicContractBidObservation>, EsiError> {
        self.calls.lock().unwrap().push(contract_id);
        Ok(EsiResponse {
            records: self.bids.clone(),
            not_modified: false,
            metadata: Default::default(),
        })
    }
}

pub(crate) struct Harness {
    pub(crate) service: PublicContractsService,
    pub(crate) contracts: Arc<FakeContracts>,
    pub(crate) market: Arc<FakeMarket>,
    pub(crate) names: Arc<RecordingNames>,
    pub(crate) transport: Arc<BidsTransport>,
}

pub(crate) fn harness(contracts: FakeContracts) -> Harness {
    harness_with(contracts, FakeMarket::default(), BidsTransport::default())
}

pub(crate) fn harness_with(
    contracts: FakeContracts,
    market: FakeMarket,
    transport: BidsTransport,
) -> Harness {
    let contracts = Arc::new(contracts);
    let market = Arc::new(market);
    let names = Arc::new(RecordingNames::default());
    let transport = Arc::new(transport);
    let sde: Arc<dyn SdeReadRepository> = Arc::new(FakeSde);
    let service = PublicContractsService::new(
        contracts.clone(),
        contracts.clone(),
        market.clone(),
        sde.clone(),
        names.clone(),
        Arc::new(UniverseJumpGraph::new(sde)),
        transport.clone(),
    );
    Harness {
        service,
        contracts,
        market,
        names,
        transport,
    }
}

fn request() -> SearchRequest {
    SearchRequest {
        region_ids: vec![FORGE],
        ..SearchRequest::default()
    }
}

async fn search(harness: &Harness, request: SearchRequest) -> PublicContractSearchPage {
    harness
        .service
        .search(workspace(), request, now())
        .await
        .unwrap()
}

// ---- search ------------------------------------------------------------

#[tokio::test]
async fn every_searched_region_registers_demand_and_reports_its_index() {
    let harness = harness(FakeContracts {
        covered: vec![CoveredRegion {
            region_id: FORGE,
            listed_at: Some(now() - Duration::minutes(10)),
            contracts: 32_000,
            items_pending: 120,
        }],
        ..FakeContracts::default()
    });

    let page = search(
        &harness,
        SearchRequest {
            region_ids: vec![DOMAIN, FORGE, FORGE],
            ..request()
        },
    )
    .await;

    assert_eq!(*harness.contracts.demand.lock().unwrap(), [FORGE, DOMAIN]);
    assert_eq!(
        page.regions,
        [
            RegionCoverage {
                region_id: FORGE,
                region_name: Some(format!("Entity {FORGE}")),
                listed_at: Some(now() - Duration::minutes(10)),
                contract_count: 32_000,
                items_pending: 120,
            },
            // Searched for the first time: being indexed.
            RegionCoverage {
                region_id: DOMAIN,
                region_name: Some(format!("Entity {DOMAIN}")),
                listed_at: None,
                contract_count: 0,
                items_pending: 0,
            },
        ]
    );
}

#[tokio::test]
async fn invalid_queries_are_refused_before_anything_is_registered() {
    let harness = harness(FakeContracts::default());
    for bad in [
        SearchRequest::default(),
        SearchRequest {
            max_jumps: Some(21),
            ..request()
        },
        SearchRequest {
            contract_type: Some(ContractType::Loan),
            ..request()
        },
        SearchRequest {
            cursor: Some("junk".into()),
            ..request()
        },
        // A cursor from another sort.
        SearchRequest {
            sort: Some(SearchSort::Price),
            cursor: Some("issued~1~2".into()),
            ..request()
        },
    ] {
        let result = harness
            .service
            .search(workspace(), bad.clone(), now())
            .await;
        assert!(
            matches!(result, Err(PublicContractsError::Invalid(_))),
            "{bad:?}"
        );
    }
    assert!(harness.contracts.demand.lock().unwrap().is_empty());
}

#[tokio::test]
async fn groups_and_market_groups_expand_to_types_and_the_sort_defaults_by_query() {
    let harness = harness(FakeContracts::default());

    search(
        &harness,
        SearchRequest {
            group_ids: vec![HAC_GROUP],
            ..request()
        },
    )
    .await;
    search(
        &harness,
        SearchRequest {
            type_ids: vec![ISHTAR],
            market_group_ids: vec![SHIPS_MARKET_GROUP],
            type_match: TypeMatch::Contains,
            ..request()
        },
    )
    .await;
    search(&harness, request()).await;
    search(
        &harness,
        SearchRequest {
            contract_type: Some(ContractType::Courier),
            ..request()
        },
    )
    .await;

    let searches = harness.contracts.searches.lock().unwrap();
    assert_eq!(searches[0].type_ids, Some(vec![ISHTAR, 12_011]));
    assert_eq!(searches[0].sort, SearchSort::PricePerUnit);
    assert_eq!(searches[1].type_ids, Some(vec![587, ISHTAR]));
    assert_eq!(searches[1].sort, SearchSort::VsMarket);
    assert_eq!(searches[2].type_ids, None);
    assert!(searches[2].exclude_wanted);
    assert_eq!(searches[3].sort, SearchSort::Price);
    assert_eq!(searches[3].contract_type, ContractType::Courier);
}

#[tokio::test]
async fn a_group_without_published_types_finds_nothing_without_querying() {
    let harness = harness(FakeContracts {
        hits: vec![hit(contract(1))],
        ..FakeContracts::default()
    });

    let page = search(
        &harness,
        SearchRequest {
            group_ids: vec![1],
            ..request()
        },
    )
    .await;

    assert!(page.rows.is_empty());
    assert!(harness.contracts.searches.lock().unwrap().is_empty());
}

#[tokio::test]
async fn near_system_limits_start_systems_and_shows_jumps_across_borders() {
    let mut far = hit(PublicContract {
        start_location_id: Some(PERIMETER_STATION),
        ..contract(2)
    });
    far.start_system_id = Some(PERIMETER);
    let harness = harness(FakeContracts {
        hits: vec![hit(contract(1)), far],
        ..FakeContracts::default()
    });

    let page = search(
        &harness,
        SearchRequest {
            near_system_id: Some(NEW_CALDARI),
            max_jumps: Some(2),
            ..request()
        },
    )
    .await;

    assert_eq!(
        harness.contracts.searches.lock().unwrap()[0].system_ids,
        Some(vec![JITA, PERIMETER, NEW_CALDARI])
    );
    assert_eq!(page.rows[0].jumps, Some(2));
    assert_eq!(page.rows[1].jumps, Some(1));
    assert_eq!(
        page.rows[1]
            .start_location
            .as_ref()
            .map(|l| l.solar_system_id),
        Some(Some(PERIMETER))
    );
}

#[tokio::test]
async fn rows_value_against_the_estimate_and_price_single_types_per_unit() {
    // 10 Ishtars for 2.5B against a 3B estimate.
    let single = SearchHit {
        offered_quantity: Some(10),
        estimated_value: Some(d("3000000000")),
        ..hit(PublicContract {
            price: Some(d("2500000000")),
            ..contract(1)
        })
    };
    // An Ishtar + 14 more lines, wanting something back.
    let bundle = SearchHit {
        single_type_id: None,
        offered_quantity: None,
        offered_lines: 15,
        wanted_lines: 1,
        estimated_value: Some(d("200000000")),
        unpriced_type_ids: vec![99],
        ..hit(contract(2))
    };
    // A BPC: no value.
    let copy = SearchHit {
        single_type_id: Some(ISHTAR_BLUEPRINT),
        first_offered_type_id: Some(ISHTAR_BLUEPRINT),
        first_offered_blueprint: Some(ItemBlueprint {
            copy: true,
            material_efficiency: 10,
            time_efficiency: 20,
            runs: Some(5),
        }),
        estimated_value: None,
        offers_blueprint_copy: true,
        ..hit(contract(3))
    };
    let harness = harness(FakeContracts {
        hits: vec![single, bundle, copy],
        ..FakeContracts::default()
    });

    let page = search(
        &harness,
        SearchRequest {
            exclude_wanted: Some(false),
            ..request()
        },
    )
    .await;

    let single = &page.rows[0];
    assert_eq!(single.price_per_unit, Some(d("250000000")));
    assert_eq!(single.vs_market, Some(d("-0.1667")));
    assert_eq!(
        single.offered,
        Some(OfferedSummary {
            type_id: ISHTAR,
            type_name: Some(format!("Type {ISHTAR}")),
            quantity: Some(10),
            more: 0
        })
    );
    let bundle = &page.rows[1];
    assert_eq!(bundle.price_per_unit, None);
    assert_eq!(bundle.vs_market, Some(d("0.5")));
    assert_eq!(
        bundle.offered.as_ref().map(|o| (o.quantity, o.more)),
        Some((None, 14))
    );
    assert!(bundle.asks_for_items);
    assert_eq!(bundle.unpriced_type_ids, [99]);
    let copy = &page.rows[2];
    assert_eq!((copy.estimated_value, copy.vs_market), (None, None));
    assert!(copy.offers_blueprint_copy);
    assert_eq!(
        copy.blueprint.map(|b| (b.material_efficiency, b.runs)),
        Some((10, Some(5)))
    );
}

#[tokio::test]
async fn a_full_page_links_the_next_one_from_its_last_row() {
    let hits: Vec<SearchHit> = (1..=SEARCH_PAGE_SIZE)
        .map(|id| SearchHit {
            sort_key: Some(Decimal::from(id * 10)),
            ..hit(contract(id))
        })
        .collect();
    let harness = harness(FakeContracts {
        hits,
        ..FakeContracts::default()
    });

    let page = search(
        &harness,
        SearchRequest {
            sort: Some(SearchSort::Price),
            ..request()
        },
    )
    .await;
    assert_eq!(page.next_cursor.as_deref(), Some("price~500~50"));
    assert_eq!(page.sort, "price");

    search(
        &harness,
        SearchRequest {
            sort: Some(SearchSort::Price),
            cursor: page.next_cursor,
            ..request()
        },
    )
    .await;
    assert_eq!(
        harness.contracts.searches.lock().unwrap()[1].after,
        Some(SearchCursor {
            sort: SearchSort::Price,
            key: Some(d("500")),
            contract_id: 50
        })
    );
}

#[tokio::test]
async fn names_come_in_one_batch_and_a_corporation_contract_says_so() {
    let harness = harness(FakeContracts {
        hits: vec![hit(PublicContract {
            for_corporation: true,
            ..contract(1)
        })],
        ..FakeContracts::default()
    });

    let page = search(&harness, request()).await;

    let row = &page.rows[0];
    assert!(row.for_corporation);
    assert_eq!(
        row.issuer_corporation.name,
        Some(format!("Entity {ANA_CORP}"))
    );
    assert_eq!(row.issuer.name, Some(format!("Entity {ANA}")));
    assert_eq!(
        *harness.names.0.lock().unwrap(),
        [vec![FORGE, ANA_CORP, ANA]]
    );
}

#[tokio::test]
async fn a_courier_row_has_its_route_and_rates_but_no_items() {
    let courier = SearchHit {
        single_type_id: None,
        offered_quantity: None,
        first_offered_type_id: None,
        offered_lines: 0,
        estimated_value: None,
        sort_key: None,
        ..hit(PublicContract {
            contract_type: ContractType::Courier,
            price: None,
            reward: Some(d("20000000")),
            collateral: Some(d("1000000000")),
            volume: Some(d("12500")),
            days_to_complete: Some(3),
            end_location_id: Some(PERIMETER_STATION),
            ..contract(1)
        })
    };
    let to_amarr = SearchHit {
        contract: PublicContract {
            contract_id: 2,
            end_location_id: Some(AMARR_STATION),
            ..courier.contract.clone()
        },
        ..courier.clone()
    };
    let harness = harness(FakeContracts {
        hits: vec![courier, to_amarr],
        ..FakeContracts::default()
    });

    let page = search(
        &harness,
        SearchRequest {
            contract_type: Some(ContractType::Courier),
            ..request()
        },
    )
    .await;

    let row = &page.rows[0];
    assert_eq!(row.offered, None);
    assert_eq!(row.estimated_value, None);
    let courier = row.courier.as_ref().unwrap();
    assert_eq!(courier.route_jumps, Some(1));
    assert_eq!(courier.reward_per_jump, Some(d("20000000")));
    assert_eq!(courier.reward_per_m3, Some(d("1600")));
    assert_eq!(courier.days_to_complete, Some(3));
    assert_eq!(
        courier
            .end_location
            .as_ref()
            .and_then(|l| l.solar_system_id),
        Some(PERIMETER)
    );
    // No stargate path from Jita to Amarr in the fake graph.
    let unreachable = page.rows[1].courier.as_ref().unwrap();
    assert_eq!(
        (unreachable.route_jumps, unreachable.reward_per_jump),
        (None, None)
    );
}

#[tokio::test]
async fn the_regions_list_names_each_covered_region() {
    let harness = harness(FakeContracts {
        covered: vec![CoveredRegion {
            region_id: FORGE,
            listed_at: None,
            contracts: 0,
            items_pending: 0,
        }],
        ..FakeContracts::default()
    });

    let regions = harness.service.regions(now()).await.unwrap();

    assert_eq!(regions[0].region_name, Some(format!("Entity {FORGE}")));
}

#[tokio::test]
async fn an_unresolved_structure_shows_by_id_without_a_system() {
    let mut at_citadel = hit(PublicContract {
        start_location_id: Some(CITADEL),
        ..contract(1)
    });
    at_citadel.start_system_id = None;
    let harness = harness(FakeContracts {
        hits: vec![at_citadel],
        ..FakeContracts::default()
    });

    let page = search(&harness, request()).await;

    let location = page.rows[0].start_location.as_ref().unwrap();
    assert_eq!(
        (
            location.location_id,
            location.name.as_ref(),
            location.solar_system_id
        ),
        (CITADEL, None, None)
    );
}

#[tokio::test]
async fn estimates_are_to_the_cent() {
    let harness = harness(FakeContracts {
        hits: vec![SearchHit {
            estimated_value: Some(d("238938452.3612345678")),
            ..hit(contract(1))
        }],
        ..FakeContracts::default()
    });

    let page = search(&harness, request()).await;

    assert_eq!(
        page.rows[0].estimated_value.map(|value| value.to_string()),
        Some("238938452.36".to_string())
    );
}
