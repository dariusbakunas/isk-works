//! Searching the copied public contracts (spec §5): one set-based query per
//! page, keyset-paged, valued by ESI's `average_price`.

use std::fmt;
use std::str::FromStr;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde::Serialize;

use super::{ItemBlueprint, ItemsState, PublicContract, PublicContractItem};
use crate::contracts::ContractType;
use crate::StoreError;

/// Rows per page.
pub const SEARCH_PAGE_SIZE: i64 = 50;
/// The furthest a near-system search reaches.
pub const MAX_NEAR_JUMPS: u8 = 20;

/// How a type filter matches a contract's offered items.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Default)]
pub enum TypeMatch {
    /// The contract offers only one of the types and asks for nothing.
    #[default]
    Exact,
    /// One of the types is among the offered items.
    Contains,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Default)]
pub enum BlueprintKind {
    #[default]
    Any,
    Copy,
    Original,
}

/// Applies to the matching offered item; with no type filter, to any
/// offered blueprint.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Default)]
pub struct BlueprintFilter {
    pub kind: BlueprintKind,
    pub min_material_efficiency: Option<i32>,
    pub min_time_efficiency: Option<i32>,
    /// Copies only: originals have unlimited runs and always pass.
    pub min_runs: Option<i32>,
}

/// Sort orders. Each sorts its natural way: cheapest, best deal, newest,
/// soonest to expire. Couriers sort `Price` by reward, highest first.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
pub enum SearchSort {
    Price,
    /// Single-type contracts first; the rest have no per-unit price.
    PricePerUnit,
    /// Cheapest against the estimate first; unvalued contracts last.
    VsMarket,
    Issued,
    Expires,
}

impl SearchSort {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Price => "price",
            Self::PricePerUnit => "pricePerUnit",
            Self::VsMarket => "vsMarket",
            Self::Issued => "issued",
            Self::Expires => "expires",
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        [
            Self::Price,
            Self::PricePerUnit,
            Self::VsMarket,
            Self::Issued,
            Self::Expires,
        ]
        .into_iter()
        .find(|sort| sort.as_str() == value)
    }
}

/// Where the next page starts: just after the last row's sort key, which
/// the query computes the same way (missing keys sort last).
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct SearchCursor {
    pub sort: SearchSort,
    pub key: Option<Decimal>,
    pub contract_id: i64,
}

impl fmt::Display for SearchCursor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let key = self.key.map(|key| key.normalize().to_string());
        write!(
            f,
            "{}~{}~{}",
            self.sort.as_str(),
            key.as_deref().unwrap_or("-"),
            self.contract_id
        )
    }
}

impl FromStr for SearchCursor {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, ()> {
        let mut parts = value.split('~');
        let (Some(sort), Some(key), Some(id), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(());
        };
        Ok(Self {
            sort: SearchSort::parse(sort).ok_or(())?,
            key: match key {
                "-" => None,
                key => Some(key.parse().map_err(|_| ())?),
            },
            contract_id: id.parse().map_err(|_| ())?,
        })
    }
}

/// One page's query, with everything expanded to IDs: groups and market
/// groups to `type_ids`, a near system to `system_ids`.
#[derive(Debug, Clone, PartialEq)]
pub struct ContractSearch {
    pub region_ids: Vec<i64>,
    pub contract_type: ContractType,
    pub type_ids: Option<Vec<i64>>,
    pub type_match: TypeMatch,
    pub blueprint: Option<BlueprintFilter>,
    /// Price for item exchanges and auctions, reward for couriers.
    pub min_price: Option<Decimal>,
    pub max_price: Option<Decimal>,
    /// Hides contracts that ask for items in return.
    pub exclude_wanted: bool,
    pub location_id: Option<i64>,
    /// Start systems a contract may be in.
    pub system_ids: Option<Vec<i64>>,
    pub sort: SearchSort,
    pub after: Option<SearchCursor>,
    pub limit: i64,
}

/// One matching contract with what its row shows, computed in the query.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SearchHit {
    pub contract: PublicContract,
    pub start_system_id: Option<i64>,
    pub single_type_id: Option<i64>,
    pub offered_quantity: Option<i64>,
    /// The offered item with the lowest record ID.
    pub first_offered_type_id: Option<i64>,
    /// Its blueprint attributes, when it is one.
    pub first_offered_blueprint: Option<ItemBlueprint>,
    pub offered_lines: i64,
    pub wanted_lines: i64,
    /// Σ offered `quantity × average_price` minus the asked-for sum, over
    /// priced types. `None` when a blueprint copy is offered or no type is
    /// priced.
    pub estimated_value: Option<Decimal>,
    pub offers_blueprint_copy: bool,
    /// Types without an `average_price`, offered or asked for.
    pub unpriced_type_ids: Vec<i64>,
    /// This row's sort key, for the next page's cursor.
    pub sort_key: Option<Decimal>,
}

/// One stored contract, live or gone.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StoredPublicContract {
    pub contract: PublicContract,
    pub start_system_id: Option<i64>,
    pub items_state: ItemsState,
    pub gone_at: Option<DateTime<Utc>>,
}

/// Reads for search, beside the ingest's [`super::PublicContractRepository`].
#[async_trait]
pub trait PublicContractSearchRepository: Send + Sync {
    /// Live, unexpired contracts matching `search`, in its sort, after its
    /// cursor. Item exchanges and auctions only once their items are
    /// fetched.
    async fn search(
        &self,
        search: &ContractSearch,
        now: DateTime<Utc>,
    ) -> Result<Vec<SearchHit>, StoreError>;

    /// `None` once a contract is pruned, or was never seen.
    async fn contract(&self, contract_id: i64) -> Result<Option<StoredPublicContract>, StoreError>;

    /// A contract's items by record ID.
    async fn contract_items(&self, contract_id: i64)
        -> Result<Vec<PublicContractItem>, StoreError>;

    /// The newest `average_price` of each type that has one.
    async fn average_prices(
        &self,
        type_ids: &[i64],
    ) -> Result<std::collections::HashMap<i64, Decimal>, StoreError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursors_round_trip_and_reject_junk() {
        for cursor in [
            SearchCursor {
                sort: SearchSort::VsMarket,
                key: Some(Decimal::new(-1234, 4)),
                contract_id: 239_185_769,
            },
            SearchCursor {
                sort: SearchSort::PricePerUnit,
                key: None,
                contract_id: 1,
            },
        ] {
            assert_eq!(cursor.to_string().parse::<SearchCursor>(), Ok(cursor));
        }
        assert_eq!(
            SearchCursor {
                sort: SearchSort::Price,
                key: Some(Decimal::new(15_000_000_000, 4)),
                contract_id: 7
            }
            .to_string(),
            "price~1500000~7"
        );
        for junk in ["", "price~1~", "nope~1~2", "price~x~2", "price~1~2~3"] {
            assert!(junk.parse::<SearchCursor>().is_err(), "{junk}");
        }
    }
}
