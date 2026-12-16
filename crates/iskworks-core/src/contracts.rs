//! Contracts the workspace's characters are part of: ones they issued, ones
//! assigned to them, and couriers they accepted (the `contracts` character
//! source). ESI can't create, accept or change contracts, so these are
//! read-only copies.

use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde::Serialize;

/// ESI's contract `type`. A value ESI adds later reads as `Unknown` rather
/// than failing the sync.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ContractType {
    ItemExchange,
    Auction,
    Courier,
    /// Listed by ESI but unused in the game.
    Loan,
    Unknown,
}

impl ContractType {
    #[must_use]
    pub fn from_esi(value: &str) -> Self {
        match value {
            "item_exchange" => Self::ItemExchange,
            "auction" => Self::Auction,
            "courier" => Self::Courier,
            "loan" => Self::Loan,
            _ => Self::Unknown,
        }
    }

    #[must_use]
    pub fn as_db_str(self) -> &'static str {
        match self {
            Self::ItemExchange => "item_exchange",
            Self::Auction => "auction",
            Self::Courier => "courier",
            Self::Loan => "loan",
            Self::Unknown => "unknown",
        }
    }
}

/// ESI's contract `status`. Unknown values read as `Unknown`.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ContractStatus {
    Outstanding,
    InProgress,
    FinishedIssuer,
    FinishedContractor,
    Finished,
    Cancelled,
    Rejected,
    Failed,
    Deleted,
    Reversed,
    Unknown,
}

impl ContractStatus {
    #[must_use]
    pub fn from_esi(value: &str) -> Self {
        match value {
            "outstanding" => Self::Outstanding,
            "in_progress" => Self::InProgress,
            "finished_issuer" => Self::FinishedIssuer,
            "finished_contractor" => Self::FinishedContractor,
            "finished" => Self::Finished,
            "cancelled" => Self::Cancelled,
            "rejected" => Self::Rejected,
            "failed" => Self::Failed,
            "deleted" => Self::Deleted,
            "reversed" => Self::Reversed,
            _ => Self::Unknown,
        }
    }

    #[must_use]
    pub fn as_db_str(self) -> &'static str {
        match self {
            Self::Outstanding => "outstanding",
            Self::InProgress => "in_progress",
            Self::FinishedIssuer => "finished_issuer",
            Self::FinishedContractor => "finished_contractor",
            Self::Finished => "finished",
            Self::Cancelled => "cancelled",
            Self::Rejected => "rejected",
            Self::Failed => "failed",
            Self::Deleted => "deleted",
            Self::Reversed => "reversed",
            Self::Unknown => "unknown",
        }
    }

    /// Still open: waiting for someone, or a courier on its way.
    #[must_use]
    pub fn is_active(self) -> bool {
        matches!(self, Self::Outstanding | Self::InProgress)
    }
}

/// Who a contract is offered to.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ContractAvailability {
    Public,
    Personal,
    Corporation,
    Alliance,
    Unknown,
}

impl ContractAvailability {
    #[must_use]
    pub fn from_esi(value: &str) -> Self {
        match value {
            "public" => Self::Public,
            "personal" => Self::Personal,
            "corporation" => Self::Corporation,
            "alliance" => Self::Alliance,
            _ => Self::Unknown,
        }
    }

    #[must_use]
    pub fn as_db_str(self) -> &'static str {
        match self {
            Self::Public => "public",
            Self::Personal => "personal",
            Self::Corporation => "corporation",
            Self::Alliance => "alliance",
            Self::Unknown => "unknown",
        }
    }
}

/// One contract as a character sees it on `/characters/{id}/contracts/`.
/// `assignee_id` and `acceptor_id` can name a character, corporation or
/// alliance; `issuer_id` is always a character.
#[derive(Debug, Clone, Eq, PartialEq, Serialize)]
pub struct CharacterContract {
    pub contract_id: i64,
    pub contract_type: ContractType,
    pub status: ContractStatus,
    pub availability: ContractAvailability,
    pub for_corporation: bool,
    pub title: Option<String>,
    pub issuer_id: i64,
    pub issuer_corporation_id: i64,
    pub assignee_id: Option<i64>,
    pub acceptor_id: Option<i64>,
    pub date_issued: DateTime<Utc>,
    pub date_expired: DateTime<Utc>,
    pub date_accepted: Option<DateTime<Utc>>,
    pub date_completed: Option<DateTime<Utc>>,
    pub days_to_complete: Option<i32>,
    pub start_location_id: Option<i64>,
    pub end_location_id: Option<i64>,
    pub price: Option<Decimal>,
    pub buyout: Option<Decimal>,
    pub reward: Option<Decimal>,
    pub collateral: Option<Decimal>,
    pub volume: Option<Decimal>,
}

impl CharacterContract {
    /// Item exchanges and auctions have an item list worth fetching. ESI's
    /// public items endpoint answers couriers with a `400` that costs error
    /// budget; until the character endpoint is checked, couriers are skipped.
    #[must_use]
    pub fn has_fetchable_items(&self) -> bool {
        matches!(
            self.contract_type,
            ContractType::ItemExchange | ContractType::Auction
        )
    }
}

/// One line of a contract's items. `is_included = false` is an item the
/// issuer asks for in return. `raw_quantity` is `-1` for a singleton and
/// `-2` for a blueprint copy.
#[derive(Debug, Clone, Eq, PartialEq, Serialize)]
pub struct ContractItem {
    pub record_id: i64,
    pub type_id: i64,
    pub quantity: i64,
    pub raw_quantity: Option<i64>,
    pub is_singleton: bool,
    pub is_included: bool,
}

impl ContractItem {
    #[must_use]
    pub fn is_blueprint_copy(&self) -> bool {
        self.raw_quantity == Some(-2)
    }
}

/// One bid on an auction.
#[derive(Debug, Clone, Eq, PartialEq, Serialize)]
pub struct ContractBid {
    pub bid_id: i64,
    pub bidder_id: i64,
    pub amount: Decimal,
    pub date_bid: DateTime<Utc>,
}

/// The most item fetches one contract gets before it's left without items.
pub const MAX_CONTRACT_ITEM_ATTEMPTS: i32 = 5;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn esi_spellings_round_trip_and_unknowns_do_not_fail() {
        for value in ["item_exchange", "auction", "courier", "loan"] {
            assert_eq!(ContractType::from_esi(value).as_db_str(), value);
        }
        assert_eq!(ContractType::from_esi("barter"), ContractType::Unknown);
        for value in [
            "outstanding",
            "in_progress",
            "finished_issuer",
            "finished_contractor",
            "finished",
            "cancelled",
            "rejected",
            "failed",
            "deleted",
            "reversed",
        ] {
            assert_eq!(ContractStatus::from_esi(value).as_db_str(), value);
        }
        assert_eq!(ContractStatus::from_esi("paused"), ContractStatus::Unknown);
        for value in ["public", "personal", "corporation", "alliance"] {
            assert_eq!(ContractAvailability::from_esi(value).as_db_str(), value);
        }
    }

    #[test]
    fn only_outstanding_and_in_progress_are_active() {
        assert!(ContractStatus::Outstanding.is_active());
        assert!(ContractStatus::InProgress.is_active());
        assert!(!ContractStatus::Finished.is_active());
        assert!(!ContractStatus::Unknown.is_active());
    }

    #[test]
    fn raw_quantity_minus_two_is_a_blueprint_copy() {
        let item = ContractItem {
            record_id: 1,
            type_id: 1151,
            quantity: 1,
            raw_quantity: Some(-2),
            is_singleton: true,
            is_included: true,
        };
        assert!(item.is_blueprint_copy());
        assert!(!ContractItem {
            raw_quantity: Some(-1),
            ..item
        }
        .is_blueprint_copy());
    }
}
