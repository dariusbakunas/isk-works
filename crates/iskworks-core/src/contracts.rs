//! Contracts the workspace's characters are part of: ones they issued, ones
//! assigned to them, and couriers they accepted (the `contracts` character
//! source). ESI can't create, accept or change contracts, so these are
//! read-only copies.

use std::collections::HashMap;

use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};
use rust_decimal::Decimal;
use serde::Serialize;

use crate::{ConnectedCharacterId, StoreError, WorkspaceId};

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

/// One connection's stored copy of a contract.
#[derive(Debug, Clone, Eq, PartialEq)]
pub struct StoredContract {
    pub connection_id: ConnectedCharacterId,
    pub contract: CharacterContract,
    /// When a sync first saw the contract with its current status; `None`
    /// while it has been `outstanding` since first seen.
    pub status_changed_at: Option<DateTime<Utc>>,
    /// The items are stored (possibly none, as for couriers ESI answers
    /// with an empty list).
    pub items_fetched: bool,
}

/// A workspace character as the Contracts page needs it.
#[derive(Debug, Clone, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContractCharacter {
    pub connection_id: ConnectedCharacterId,
    pub eve_character_id: i64,
    pub character_name: String,
    /// From the character info source; `None` until it has synced.
    pub corporation_id: Option<i64>,
    pub alliance_id: Option<i64>,
    /// The connection hasn't granted the contracts scope.
    pub contracts_scope_missing: bool,
    pub contracts_synced_at: Option<DateTime<Utc>>,
    pub contracts_sync_error: Option<String>,
}

/// Reads of the contracts the `contracts` character source stored.
#[async_trait]
pub trait CharacterContractRepository: Send + Sync {
    /// Every stored copy of every contract of the workspace's connected
    /// characters (an alt-to-alt contract appears once per connection).
    async fn workspace_contracts(
        &self,
        workspace_id: WorkspaceId,
    ) -> Result<Vec<StoredContract>, StoreError>;
    /// Stored items of the listed contracts, by contract.
    async fn contract_items(
        &self,
        workspace_id: WorkspaceId,
        contract_ids: &[i64],
    ) -> Result<HashMap<i64, Vec<ContractItem>>, StoreError>;
    /// Stored bids of the listed contracts, by contract, highest first.
    async fn contract_bids(
        &self,
        workspace_id: WorkspaceId,
        contract_ids: &[i64],
    ) -> Result<HashMap<i64, Vec<ContractBid>>, StoreError>;
    /// The workspace's connected characters, by name.
    async fn contract_characters(
        &self,
        workspace_id: WorkspaceId,
    ) -> Result<Vec<ContractCharacter>, StoreError>;
}

/// A state the page derives from dates rather than one ESI reports.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum DerivedState {
    /// Outstanding past its expiry. The issuer still has to collect the
    /// items.
    Expired,
    /// A courier still in progress past its deadline: the hauler failed it
    /// and the issuer can claim the collateral.
    Overdue,
}

/// When an accepted courier must be delivered by.
#[must_use]
pub fn deadline(contract: &CharacterContract) -> Option<DateTime<Utc>> {
    if contract.contract_type != ContractType::Courier {
        return None;
    }
    let accepted = contract.date_accepted?;
    let days = contract.days_to_complete?;
    Some(accepted + Duration::days(i64::from(days)))
}

/// Expired or overdue as of `now`; `None` for everything else. A contract
/// exactly at its expiry or deadline isn't late yet.
#[must_use]
pub fn derived_state(contract: &CharacterContract, now: DateTime<Utc>) -> Option<DerivedState> {
    match contract.status {
        ContractStatus::Outstanding if contract.date_expired < now => Some(DerivedState::Expired),
        ContractStatus::InProgress if deadline(contract).is_some_and(|due| due < now) => {
            Some(DerivedState::Overdue)
        }
        _ => None,
    }
}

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

    fn at(text: &str) -> DateTime<Utc> {
        text.parse().unwrap()
    }

    fn sample(contract_type: ContractType, status: ContractStatus) -> CharacterContract {
        CharacterContract {
            contract_id: 1,
            contract_type,
            status,
            availability: ContractAvailability::Personal,
            for_corporation: false,
            title: None,
            issuer_id: 1,
            issuer_corporation_id: 2,
            assignee_id: None,
            acceptor_id: None,
            date_issued: at("2026-12-10T00:00:00Z"),
            date_expired: at("2026-12-20T00:00:00Z"),
            date_accepted: None,
            date_completed: None,
            days_to_complete: None,
            start_location_id: None,
            end_location_id: None,
            price: None,
            buyout: None,
            reward: None,
            collateral: None,
            volume: None,
        }
    }

    fn accepted_courier() -> CharacterContract {
        CharacterContract {
            date_accepted: Some(at("2026-12-14T11:00:00Z")),
            days_to_complete: Some(2),
            ..sample(ContractType::Courier, ContractStatus::InProgress)
        }
    }

    #[test]
    fn an_outstanding_contract_past_its_expiry_is_expired() {
        let contract = sample(ContractType::ItemExchange, ContractStatus::Outstanding);
        assert_eq!(derived_state(&contract, at("2026-12-19T23:59:59Z")), None);
        assert_eq!(derived_state(&contract, at("2026-12-20T00:00:00Z")), None);
        assert_eq!(
            derived_state(&contract, at("2026-12-20T00:00:01Z")),
            Some(DerivedState::Expired)
        );
    }

    #[test]
    fn a_courier_in_progress_past_its_deadline_is_overdue() {
        let courier = accepted_courier();
        assert_eq!(deadline(&courier), Some(at("2026-12-16T11:00:00Z")));
        assert_eq!(derived_state(&courier, at("2026-12-16T11:00:00Z")), None);
        assert_eq!(
            derived_state(&courier, at("2026-12-16T11:00:01Z")),
            Some(DerivedState::Overdue)
        );
    }

    #[test]
    fn finished_contracts_have_no_derived_state() {
        let finished = CharacterContract {
            status: ContractStatus::Finished,
            ..accepted_courier()
        };
        assert_eq!(derived_state(&finished, at("2027-01-30T00:00:00Z")), None);
        let exchange = sample(ContractType::ItemExchange, ContractStatus::Finished);
        assert_eq!(derived_state(&exchange, at("2027-01-30T00:00:00Z")), None);
        assert_eq!(deadline(&exchange), None);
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
