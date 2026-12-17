use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use async_trait::async_trait;
use iskworks_core::public_contract::{ItemsState, PruneOutcome};
use iskworks_core::StoreError;
use iskworks_esi::{
    AssetObservation, AuthenticatedToken, EsiResponse, EsiResponseMetadata,
    IndustrySystemCostIndex, PkceVerifier, RefreshedToken, StructureInformation,
    WalletTransactionObservation,
};
use rust_decimal::Decimal;

use super::*;

const FORGE: i64 = 10_000_002;

// ---- repository fake ---------------------------------------------------

#[derive(Default)]
struct State {
    claimable: Vec<i64>,
    contracts: BTreeMap<i64, (PublicContract, ItemsState)>,
    completed: Vec<(i64, Vec<i64>, i32, DateTime<Utc>)>,
    failed: Vec<(i64, String, DateTime<Utc>)>,
    items: HashMap<i64, Vec<PublicContractItem>>,
    failures: Vec<i64>,
}

#[derive(Default)]
struct FakeRepository(Mutex<State>);

impl FakeRepository {
    fn with_region(region_id: i64) -> Self {
        let repository = Self::default();
        repository.0.lock().unwrap().claimable.push(region_id);
        repository
    }

    fn pending(contract_ids: &[i64]) -> Self {
        let repository = Self::default();
        let now = Utc::now();
        let mut state = repository.0.lock().unwrap();
        for (age, &contract_id) in contract_ids.iter().enumerate() {
            let contract = PublicContract {
                date_issued: now - Duration::minutes(age as i64),
                ..contract_from_esi(FORGE, listed(contract_id, "item_exchange"))
            };
            state
                .contracts
                .insert(contract_id, (contract, ItemsState::Pending));
        }
        drop(state);
        repository
    }

    fn state(&self, contract_id: i64) -> ItemsState {
        self.0.lock().unwrap().contracts[&contract_id].1
    }
}

#[async_trait]
impl PublicContractRepository for FakeRepository {
    async fn register_region_demand(&self, _: i64, _: DateTime<Utc>) -> Result<(), StoreError> {
        unimplemented!("ingest never registers demand")
    }

    async fn claim_due_regions(
        &self,
        now: DateTime<Utc>,
        _lease_until: DateTime<Utc>,
        _limit: i64,
    ) -> Result<Vec<RegionClaim>, StoreError> {
        Ok(std::mem::take(&mut self.0.lock().unwrap().claimable)
            .into_iter()
            .map(|region_id| RegionClaim {
                region_id,
                claimed_at: now,
            })
            .collect())
    }

    async fn store_list_page(
        &self,
        contracts: &[PublicContract],
        _now: DateTime<Utc>,
    ) -> Result<(), StoreError> {
        let mut state = self.0.lock().unwrap();
        for contract in contracts {
            state
                .contracts
                .entry(contract.contract_id)
                .or_insert_with(|| (contract.clone(), contract.initial_items_state()));
        }
        Ok(())
    }

    async fn complete_list_run(
        &self,
        claim: RegionClaim,
        seen: &[i64],
        page_count: i32,
        next_refresh_at: DateTime<Utc>,
        _now: DateTime<Utc>,
    ) -> Result<Option<ListRunOutcome>, StoreError> {
        let mut seen = seen.to_vec();
        seen.sort_unstable();
        self.0
            .lock()
            .unwrap()
            .completed
            .push((claim.region_id, seen, page_count, next_refresh_at));
        Ok(Some(ListRunOutcome::default()))
    }

    async fn fail_list_run(
        &self,
        claim: RegionClaim,
        error: &str,
        not_before: DateTime<Utc>,
        _now: DateTime<Utc>,
    ) -> Result<bool, StoreError> {
        self.0
            .lock()
            .unwrap()
            .failed
            .push((claim.region_id, error.to_string(), not_before));
        Ok(true)
    }

    async fn covered_regions(&self, _now: DateTime<Utc>) -> Result<Vec<CoveredRegion>, StoreError> {
        let state = self.0.lock().unwrap();
        let mut regions: Vec<i64> = state.contracts.values().map(|(c, _)| c.region_id).collect();
        regions.sort_unstable();
        regions.dedup();
        Ok(regions
            .into_iter()
            .map(|region_id| CoveredRegion {
                region_id,
                listed_at: None,
                contracts: 0,
                items_pending: 0,
            })
            .collect())
    }

    async fn due_items(
        &self,
        region_id: i64,
        _now: DateTime<Utc>,
        limit: i64,
    ) -> Result<Vec<i64>, StoreError> {
        let state = self.0.lock().unwrap();
        let mut due: Vec<_> = state
            .contracts
            .values()
            .filter(|(contract, items)| {
                contract.region_id == region_id && *items == ItemsState::Pending
            })
            .map(|(contract, _)| (contract.date_issued, contract.contract_id))
            .collect();
        due.sort_unstable_by(|a, b| b.cmp(a));
        Ok(due
            .into_iter()
            .take(limit as usize)
            .map(|(_, contract_id)| contract_id)
            .collect())
    }

    async fn store_items(
        &self,
        contract_id: i64,
        items: &[PublicContractItem],
        _now: DateTime<Utc>,
    ) -> Result<(), StoreError> {
        let mut state = self.0.lock().unwrap();
        state.items.insert(contract_id, items.to_vec());
        state.contracts.get_mut(&contract_id).unwrap().1 = ItemsState::Fetched;
        Ok(())
    }

    async fn mark_items_gone(&self, contract_id: i64, _: DateTime<Utc>) -> Result<(), StoreError> {
        self.0
            .lock()
            .unwrap()
            .contracts
            .get_mut(&contract_id)
            .unwrap()
            .1 = ItemsState::Gone;
        Ok(())
    }

    async fn mark_items_not_applicable(
        &self,
        contract_id: i64,
        _: DateTime<Utc>,
    ) -> Result<(), StoreError> {
        self.0
            .lock()
            .unwrap()
            .contracts
            .get_mut(&contract_id)
            .unwrap()
            .1 = ItemsState::NotApplicable;
        Ok(())
    }

    async fn record_items_failure(
        &self,
        contract_id: i64,
        _: DateTime<Utc>,
    ) -> Result<(), StoreError> {
        self.0.lock().unwrap().failures.push(contract_id);
        Ok(())
    }

    async fn prune(&self, _: DateTime<Utc>) -> Result<PruneOutcome, StoreError> {
        unimplemented!("ingest never prunes")
    }
}

// ---- transport fake ----------------------------------------------------

fn listed(contract_id: i64, contract_type: &str) -> PublicContractObservation {
    PublicContractObservation {
        contract_id,
        contract_type: contract_type.to_string(),
        issuer_id: 2_119_000_001,
        issuer_corporation_id: 98_000_001,
        for_corporation: false,
        title: None,
        date_issued: Utc::now(),
        date_expired: Utc::now() + Duration::days(14),
        days_to_complete: None,
        start_location_id: Some(60_003_760),
        end_location_id: Some(60_003_760),
        price: Some(Decimal::from(1_000_000)),
        buyout: None,
        reward: None,
        collateral: None,
        volume: None,
    }
}

fn page(
    records: Vec<PublicContractObservation>,
    pages: u32,
) -> EsiResponse<PublicContractObservation> {
    EsiResponse {
        records,
        not_modified: false,
        metadata: EsiResponseMetadata {
            pages: Some(pages),
            ..EsiResponseMetadata::default()
        },
    }
}

type ItemsAnswer = Result<PublicContractItems, EsiError>;

#[derive(Default)]
struct FakeTransport {
    pages: Mutex<HashMap<u32, Result<EsiResponse<PublicContractObservation>, EsiError>>>,
    items: Mutex<HashMap<i64, ItemsAnswer>>,
    items_calls: Mutex<Vec<i64>>,
    in_flight: AtomicUsize,
    peak: AtomicUsize,
}

impl FakeTransport {
    fn items_answer(&self, contract_id: i64, answer: ItemsAnswer) {
        self.items.lock().unwrap().insert(contract_id, answer);
    }
}

fn items(type_id: i64) -> ItemsAnswer {
    Ok(PublicContractItems::Items(EsiResponse {
        records: vec![PublicContractItemObservation {
            record_id: 1,
            type_id,
            quantity: 1,
            is_included: true,
            item_id: None,
            is_blueprint_copy: Some(true),
            material_efficiency: Some(10),
            time_efficiency: Some(20),
            runs: Some(5),
        }],
        not_modified: false,
        metadata: EsiResponseMetadata::default(),
    }))
}

#[async_trait]
impl EsiTransport for FakeTransport {
    async fn exchange_code(
        &self,
        _code: &str,
        _verifier: &PkceVerifier,
    ) -> Result<AuthenticatedToken, EsiError> {
        Err(EsiError::PermanentFailure)
    }

    async fn refresh(&self, _refresh_token: &str) -> Result<RefreshedToken, EsiError> {
        Err(EsiError::PermanentFailure)
    }

    async fn assets(
        &self,
        _access_token: &str,
        _character_id: i64,
        _page: u32,
        _etag: Option<&str>,
    ) -> Result<EsiResponse<AssetObservation>, EsiError> {
        Err(EsiError::PermanentFailure)
    }

    async fn wallet_transactions(
        &self,
        _access_token: &str,
        _character_id: i64,
        _from_id: Option<i64>,
        _etag: Option<&str>,
    ) -> Result<EsiResponse<WalletTransactionObservation>, EsiError> {
        Err(EsiError::PermanentFailure)
    }

    async fn structure(
        &self,
        _access_token: &str,
        _structure_id: i64,
    ) -> Result<StructureInformation, EsiError> {
        Err(EsiError::PermanentFailure)
    }

    async fn industry_systems(&self) -> Result<EsiResponse<IndustrySystemCostIndex>, EsiError> {
        Err(EsiError::PermanentFailure)
    }

    async fn public_contracts(
        &self,
        region_id: i64,
        page: u32,
    ) -> Result<EsiResponse<PublicContractObservation>, EsiError> {
        assert_eq!(region_id, FORGE);
        self.pages
            .lock()
            .unwrap()
            .remove(&page)
            .unwrap_or_else(|| panic!("unexpected list page {page}"))
    }

    async fn public_contract_items(
        &self,
        contract_id: i64,
        _page: u32,
    ) -> Result<PublicContractItems, EsiError> {
        let now = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
        self.peak.fetch_max(now, Ordering::SeqCst);
        tokio::task::yield_now().await;
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        self.in_flight.fetch_sub(1, Ordering::SeqCst);
        self.items_calls.lock().unwrap().push(contract_id);
        self.items
            .lock()
            .unwrap()
            .remove(&contract_id)
            .unwrap_or_else(|| items(34))
    }
}

fn ingest(
    repository: &Arc<FakeRepository>,
    transport: &Arc<FakeTransport>,
    settings: ContractIngestSettings,
) -> PublicContractIngest {
    PublicContractIngest::new(
        Arc::clone(repository) as Arc<dyn PublicContractRepository>,
        Arc::clone(transport) as Arc<dyn EsiTransport>,
        settings,
    )
}

// ---- tests -------------------------------------------------------------

#[tokio::test]
async fn a_full_list_read_stores_every_page_and_completes() {
    let repository = Arc::new(FakeRepository::with_region(FORGE));
    let transport = Arc::new(FakeTransport::default());
    transport.pages.lock().unwrap().extend([
        (
            1,
            Ok(page(vec![listed(1, "item_exchange"), listed(2, "loan")], 3)),
        ),
        (2, Ok(page(vec![listed(3, "auction")], 3))),
        (3, Ok(page(vec![listed(4, "courier")], 3))),
    ]);

    let report = ingest(&repository, &transport, ContractIngestSettings::default())
        .run_pass(Utc::now(), &CancellationToken::new())
        .await
        .unwrap();

    assert!(matches!(
        report.lists[..],
        [(FORGE, ListRunReport::Completed(_))]
    ));
    let state = repository.0.lock().unwrap();
    let (region, seen, pages, next) = &state.completed[0];
    assert_eq!(
        (*region, seen.as_slice(), *pages),
        (FORGE, &[1, 3, 4][..], 3)
    );
    assert!(*next >= Utc::now() + Duration::minutes(29));
    // The loan is dropped; the courier is stored without items to fetch.
    assert!(!state.contracts.contains_key(&2));
    assert_eq!(state.contracts[&4].1, ItemsState::NotApplicable);
    drop(state);
    // Items followed in the same pass, couriers excluded.
    let mut calls = transport.items_calls.lock().unwrap().clone();
    calls.sort_unstable();
    assert_eq!(calls, [1, 3]);
    assert_eq!(report.items_fetched, 2);
    assert_eq!(repository.state(1), ItemsState::Fetched);
}

#[tokio::test]
async fn a_failing_page_completes_nothing_and_backs_off() {
    let repository = Arc::new(FakeRepository::with_region(FORGE));
    let transport = Arc::new(FakeTransport::default());
    transport.pages.lock().unwrap().extend([
        (1, Ok(page(vec![listed(1, "item_exchange")], 3))),
        (2, Err(EsiError::TemporaryFailure)),
        (3, Ok(page(vec![listed(3, "item_exchange")], 3))),
    ]);

    let report = ingest(&repository, &transport, ContractIngestSettings::default())
        .run_pass(Utc::now(), &CancellationToken::new())
        .await
        .unwrap();

    let state = repository.0.lock().unwrap();
    assert!(state.completed.is_empty());
    assert_eq!(state.failed.len(), 1);
    assert_eq!(state.failed[0].1, "page 2: EVE is temporarily unavailable");
    assert!(matches!(
        report.lists[..],
        [(FORGE, ListRunReport::Failed(_))]
    ));
    // What was read stays stored.
    assert!(state.contracts.contains_key(&1));
}

#[tokio::test]
async fn esi_pushback_on_the_list_waits_and_stops_the_pass() {
    let repository = Arc::new(FakeRepository::with_region(FORGE));
    let transport = Arc::new(FakeTransport::default());
    transport.pages.lock().unwrap().insert(
        1,
        Err(EsiError::EsiErrorLimit {
            reset_seconds: Some(40),
        }),
    );
    let before = Utc::now();

    let report = ingest(&repository, &transport, ContractIngestSettings::default())
        .run_pass(before, &CancellationToken::new())
        .await
        .unwrap();

    assert!(report.paused.is_some());
    let state = repository.0.lock().unwrap();
    assert!(state.failed[0].2 >= before + Duration::seconds(40));
    assert!(transport.items_calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn items_outcomes_map_to_their_states() {
    let repository = Arc::new(FakeRepository::pending(&[1, 2, 3, 4]));
    let transport = Arc::new(FakeTransport::default());
    transport.items_answer(2, Ok(PublicContractItems::Gone));
    transport.items_answer(3, Ok(PublicContractItems::NotItemContract));
    transport.items_answer(4, Err(EsiError::TemporaryFailure));

    let report = ingest(&repository, &transport, ContractIngestSettings::default())
        .run_pass(Utc::now(), &CancellationToken::new())
        .await
        .unwrap();

    assert_eq!(repository.state(1), ItemsState::Fetched);
    assert_eq!(repository.state(2), ItemsState::Gone);
    assert_eq!(repository.state(3), ItemsState::NotApplicable);
    assert_eq!(repository.0.lock().unwrap().failures, [4]);
    assert_eq!(
        (
            report.items_fetched,
            report.items_gone,
            report.items_not_applicable,
            report.items_failed
        ),
        (1, 1, 1, 1)
    );
    // Blueprint attributes come through.
    let stored = repository.0.lock().unwrap().items[&1].clone();
    assert_eq!(
        stored[0].blueprint,
        Some(ItemBlueprint {
            copy: true,
            material_efficiency: 10,
            time_efficiency: 20,
            runs: Some(5)
        })
    );
}

#[tokio::test]
async fn the_batch_cap_leaves_the_rest_pending_newest_first() {
    let repository = Arc::new(FakeRepository::pending(&[1, 2, 3, 4, 5]));
    let transport = Arc::new(FakeTransport::default());

    ingest(
        &repository,
        &transport,
        ContractIngestSettings {
            items_batch_size: 2,
            ..ContractIngestSettings::default()
        },
    )
    .run_pass(Utc::now(), &CancellationToken::new())
    .await
    .unwrap();

    // `pending` issues 1 newest, 5 oldest.
    let mut calls = transport.items_calls.lock().unwrap().clone();
    calls.sort_unstable();
    assert_eq!(calls, [1, 2]);
    assert_eq!(repository.state(5), ItemsState::Pending);
}

#[tokio::test]
async fn items_pushback_stops_dispatch_and_charges_no_contract() {
    let repository = Arc::new(FakeRepository::pending(&[1, 2, 3, 4, 5, 6]));
    let transport = Arc::new(FakeTransport::default());
    transport.items_answer(
        1,
        Err(EsiError::RateLimited {
            retry_after_seconds: Some(30),
        }),
    );

    let report = ingest(
        &repository,
        &transport,
        ContractIngestSettings {
            concurrency: 1,
            ..ContractIngestSettings::default()
        },
    )
    .run_pass(Utc::now(), &CancellationToken::new())
    .await
    .unwrap();

    assert!(report.paused.is_some());
    assert!(repository.0.lock().unwrap().failures.is_empty());
    assert_eq!(repository.state(1), ItemsState::Pending);
    // One at a time, newest first: nothing after the push back went out.
    assert_eq!(*transport.items_calls.lock().unwrap(), [1]);
}

#[tokio::test]
async fn never_more_items_calls_in_flight_than_permits() {
    let contract_ids: Vec<i64> = (1..=40).collect();
    let repository = Arc::new(FakeRepository::pending(&contract_ids));
    let transport = Arc::new(FakeTransport::default());

    ingest(
        &repository,
        &transport,
        ContractIngestSettings {
            concurrency: 3,
            ..ContractIngestSettings::default()
        },
    )
    .run_pass(Utc::now(), &CancellationToken::new())
    .await
    .unwrap();

    assert_eq!(transport.items_calls.lock().unwrap().len(), 40);
    assert_eq!(transport.peak.load(Ordering::SeqCst), 3);
}

#[tokio::test]
async fn a_cancelled_pass_dispatches_nothing() {
    let repository = Arc::new(FakeRepository::pending(&[1, 2]));
    let transport = Arc::new(FakeTransport::default());
    let cancel = CancellationToken::new();
    cancel.cancel();

    ingest(&repository, &transport, ContractIngestSettings::default())
        .run_pass(Utc::now(), &cancel)
        .await
        .unwrap();

    assert!(transport.items_calls.lock().unwrap().is_empty());
}
