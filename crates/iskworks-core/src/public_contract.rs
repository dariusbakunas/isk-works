//! Public contracts: every outstanding public contract in a region someone
//! searched, copied from ESI so the app can search them (ESI has no contract
//! search). Shared app-wide, like public market books: a region is covered
//! while any workspace searches it.

use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};
use rust_decimal::Decimal;
use serde::Serialize;

use crate::contracts::ContractType;
use crate::{RetryPolicy, StoreError};

mod search;

pub use search::{
    BlueprintFilter, BlueprintKind, ContractSearch, PublicContractSearchRepository, SearchCursor,
    SearchHit, SearchSort, StoredPublicContract, TypeMatch, MAX_NEAR_JUMPS, SEARCH_PAGE_SIZE,
};

/// A region nobody has searched for this long goes dormant: no list
/// refresh, no items fetches.
pub const REGION_DORMANT_AFTER: Duration = Duration::days(7);
/// A dormant region's contracts are deleted this long after its last search.
pub const DORMANT_REGION_RETENTION: Duration = Duration::days(30);
/// A gone contract is deleted this long after it went (spec Q5).
pub const GONE_CONTRACT_RETENTION: Duration = Duration::days(7);
/// Consecutive complete list reads that must miss a contract before it is
/// gone. One miss proves nothing: contracts shift between pages while the
/// pages are read.
pub const GONE_AFTER_MISSES: i32 = 2;
/// How often a covered region's list is read, matching ESI's cache.
pub const LIST_REFRESH_INTERVAL: Duration = Duration::minutes(30);
/// Failed items fetches one contract gets before it is left `failed`.
pub const MAX_ITEMS_ATTEMPTS: i32 = 5;
/// The wait between failed items fetches: 5, 10, 20... minutes, up to 6 h.
pub const ITEMS_RETRY: RetryPolicy = RetryPolicy::CHARACTER_SOURCE;
/// The wait after a failed list read: 1, 2, 4... minutes, up to 6 h.
pub const LIST_RETRY: RetryPolicy = RetryPolicy::ESI_EVIDENCE;

/// One outstanding public contract as listed. Couriers carry route fields;
/// item exchanges and auctions carry prices.
#[derive(Debug, Clone, Eq, PartialEq, Serialize)]
pub struct PublicContract {
    pub contract_id: i64,
    pub region_id: i64,
    pub contract_type: ContractType,
    pub issuer_id: i64,
    pub issuer_corporation_id: i64,
    pub for_corporation: bool,
    pub title: Option<String>,
    pub date_issued: DateTime<Utc>,
    pub date_expired: DateTime<Utc>,
    pub days_to_complete: Option<i32>,
    pub start_location_id: Option<i64>,
    pub end_location_id: Option<i64>,
    pub price: Option<Decimal>,
    pub buyout: Option<Decimal>,
    pub reward: Option<Decimal>,
    pub collateral: Option<Decimal>,
    pub volume: Option<Decimal>,
}

impl PublicContract {
    /// Item exchanges and auctions have items. ESI answers a courier's items
    /// with a `400` that costs error budget, so couriers are never queued.
    #[must_use]
    pub fn has_items(&self) -> bool {
        matches!(
            self.contract_type,
            ContractType::ItemExchange | ContractType::Auction
        )
    }

    /// The state a newly seen contract's items start in.
    #[must_use]
    pub fn initial_items_state(&self) -> ItemsState {
        if self.has_items() {
            ItemsState::Pending
        } else {
            ItemsState::NotApplicable
        }
    }
}

/// A blueprint line's attributes. `runs` is `None` for an original.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemBlueprint {
    pub copy: bool,
    pub material_efficiency: i32,
    pub time_efficiency: i32,
    pub runs: Option<i32>,
}

impl ItemBlueprint {
    /// From ESI's optional fields: a line is a blueprint when any of them is
    /// present. ESI sends `is_blueprint_copy` only for copies and `runs = -1`
    /// for an original.
    #[must_use]
    pub fn from_esi(
        is_blueprint_copy: Option<bool>,
        material_efficiency: Option<i32>,
        time_efficiency: Option<i32>,
        runs: Option<i32>,
    ) -> Option<Self> {
        if is_blueprint_copy.is_none()
            && material_efficiency.is_none()
            && time_efficiency.is_none()
            && runs.is_none()
        {
            return None;
        }
        let runs = runs.filter(|runs| *runs >= 0);
        Some(Self {
            copy: is_blueprint_copy.unwrap_or(runs.is_some()),
            material_efficiency: material_efficiency.unwrap_or(0),
            time_efficiency: time_efficiency.unwrap_or(0),
            runs,
        })
    }
}

/// One item line of a public contract. `is_included = false` is an item the
/// issuer asks for in return.
#[derive(Debug, Clone, Eq, PartialEq, Serialize)]
pub struct PublicContractItem {
    pub record_id: i64,
    pub type_id: i64,
    pub quantity: i64,
    pub is_included: bool,
    pub blueprint: Option<ItemBlueprint>,
}

/// Where a contract's items stand.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemsState {
    Pending,
    Fetched,
    /// ESI answered `204`: the contract was taken, cancelled or deleted.
    Gone,
    /// Gave up after [`MAX_ITEMS_ATTEMPTS`] failures.
    Failed,
    /// A courier (or anything else without items).
    NotApplicable,
}

impl ItemsState {
    #[must_use]
    pub fn as_db_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Fetched => "fetched",
            Self::Gone => "gone",
            Self::Failed => "failed",
            Self::NotApplicable => "not_applicable",
        }
    }

    #[must_use]
    pub fn from_db_str(value: &str) -> Option<Self> {
        Some(match value {
            "pending" => Self::Pending,
            "fetched" => Self::Fetched,
            "gone" => Self::Gone,
            "failed" => Self::Failed,
            "not_applicable" => Self::NotApplicable,
            _ => return None,
        })
    }
}

/// A contract that offers one type and asks for nothing: what "price per
/// unit" and the exact-type search need.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize)]
pub struct SingleType {
    pub type_id: i64,
    pub quantity: i64,
}

/// The single type a contract offers, if it offers exactly one and asks for
/// nothing. Stacks of one type add up, but blueprint stacks must also share
/// their attributes: two copies with different runs aren't one product.
#[must_use]
pub fn derive_single_type(items: &[PublicContractItem]) -> Option<SingleType> {
    let first = items.first()?;
    if items.iter().any(|item| !item.is_included) {
        return None;
    }
    if items
        .iter()
        .any(|item| item.type_id != first.type_id || item.blueprint != first.blueprint)
    {
        return None;
    }
    Some(SingleType {
        type_id: first.type_id,
        quantity: items.iter().map(|item| item.quantity).sum(),
    })
}

/// A worker's claim on one region's list refresh. Completing or failing it
/// does nothing once the lease has passed to another claim.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct RegionClaim {
    pub region_id: i64,
    pub claimed_at: DateTime<Utc>,
}

/// What one complete list read changed.
#[derive(Debug, Clone, Copy, Default, Eq, PartialEq)]
pub struct ListRunOutcome {
    /// Contracts marked gone by this run.
    pub gone: u64,
    /// Contracts covered in the region after it.
    pub contracts: i64,
    /// Of those, contracts whose items are still to fetch.
    pub items_pending: i64,
}

/// A region someone searched within [`REGION_DORMANT_AFTER`], with live
/// counts: what the items pass works through and what the page shows.
#[derive(Debug, Clone, Eq, PartialEq, Serialize)]
pub struct CoveredRegion {
    pub region_id: i64,
    /// The last list read that got every page; `None` before the first.
    pub listed_at: Option<DateTime<Utc>>,
    /// Contracts not gone.
    pub contracts: i64,
    /// Of those, contracts whose items are still to fetch.
    pub items_pending: i64,
}

/// Rows the retention sweep deleted.
#[derive(Debug, Clone, Copy, Default, Eq, PartialEq)]
pub struct PruneOutcome {
    pub gone_contracts: u64,
    pub dormant_contracts: u64,
}

/// Storage for public contracts. Every method is app-wide; no workspace.
#[async_trait]
pub trait PublicContractRepository: Send + Sync {
    /// Covers `region_id`, or keeps it covered: bumps `last_needed_at`.
    async fn register_region_demand(
        &self,
        region_id: i64,
        now: DateTime<Utc>,
    ) -> Result<(), StoreError>;

    /// Claims up to `limit` regions whose list read is due and that someone
    /// searched within [`REGION_DORMANT_AFTER`], leasing each until
    /// `lease_until`.
    async fn claim_due_regions(
        &self,
        now: DateTime<Utc>,
        lease_until: DateTime<Utc>,
        limit: i64,
    ) -> Result<Vec<RegionClaim>, StoreError>;

    /// Stores one list page: upserts each contract, marks it seen at `now`
    /// and resets its misses. New contracts start in
    /// [`PublicContract::initial_items_state`].
    async fn store_list_page(
        &self,
        contracts: &[PublicContract],
        now: DateTime<Utc>,
    ) -> Result<(), StoreError>;

    /// Finishes a run that read every page. Contracts not in `seen` whose
    /// `date_expired` has passed are gone at once; others count a miss and
    /// go at [`GONE_AFTER_MISSES`]. Returns `None` if the claim was lost.
    async fn complete_list_run(
        &self,
        claim: RegionClaim,
        seen: &[i64],
        page_count: i32,
        next_refresh_at: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> Result<Option<ListRunOutcome>, StoreError>;

    /// Ends a run that couldn't read every page: what was stored stays,
    /// nothing is marked gone, and the region backs off by [`LIST_RETRY`],
    /// not before `not_before` (a wait ESI asked for). Returns whether the
    /// claim was still held.
    async fn fail_list_run(
        &self,
        claim: RegionClaim,
        error: &str,
        not_before: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> Result<bool, StoreError>;

    /// Every region that isn't dormant, by region ID.
    async fn covered_regions(&self, now: DateTime<Utc>) -> Result<Vec<CoveredRegion>, StoreError>;

    /// Up to `limit` contracts in the region whose items are due, newest
    /// first. Couriers are never returned.
    async fn due_items(
        &self,
        region_id: i64,
        now: DateTime<Utc>,
        limit: i64,
    ) -> Result<Vec<i64>, StoreError>;

    /// Stores a contract's items (replacing any) with its single type, and
    /// marks them fetched.
    async fn store_items(
        &self,
        contract_id: i64,
        items: &[PublicContractItem],
        now: DateTime<Utc>,
    ) -> Result<(), StoreError>;

    /// ESI answered `204`: the contract is gone.
    async fn mark_items_gone(&self, contract_id: i64, now: DateTime<Utc>)
        -> Result<(), StoreError>;

    /// ESI answered `400`: never ask for this contract's items again.
    async fn mark_items_not_applicable(
        &self,
        contract_id: i64,
        now: DateTime<Utc>,
    ) -> Result<(), StoreError>;

    /// A failed fetch: backs off by [`ITEMS_RETRY`], and after
    /// [`MAX_ITEMS_ATTEMPTS`] leaves the contract `failed`.
    async fn record_items_failure(
        &self,
        contract_id: i64,
        now: DateTime<Utc>,
    ) -> Result<(), StoreError>;

    /// Deletes contracts gone for [`GONE_CONTRACT_RETENTION`] and the
    /// contracts of regions dormant for [`DORMANT_REGION_RETENTION`].
    async fn prune(&self, now: DateTime<Utc>) -> Result<PruneOutcome, StoreError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(record_id: i64, type_id: i64, quantity: i64) -> PublicContractItem {
        PublicContractItem {
            record_id,
            type_id,
            quantity,
            is_included: true,
            blueprint: None,
        }
    }

    fn copy(runs: i32) -> Option<ItemBlueprint> {
        Some(ItemBlueprint {
            copy: true,
            material_efficiency: 10,
            time_efficiency: 20,
            runs: Some(runs),
        })
    }

    #[test]
    fn stacks_of_one_type_are_a_single_type() {
        assert_eq!(
            derive_single_type(&[item(1, 34, 1_000), item(2, 34, 500)]),
            Some(SingleType {
                type_id: 34,
                quantity: 1_500
            })
        );
    }

    #[test]
    fn a_swap_or_a_mix_is_not_a_single_type() {
        let wanted = PublicContractItem {
            is_included: false,
            ..item(2, 626, 1)
        };
        assert_eq!(derive_single_type(&[item(1, 17_843, 1), wanted]), None);
        assert_eq!(derive_single_type(&[item(1, 34, 1), item(2, 35, 1)]), None);
        assert_eq!(derive_single_type(&[]), None);
    }

    #[test]
    fn blueprint_stacks_must_share_their_attributes() {
        let same = [
            PublicContractItem {
                blueprint: copy(5),
                ..item(1, 12_006, 1)
            },
            PublicContractItem {
                blueprint: copy(5),
                ..item(2, 12_006, 1)
            },
        ];
        assert_eq!(
            derive_single_type(&same),
            Some(SingleType {
                type_id: 12_006,
                quantity: 2
            })
        );
        let mixed = [
            PublicContractItem {
                blueprint: copy(5),
                ..item(1, 12_006, 1)
            },
            PublicContractItem {
                blueprint: copy(1),
                ..item(2, 12_006, 1)
            },
        ];
        assert_eq!(derive_single_type(&mixed), None);
    }

    #[test]
    fn blueprint_attributes_come_from_esi_s_optional_fields() {
        assert_eq!(ItemBlueprint::from_esi(None, None, None, None), None);
        assert_eq!(
            ItemBlueprint::from_esi(Some(true), Some(10), Some(20), Some(5)),
            copy(5)
        );
        assert_eq!(
            ItemBlueprint::from_esi(None, Some(10), Some(20), Some(-1)),
            Some(ItemBlueprint {
                copy: false,
                material_efficiency: 10,
                time_efficiency: 20,
                runs: None
            })
        );
    }

    #[test]
    fn couriers_start_without_items_to_fetch() {
        let contract = |contract_type| PublicContract {
            contract_id: 1,
            region_id: 10_000_002,
            contract_type,
            issuer_id: 1,
            issuer_corporation_id: 1,
            for_corporation: false,
            title: None,
            date_issued: Utc::now(),
            date_expired: Utc::now(),
            days_to_complete: None,
            start_location_id: None,
            end_location_id: None,
            price: None,
            buyout: None,
            reward: None,
            collateral: None,
            volume: None,
        };
        assert_eq!(
            contract(ContractType::Courier).initial_items_state(),
            ItemsState::NotApplicable
        );
        assert_eq!(
            contract(ContractType::Auction).initial_items_state(),
            ItemsState::Pending
        );
        assert_eq!(
            contract(ContractType::Unknown).initial_items_state(),
            ItemsState::NotApplicable
        );
    }

    #[test]
    fn items_states_round_trip_through_the_database_spelling() {
        for state in [
            ItemsState::Pending,
            ItemsState::Fetched,
            ItemsState::Gone,
            ItemsState::Failed,
            ItemsState::NotApplicable,
        ] {
            assert_eq!(ItemsState::from_db_str(state.as_db_str()), Some(state));
        }
    }
}
