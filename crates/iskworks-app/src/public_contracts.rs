//! Public contract ingest: keeps a copy of every outstanding public contract
//! in each covered region, and fetches each contract's items once. ESI has
//! no contract search, so search reads this copy. App-wide, like public
//! market books. See spec `2026-12-16-public-contract-search-design.md` §4.

use std::collections::HashSet;
use std::sync::Arc;

use chrono::{DateTime, Duration, Utc};
use iskworks_core::contracts::ContractType;
use iskworks_core::public_contract::{
    CoveredRegion, ItemBlueprint, ListRunOutcome, PublicContract, PublicContractItem,
    PublicContractRepository, RegionClaim, LIST_REFRESH_INTERVAL,
};
use iskworks_esi::{
    EsiError, EsiTransport, PublicContractItemObservation, PublicContractItems,
    PublicContractObservation,
};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;

mod bids;
mod detail;
mod search;

pub use detail::{PublicContractBid, PublicContractDetail, PublicContractItemLine};

pub use search::{
    OfferedSummary, PublicContractRow, PublicContractSearchPage, PublicContractsError,
    PublicContractsService, PublicCourier, RegionCoverage, SearchRequest,
};

#[cfg(test)]
mod tests;

/// A runaway guard on list pages: The Forge has about 33.
const MAX_LIST_PAGES: u32 = 100;
/// A runaway guard on one contract's item pages; every sample had one.
const MAX_ITEM_PAGES: u32 = 10;
/// Regions whose list read one pass claims at most.
const REGIONS_PER_PASS: i64 = 10;

/// How a pass is paced: requests in flight at once, items calls per region
/// per pass, and how long a list read's claim lasts.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct ContractIngestSettings {
    pub concurrency: usize,
    pub items_batch_size: i64,
    pub lease: Duration,
}

impl Default for ContractIngestSettings {
    fn default() -> Self {
        Self {
            concurrency: 4,
            items_batch_size: 500,
            lease: Duration::minutes(10),
        }
    }
}

/// How one region's list read ended.
#[derive(Debug, Clone, Eq, PartialEq)]
pub enum ListRunReport {
    Completed(ListRunOutcome),
    Failed(String),
    /// The lease passed to another claim before the run finished.
    ClaimLost,
}

/// What one pass did, for logs and metrics.
#[derive(Debug, Clone, Default, Eq, PartialEq)]
pub struct ContractPassReport {
    pub lists: Vec<(i64, ListRunReport)>,
    pub items_fetched: u64,
    pub items_gone: u64,
    pub items_not_applicable: u64,
    pub items_failed: u64,
    /// ESI pushed back (error limit, rate limit, downtime): the pass stopped
    /// dispatching and nothing was charged to the contracts involved.
    pub paused: Option<String>,
    /// Every covered region after the pass.
    pub regions: Vec<CoveredRegion>,
}

#[derive(Clone)]
pub struct PublicContractIngest {
    repository: Arc<dyn PublicContractRepository>,
    transport: Arc<dyn EsiTransport>,
    settings: ContractIngestSettings,
    /// Our share of ESI requests, separate from market and character sync.
    permits: Arc<Semaphore>,
}

/// An ESI answer that is about ESI, not about this contract: stop the pass
/// and charge nothing to the contract.
fn backpressure(error: &EsiError) -> bool {
    matches!(
        error,
        EsiError::RateLimited { .. }
            | EsiError::EsiErrorLimit { .. }
            | EsiError::ServerDowntime { .. }
    )
}

/// The earliest a region may be read again after `error`: when ESI named a
/// wait, not before it.
fn not_before(error: &EsiError, now: DateTime<Utc>) -> DateTime<Utc> {
    let seconds = match error {
        EsiError::RateLimited {
            retry_after_seconds,
        }
        | EsiError::ServerDowntime {
            retry_after_seconds,
        } => *retry_after_seconds,
        EsiError::EsiErrorLimit { reset_seconds } => *reset_seconds,
        _ => None,
    };
    now + Duration::seconds(seconds.unwrap_or(0).try_into().unwrap_or(i64::MAX / 1_000))
}

fn contract_from_esi(region_id: i64, observed: PublicContractObservation) -> PublicContract {
    PublicContract {
        contract_id: observed.contract_id,
        region_id,
        contract_type: ContractType::from_esi(&observed.contract_type),
        issuer_id: observed.issuer_id,
        issuer_corporation_id: observed.issuer_corporation_id,
        for_corporation: observed.for_corporation,
        title: observed.title,
        date_issued: observed.date_issued,
        date_expired: observed.date_expired,
        days_to_complete: observed.days_to_complete,
        start_location_id: observed.start_location_id,
        end_location_id: observed.end_location_id,
        price: observed.price,
        buyout: observed.buyout,
        reward: observed.reward,
        collateral: observed.collateral,
        volume: observed.volume,
    }
}

fn item_from_esi(observed: PublicContractItemObservation) -> PublicContractItem {
    PublicContractItem {
        record_id: observed.record_id,
        type_id: observed.type_id,
        quantity: observed.quantity,
        is_included: observed.is_included,
        blueprint: ItemBlueprint::from_esi(
            observed.is_blueprint_copy,
            observed.material_efficiency,
            observed.time_efficiency,
            observed.runs,
        ),
    }
}

/// How one contract's items fetch ended.
enum ItemsResult {
    Fetched(Vec<PublicContractItem>),
    Gone,
    NotItemContract,
    Failed(EsiError),
}

impl PublicContractIngest {
    #[must_use]
    pub fn new(
        repository: Arc<dyn PublicContractRepository>,
        transport: Arc<dyn EsiTransport>,
        settings: ContractIngestSettings,
    ) -> Self {
        Self {
            repository,
            transport,
            permits: Arc::new(Semaphore::new(settings.concurrency.max(1))),
            settings,
        }
    }

    /// One pass: read every due region's list, then fetch due items region
    /// by region (at most `items_batch_size` each, so one region's first
    /// fill can't hold up another's list). Stops early on cancellation or
    /// when ESI pushes back.
    pub async fn run_pass(
        &self,
        now: DateTime<Utc>,
        cancel: &CancellationToken,
    ) -> Result<ContractPassReport, String> {
        let mut report = ContractPassReport::default();
        let claims = self
            .repository
            .claim_due_regions(now, now + self.settings.lease, REGIONS_PER_PASS)
            .await
            .map_err(|error| error.to_string())?;
        for claim in claims {
            if cancel.is_cancelled() {
                break;
            }
            let (result, paused) = self.refresh_region(claim, cancel).await?;
            report.lists.push((claim.region_id, result));
            if paused.is_some() {
                report.paused = paused;
                break;
            }
        }
        if report.paused.is_none() {
            let regions = self
                .repository
                .covered_regions(now)
                .await
                .map_err(|error| error.to_string())?;
            for region in regions {
                if cancel.is_cancelled() || report.paused.is_some() {
                    break;
                }
                self.fetch_items(region.region_id, Utc::now(), cancel, &mut report)
                    .await?;
            }
        }
        report.regions = self
            .repository
            .covered_regions(Utc::now())
            .await
            .map_err(|error| error.to_string())?;
        Ok(report)
    }

    /// Reads every page of one region's list. Only a run that got every page
    /// completes (and may mark contracts gone); any failure keeps what was
    /// stored and backs the region off. Returns the backpressure message if
    /// ESI pushed back.
    async fn refresh_region(
        &self,
        claim: RegionClaim,
        cancel: &CancellationToken,
    ) -> Result<(ListRunReport, Option<String>), String> {
        let region_id = claim.region_id;
        let first = {
            let _permit = self
                .permits
                .acquire()
                .await
                .map_err(|error| error.to_string())?;
            self.transport.public_contracts(region_id, 1).await
        };
        let first = match first {
            Ok(page) => page,
            Err(error) => return self.fail_region(claim, 1, error).await,
        };
        let pages = first.metadata.pages.unwrap_or(1).clamp(1, MAX_LIST_PAGES);
        let expires = first
            .metadata
            .expires
            .as_deref()
            .and_then(|value| DateTime::parse_from_rfc2822(value).ok())
            .map(|value| value.with_timezone(&Utc));
        let mut seen = HashSet::new();
        self.store_page(region_id, first.records, &mut seen).await?;

        let mut tasks = JoinSet::new();
        for page in 2..=pages {
            let transport = Arc::clone(&self.transport);
            let permits = Arc::clone(&self.permits);
            let cancel = cancel.clone();
            tasks.spawn(async move {
                let _permit = tokio::select! {
                    biased;
                    () = cancel.cancelled() => return (page, None),
                    permit = permits.acquire_owned() => permit.ok(),
                };
                (
                    page,
                    Some(transport.public_contracts(region_id, page).await),
                )
            });
        }
        let mut failure: Option<(u32, EsiError)> = None;
        while let Some(joined) = tasks.join_next().await {
            let (page, result) = match joined {
                Ok(done) => done,
                // Aborted after another page failed.
                Err(error) if error.is_cancelled() => continue,
                Err(error) => return Err(error.to_string()),
            };
            match result {
                // Pages that land after a failure are kept too: upserts are
                // harmless, and only marking gone needs a complete run.
                Some(Ok(response)) => {
                    self.store_page(region_id, response.records, &mut seen)
                        .await?;
                }
                Some(Err(error)) => {
                    if failure.is_none() {
                        // One page lost makes the run incomplete: stop the rest.
                        tasks.abort_all();
                        failure = Some((page, error));
                    }
                }
                None => {
                    if failure.is_none() {
                        failure = Some((page, EsiError::TemporaryFailure));
                    }
                }
            }
        }
        if cancel.is_cancelled() && failure.is_none() {
            failure = Some((0, EsiError::TemporaryFailure));
        }
        if let Some((page, error)) = failure {
            return self.fail_region(claim, page, error).await;
        }

        let now = Utc::now();
        let next = expires.map_or(now + LIST_REFRESH_INTERVAL, |expires| {
            expires.max(now + LIST_REFRESH_INTERVAL)
        });
        let seen: Vec<i64> = seen.into_iter().collect();
        let outcome = self
            .repository
            .complete_list_run(
                claim,
                &seen,
                i32::try_from(pages).unwrap_or(i32::MAX),
                next,
                now,
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok((
            outcome.map_or(ListRunReport::ClaimLost, ListRunReport::Completed),
            None,
        ))
    }

    async fn store_page(
        &self,
        region_id: i64,
        records: Vec<PublicContractObservation>,
        seen: &mut HashSet<i64>,
    ) -> Result<(), String> {
        let contracts: Vec<PublicContract> = records
            .into_iter()
            .map(|observed| contract_from_esi(region_id, observed))
            .filter(|contract| contract.contract_type != ContractType::Loan)
            .collect();
        seen.extend(contracts.iter().map(|contract| contract.contract_id));
        self.repository
            .store_list_page(&contracts, Utc::now())
            .await
            .map_err(|error| error.to_string())
    }

    async fn fail_region(
        &self,
        claim: RegionClaim,
        page: u32,
        error: EsiError,
    ) -> Result<(ListRunReport, Option<String>), String> {
        let now = Utc::now();
        let message = if page == 0 {
            "cancelled".to_string()
        } else {
            format!("page {page}: {error}")
        };
        let held = self
            .repository
            .fail_list_run(claim, &message, not_before(&error, now), now)
            .await
            .map_err(|error| error.to_string())?;
        let paused = backpressure(&error).then(|| error.to_string());
        let report = if held {
            ListRunReport::Failed(message)
        } else {
            ListRunReport::ClaimLost
        };
        Ok((report, paused))
    }

    /// Fetches up to `items_batch_size` due contracts' items in one region,
    /// newest first, at most `concurrency` at a time.
    async fn fetch_items(
        &self,
        region_id: i64,
        now: DateTime<Utc>,
        cancel: &CancellationToken,
        report: &mut ContractPassReport,
    ) -> Result<(), String> {
        let due = self
            .repository
            .due_items(region_id, now, self.settings.items_batch_size)
            .await
            .map_err(|error| error.to_string())?;
        let stop = CancellationToken::new();
        let mut tasks = JoinSet::new();
        for contract_id in due {
            let transport = Arc::clone(&self.transport);
            let permits = Arc::clone(&self.permits);
            let cancel = cancel.clone();
            let stop = stop.clone();
            tasks.spawn(async move {
                let _permit = tokio::select! {
                    biased;
                    () = cancel.cancelled() => return (contract_id, None),
                    () = stop.cancelled() => return (contract_id, None),
                    permit = permits.acquire_owned() => permit.ok(),
                };
                if stop.is_cancelled() {
                    return (contract_id, None);
                }
                let result = fetch_contract_items(&*transport, contract_id).await;
                // Stop the queue before this permit frees, so no waiting
                // task slips out after ESI pushed back.
                if matches!(&result, ItemsResult::Failed(error) if backpressure(error)) {
                    stop.cancel();
                }
                (contract_id, Some(result))
            });
        }
        while let Some(joined) = tasks.join_next().await {
            let (contract_id, result) = joined.map_err(|error| error.to_string())?;
            let Some(result) = result else { continue };
            let now = Utc::now();
            let stored = match result {
                ItemsResult::Fetched(items) => {
                    report.items_fetched += 1;
                    self.repository.store_items(contract_id, &items, now).await
                }
                ItemsResult::Gone => {
                    report.items_gone += 1;
                    self.repository.mark_items_gone(contract_id, now).await
                }
                ItemsResult::NotItemContract => {
                    report.items_not_applicable += 1;
                    tracing::warn!(
                        contract_id,
                        "public contract items answered 400; never asking again"
                    );
                    self.repository
                        .mark_items_not_applicable(contract_id, now)
                        .await
                }
                ItemsResult::Failed(error) if backpressure(&error) => {
                    // About ESI, not this contract: stop, and charge nothing.
                    if report.paused.is_none() {
                        report.paused = Some(error.to_string());
                    }
                    stop.cancel();
                    Ok(())
                }
                ItemsResult::Failed(error) => {
                    report.items_failed += 1;
                    tracing::debug!(contract_id, %error, "public contract items failed");
                    self.repository.record_items_failure(contract_id, now).await
                }
            };
            stored.map_err(|error| error.to_string())?;
        }
        Ok(())
    }
}

/// Every page of one contract's items.
async fn fetch_contract_items(transport: &dyn EsiTransport, contract_id: i64) -> ItemsResult {
    let mut items = Vec::new();
    let mut page = 1;
    loop {
        match transport.public_contract_items(contract_id, page).await {
            Ok(PublicContractItems::Items(response)) => {
                let pages = response.metadata.pages.unwrap_or(1).min(MAX_ITEM_PAGES);
                items.extend(response.records.into_iter().map(item_from_esi));
                if page >= pages {
                    return ItemsResult::Fetched(items);
                }
                page += 1;
            }
            Ok(PublicContractItems::Gone) => return ItemsResult::Gone,
            Ok(PublicContractItems::NotItemContract) => return ItemsResult::NotItemContract,
            Err(error) => return ItemsResult::Failed(error),
        }
    }
}
