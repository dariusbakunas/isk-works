//! The character's contracts, their items and auction bids.

use chrono::{DateTime, Utc};
use iskworks_core::contracts::{
    CharacterContract, ContractAvailability, ContractBid, ContractItem, ContractStatus,
    ContractType,
};
use iskworks_core::ConnectedCharacter;
use iskworks_esi::{
    CharacterContractBidObservation, CharacterContractItemObservation,
    CharacterContractObservation, EsiError,
};
use serde_json::Value;

use crate::character_sync::{CharacterSyncService, SourceFailure};

/// A character with more contract pages than this is beyond anything the
/// page is for; the rest wait for ESI to age them out.
const MAX_CONTRACT_PAGES: u32 = 20;
/// Item fetches per sync, newest contracts first; the rest wait for the
/// next sync. Items endpoints share the char-contract rate limit group.
pub(in crate::character_sync) const MAX_ITEM_FETCHES_PER_SYNC: i64 = 100;

fn contract(observation: CharacterContractObservation) -> CharacterContract {
    CharacterContract {
        contract_id: observation.contract_id,
        contract_type: ContractType::from_esi(&observation.contract_type),
        status: ContractStatus::from_esi(&observation.status),
        availability: ContractAvailability::from_esi(&observation.availability),
        for_corporation: observation.for_corporation,
        title: observation.title,
        issuer_id: observation.issuer_id,
        issuer_corporation_id: observation.issuer_corporation_id,
        assignee_id: observation.assignee_id,
        acceptor_id: observation.acceptor_id,
        date_issued: observation.date_issued,
        date_expired: observation.date_expired,
        date_accepted: observation.date_accepted,
        date_completed: observation.date_completed,
        days_to_complete: observation.days_to_complete,
        start_location_id: observation.start_location_id,
        end_location_id: observation.end_location_id,
        price: observation.price,
        buyout: observation.buyout,
        reward: observation.reward,
        collateral: observation.collateral,
        volume: observation.volume,
    }
}

fn item(observation: CharacterContractItemObservation) -> ContractItem {
    ContractItem {
        record_id: observation.record_id,
        type_id: observation.type_id,
        quantity: observation.quantity,
        raw_quantity: observation.raw_quantity,
        is_singleton: observation.is_singleton,
        is_included: observation.is_included,
    }
}

fn bid(observation: CharacterContractBidObservation) -> ContractBid {
    ContractBid {
        bid_id: observation.bid_id,
        bidder_id: observation.bidder_id,
        amount: observation.amount,
        date_bid: observation.date_bid,
    }
}

/// An error that will fail every following request too, so the sync stops
/// asking instead of spending the error budget.
fn stops_follow_up_requests(error: &EsiError) -> bool {
    matches!(
        error,
        EsiError::RateLimited { .. }
            | EsiError::EsiErrorLimit { .. }
            | EsiError::ServerDowntime { .. }
            | EsiError::AuthorizationRequired
            | EsiError::MissingScope
    )
}

impl CharacterSyncService {
    /// Upserts every contract ESI lists for the character, then fetches
    /// bids for its outstanding auctions and items for contracts that have
    /// none yet (at most `MAX_ITEM_FETCHES_PER_SYNC`). Only the contract
    /// list can fail the source: a failed items or bids fetch is logged,
    /// counted and retried on a later sync.
    pub(in crate::character_sync) async fn sync_contracts(
        &self,
        access_token: &str,
        connection: &ConnectedCharacter,
        now: DateTime<Utc>,
    ) -> Result<Value, SourceFailure> {
        let character_id = connection.eve_character_id;
        let mut contracts = Vec::new();
        let mut page = 1;
        loop {
            let response = self
                .transport
                .character_contracts(access_token, character_id, page)
                .await
                .map_err(SourceFailure::from)?;
            let pages = response.metadata.pages.unwrap_or(1);
            contracts.extend(response.records.into_iter().map(contract));
            if page >= pages || page >= MAX_CONTRACT_PAGES {
                break;
            }
            page += 1;
        }
        self.repository
            .store_contracts(connection.id, &contracts, now)
            .await
            .map_err(|error| SourceFailure::from(error.to_string()))?;

        let mut stopped = false;
        let mut bids_failed = 0_usize;
        for auction in contracts.iter().filter(|contract| {
            contract.contract_type == ContractType::Auction
                && contract.status == ContractStatus::Outstanding
        }) {
            match self
                .transport
                .character_contract_bids(access_token, character_id, auction.contract_id)
                .await
            {
                Ok(response) => {
                    let bids: Vec<ContractBid> = response.records.into_iter().map(bid).collect();
                    if let Err(error) = self
                        .repository
                        .store_contract_bids(connection.id, auction.contract_id, &bids)
                        .await
                    {
                        return Err(SourceFailure::from(error.to_string()));
                    }
                }
                Err(error) => {
                    bids_failed += 1;
                    tracing::warn!(
                        connection_id = %connection.id.0,
                        contract_id = auction.contract_id,
                        %error,
                        "contract bids fetch failed"
                    );
                    if stops_follow_up_requests(&error) {
                        stopped = true;
                        break;
                    }
                }
            }
        }

        let mut items_fetched = 0_usize;
        let mut items_failed = 0_usize;
        if !stopped {
            let due = self
                .repository
                .contracts_needing_items(connection.id, now, MAX_ITEM_FETCHES_PER_SYNC)
                .await
                .map_err(|error| SourceFailure::from(error.to_string()))?;
            for contract_id in due {
                match self
                    .transport
                    .character_contract_items(access_token, character_id, contract_id)
                    .await
                {
                    Ok(response) => {
                        let items: Vec<ContractItem> =
                            response.records.into_iter().map(item).collect();
                        self.repository
                            .store_contract_items(connection.id, contract_id, &items, now)
                            .await
                            .map_err(|error| SourceFailure::from(error.to_string()))?;
                        items_fetched += 1;
                    }
                    Err(error) => {
                        items_failed += 1;
                        tracing::warn!(
                            connection_id = %connection.id.0,
                            contract_id,
                            %error,
                            "contract items fetch failed"
                        );
                        if stops_follow_up_requests(&error) {
                            break;
                        }
                        self.repository
                            .record_contract_items_failure(connection.id, contract_id, now)
                            .await
                            .map_err(|error| SourceFailure::from(error.to_string()))?;
                    }
                }
            }
        }

        let count = |status: ContractStatus| {
            contracts
                .iter()
                .filter(|contract| contract.status == status)
                .count()
        };
        Ok(serde_json::json!({
            "contracts": contracts.len(),
            "outstanding": count(ContractStatus::Outstanding),
            "inProgress": count(ContractStatus::InProgress),
            "itemsFetched": items_fetched,
            "itemsFailed": items_failed,
            "bidsFailed": bids_failed,
        }))
    }
}
