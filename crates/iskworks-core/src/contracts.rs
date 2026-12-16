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

mod figures;
pub use figures::*;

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

    /// Completed for both sides.
    #[must_use]
    pub fn is_finished(self) -> bool {
        matches!(
            self,
            Self::Finished | Self::FinishedIssuer | Self::FinishedContractor
        )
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

/// Where a contract sits on the page, from the workspace's point of view.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ContractSection {
    /// Issued by a workspace character to someone outside the workspace
    /// (or public).
    Issued,
    /// Outstanding, offered to a workspace character (or their corporation
    /// or alliance) by someone outside the workspace.
    AssignedToMe,
    /// A courier a workspace character accepted, still in progress.
    Hauling,
    /// Issuer and counterparty are both workspace characters.
    BetweenMyCharacters,
    /// Everything no longer outstanding or in progress.
    History,
}

/// A workspace character's part in a contract.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ContractRole {
    Issuer,
    /// Directly, or through their corporation or alliance.
    Assignee,
    Acceptor,
}

#[derive(Debug, Clone, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceRole {
    pub connection_id: ConnectedCharacterId,
    pub eve_character_id: i64,
    pub role: ContractRole,
}

/// One contract as the page shows it: deduplicated across the connections
/// that see it, with every workspace character's role.
#[derive(Debug, Clone, Eq, PartialEq)]
pub struct ContractRow {
    pub contract: CharacterContract,
    pub section: ContractSection,
    pub roles: Vec<WorkspaceRole>,
    /// The connections that synced a copy.
    pub seen_by: Vec<ConnectedCharacterId>,
    pub status_changed_at: Option<DateTime<Utc>>,
    pub items_fetched: bool,
}

impl ContractRow {
    #[must_use]
    pub fn has_role(&self, role: ContractRole) -> bool {
        self.roles.iter().any(|entry| entry.role == role)
    }
}

/// Who counts as "me" on the page.
struct Workspace<'a> {
    characters: HashMap<i64, &'a ContractCharacter>,
}

impl<'a> Workspace<'a> {
    fn new(characters: &'a [ContractCharacter]) -> Self {
        Self {
            characters: characters
                .iter()
                .map(|character| (character.eve_character_id, character))
                .collect(),
        }
    }

    fn is_character(&self, id: Option<i64>) -> bool {
        id.is_some_and(|id| self.characters.contains_key(&id))
    }

    /// The workspace characters an assignee or acceptor ID stands for: the
    /// character itself, or every character in that corporation or
    /// alliance.
    fn standing_for(&self, id: i64) -> Vec<&'a ContractCharacter> {
        if let Some(character) = self.characters.get(&id) {
            return vec![*character];
        }
        let mut members: Vec<&ContractCharacter> = self
            .characters
            .values()
            .filter(|character| {
                character.corporation_id == Some(id) || character.alliance_id == Some(id)
            })
            .copied()
            .collect();
        members.sort_by_key(|character| character.eve_character_id);
        members
    }
}

fn roles_of(contract: &CharacterContract, workspace: &Workspace<'_>) -> Vec<WorkspaceRole> {
    let mut roles = Vec::new();
    let mut push = |character: &ContractCharacter, role| {
        roles.push(WorkspaceRole {
            connection_id: character.connection_id,
            eve_character_id: character.eve_character_id,
            role,
        });
    };
    if let Some(issuer) = workspace.characters.get(&contract.issuer_id) {
        push(issuer, ContractRole::Issuer);
    }
    for character in contract
        .assignee_id
        .map(|id| workspace.standing_for(id))
        .unwrap_or_default()
    {
        push(character, ContractRole::Assignee);
    }
    for character in contract
        .acceptor_id
        .map(|id| workspace.standing_for(id))
        .unwrap_or_default()
    {
        push(character, ContractRole::Acceptor);
    }
    roles
}

fn section_of(
    contract: &CharacterContract,
    roles: &[WorkspaceRole],
    workspace: &Workspace<'_>,
) -> ContractSection {
    if !contract.status.is_active() {
        return ContractSection::History;
    }
    let issued_by_me = roles.iter().any(|role| role.role == ContractRole::Issuer);
    if issued_by_me {
        // The other side is a workspace character in person: an accepted
        // contract's acceptor, else the assignee.
        let counterparty = contract.acceptor_id.or(contract.assignee_id);
        return if counterparty != Some(contract.issuer_id) && workspace.is_character(counterparty) {
            ContractSection::BetweenMyCharacters
        } else {
            ContractSection::Issued
        };
    }
    if contract.status == ContractStatus::InProgress
        && roles.iter().any(|role| role.role == ContractRole::Acceptor)
    {
        return ContractSection::Hauling;
    }
    ContractSection::AssignedToMe
}

/// Deduplicates the connections' copies by contract and assigns each
/// contract its section (spec §5.1). When copies disagree (one connection
/// synced later), the copy whose status changed most recently wins. Rows
/// keep the first-seen order of `stored`.
#[must_use]
pub fn assign_sections(
    stored: &[StoredContract],
    characters: &[ContractCharacter],
) -> Vec<ContractRow> {
    let workspace = Workspace::new(characters);
    let mut order: Vec<i64> = Vec::new();
    let mut copies: HashMap<i64, Vec<&StoredContract>> = HashMap::new();
    for copy in stored {
        let entry = copies.entry(copy.contract.contract_id).or_default();
        if entry.is_empty() {
            order.push(copy.contract.contract_id);
        }
        entry.push(copy);
    }
    order
        .into_iter()
        .map(|contract_id| {
            let copies = &copies[&contract_id];
            let newest = copies
                .iter()
                .max_by_key(|copy| copy.status_changed_at)
                .expect("a contract has at least one copy");
            let contract = newest.contract.clone();
            let roles = roles_of(&contract, &workspace);
            let section = section_of(&contract, &roles, &workspace);
            let mut seen_by: Vec<ConnectedCharacterId> =
                copies.iter().map(|copy| copy.connection_id).collect();
            seen_by.dedup();
            ContractRow {
                section,
                roles,
                seen_by,
                status_changed_at: newest.status_changed_at,
                items_fetched: copies.iter().any(|copy| copy.items_fetched),
                contract,
            }
        })
        .collect()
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

    fn character(id: i64, corporation: i64, alliance: Option<i64>) -> ContractCharacter {
        ContractCharacter {
            connection_id: ConnectedCharacterId(uuid::Uuid::from_u128(id as u128)),
            eve_character_id: id,
            character_name: format!("Pilot {id}"),
            corporation_id: Some(corporation),
            alliance_id: alliance,
            contracts_scope_missing: false,
            contracts_synced_at: None,
            contracts_sync_error: None,
        }
    }

    const ANA: i64 = 9_001;
    const RHO: i64 = 9_002;
    const MY_CORP: i64 = 98_100;
    const MY_ALLIANCE: i64 = 99_100;
    const OUTSIDER: i64 = 7_777;

    fn mine() -> Vec<ContractCharacter> {
        vec![
            character(ANA, MY_CORP, Some(MY_ALLIANCE)),
            character(RHO, 98_200, None),
        ]
    }

    fn copy(seen_by: i64, contract: CharacterContract) -> StoredContract {
        StoredContract {
            connection_id: ConnectedCharacterId(uuid::Uuid::from_u128(seen_by as u128)),
            contract,
            status_changed_at: None,
            items_fetched: true,
        }
    }

    fn issued(issuer: i64, assignee: Option<i64>) -> CharacterContract {
        CharacterContract {
            issuer_id: issuer,
            assignee_id: assignee,
            ..sample(ContractType::ItemExchange, ContractStatus::Outstanding)
        }
    }

    #[test]
    fn an_alt_to_alt_contract_shows_once_between_my_characters() {
        let contract = issued(ANA, Some(RHO));
        let rows = assign_sections(&[copy(ANA, contract.clone()), copy(RHO, contract)], &mine());
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].section, ContractSection::BetweenMyCharacters);
        assert_eq!(rows[0].seen_by.len(), 2);
        assert!(rows[0].has_role(ContractRole::Issuer));
        assert!(rows[0].has_role(ContractRole::Assignee));
    }

    #[test]
    fn a_contract_to_my_corporation_or_alliance_is_assigned_to_me() {
        for assignee in [MY_CORP, MY_ALLIANCE, ANA] {
            let rows = assign_sections(&[copy(ANA, issued(OUTSIDER, Some(assignee)))], &mine());
            assert_eq!(rows[0].section, ContractSection::AssignedToMe, "{assignee}");
            assert_eq!(rows[0].roles.len(), 1);
            assert_eq!(rows[0].roles[0].eve_character_id, ANA);
        }
    }

    #[test]
    fn my_contract_to_an_outsider_or_the_public_is_issued() {
        let rows = assign_sections(
            &[
                copy(ANA, issued(ANA, Some(OUTSIDER))),
                copy(
                    ANA,
                    CharacterContract {
                        contract_id: 2,
                        ..issued(ANA, None)
                    },
                ),
            ],
            &mine(),
        );
        assert!(rows
            .iter()
            .all(|row| row.section == ContractSection::Issued));
    }

    #[test]
    fn a_courier_i_accepted_is_hauling_unless_i_issued_it_too() {
        let hauled = CharacterContract {
            issuer_id: OUTSIDER,
            acceptor_id: Some(RHO),
            ..accepted_courier()
        };
        let rows = assign_sections(&[copy(RHO, hauled)], &mine());
        assert_eq!(rows[0].section, ContractSection::Hauling);

        let alt_haul = CharacterContract {
            contract_id: 2,
            issuer_id: ANA,
            acceptor_id: Some(RHO),
            ..accepted_courier()
        };
        let rows = assign_sections(&[copy(ANA, alt_haul.clone()), copy(RHO, alt_haul)], &mine());
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].section, ContractSection::BetweenMyCharacters);
        assert!(rows[0].has_role(ContractRole::Issuer));
        assert!(rows[0].has_role(ContractRole::Acceptor));
    }

    #[test]
    fn a_finished_contract_goes_to_history() {
        let finished = CharacterContract {
            status: ContractStatus::Finished,
            ..issued(ANA, Some(RHO))
        };
        let rows = assign_sections(&[copy(ANA, finished)], &mine());
        assert_eq!(rows[0].section, ContractSection::History);
    }

    #[test]
    fn the_copy_with_the_newest_status_wins() {
        let outstanding = issued(ANA, Some(RHO));
        let finished = StoredContract {
            status_changed_at: Some(at("2026-12-15T00:00:00Z")),
            ..copy(
                RHO,
                CharacterContract {
                    status: ContractStatus::Finished,
                    ..outstanding.clone()
                },
            )
        };
        let rows = assign_sections(&[copy(ANA, outstanding), finished], &mine());
        assert_eq!(rows[0].contract.status, ContractStatus::Finished);
        assert_eq!(rows[0].section, ContractSection::History);
    }

    #[test]
    fn a_character_without_synced_info_matches_by_character_id_only() {
        let mut characters = mine();
        characters[0].corporation_id = None;
        characters[0].alliance_id = None;
        let rows = assign_sections(&[copy(ANA, issued(OUTSIDER, Some(MY_CORP)))], &characters);
        assert!(rows[0].roles.is_empty());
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
