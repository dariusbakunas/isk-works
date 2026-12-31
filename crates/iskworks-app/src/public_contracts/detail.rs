//! One public contract for the inspector (spec §5.4): every item, offered
//! and asked for, at the average price and the workspace's lowest sell,
//! and an auction's live bids.

use std::collections::{BTreeSet, HashMap};

use chrono::{DateTime, Utc};
use iskworks_core::contracts::ContractType;
use iskworks_core::public_contract::{
    derive_single_type, ItemBlueprint, PublicContractItem, SearchHit, StoredPublicContract,
};
use iskworks_core::{MarketScope, WorkspaceId};
use iskworks_esi::PublicContractBidObservation;
use rust_decimal::Decimal;
use serde::Serialize;

use super::search::{isk, row, PublicContractRow, PublicContractsError, PublicContractsService};
use crate::contracts::shared;

#[derive(Debug, Clone, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PublicContractItemLine {
    pub record_id: i64,
    pub type_id: i64,
    pub type_name: Option<String>,
    pub quantity: i64,
    pub blueprint: Option<ItemBlueprint>,
    /// ESI's average price.
    pub average_price: Option<Decimal>,
    pub line_average: Option<Decimal>,
    /// The workspace's lowest sell in its price scope; never for blueprints.
    pub lowest_sell: Option<Decimal>,
    pub line_lowest_sell: Option<Decimal>,
}

#[derive(Debug, Clone, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PublicContractBid {
    pub bid_id: i64,
    pub amount: Decimal,
    pub date_bid: DateTime<Utc>,
}

#[derive(Debug, Clone, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PublicContractDetail {
    #[serde(flatten)]
    pub row: PublicContractRow,
    /// Set once the contract is gone (taken, cancelled or expired).
    pub gone_at: Option<DateTime<Utc>>,
    /// Where `lowest_sell` comes from.
    pub price_scope: MarketScope,
    pub offered_items: Vec<PublicContractItemLine>,
    /// What the issuer asks for in return.
    pub wanted_items: Vec<PublicContractItemLine>,
    /// An auction's bids, highest first; `None` for other contracts or
    /// when ESI couldn't be read.
    pub bids: Option<Vec<PublicContractBid>>,
}

/// The row a stored contract would have in a search, from its items: the
/// same rules as the search query's valuation.
fn hit_from_items(
    stored: &StoredPublicContract,
    items: &[PublicContractItem],
    averages: &HashMap<i64, Decimal>,
) -> SearchHit {
    let single = derive_single_type(items);
    let first = items.iter().find(|item| item.is_included);
    let offers_blueprint_copy = items
        .iter()
        .any(|item| item.is_included && item.blueprint.is_some_and(|b| b.copy));
    let mut priced = 0;
    let mut sum = Decimal::ZERO;
    let mut unpriced = BTreeSet::new();
    for item in items {
        match averages.get(&item.type_id) {
            Some(average) => {
                priced += 1;
                let line = Decimal::from(item.quantity) * average;
                sum += if item.is_included { line } else { -line };
            }
            None => {
                unpriced.insert(item.type_id);
            }
        }
    }
    SearchHit {
        contract: stored.contract.clone(),
        start_system_id: stored.start_system_id,
        single_type_id: single.map(|single| single.type_id),
        offered_quantity: single.map(|single| single.quantity),
        first_offered_type_id: first.map(|item| item.type_id),
        first_offered_blueprint: first.and_then(|item| item.blueprint),
        offered_lines: items.iter().filter(|item| item.is_included).count() as i64,
        wanted_lines: items.iter().filter(|item| !item.is_included).count() as i64,
        estimated_value: (!offers_blueprint_copy && priced > 0).then_some(sum),
        offers_blueprint_copy,
        unpriced_type_ids: unpriced.into_iter().collect(),
        sort_key: None,
    }
}

impl PublicContractsService {
    /// One contract, live or gone, until it is pruned. Registers market
    /// demand for its (few, non-blueprint) types in `price_scope`, never
    /// for search results. An auction's bids are read from ESI, at most
    /// once per 300 s per contract.
    pub async fn detail(
        &self,
        workspace_id: WorkspaceId,
        price_scope: MarketScope,
        contract_id: i64,
        now: DateTime<Utc>,
    ) -> Result<PublicContractDetail, PublicContractsError> {
        let Some(stored) = self.search.contract(contract_id).await? else {
            return Err(PublicContractsError::NotFound(contract_id));
        };
        let items = self.search.contract_items(contract_id).await?;
        let type_ids: Vec<i64> = items
            .iter()
            .map(|item| item.type_id)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let averages = self.search.average_prices(&type_ids).await?;
        let type_names: HashMap<i64, String> = if type_ids.is_empty() {
            HashMap::new()
        } else {
            self.sde.type_names(&type_ids).await?.into_iter().collect()
        };
        let market_types: BTreeSet<i64> = items
            .iter()
            .filter(|item| item.blueprint.is_none())
            .map(|item| item.type_id)
            .collect();
        crate::register_price_demand(
            &*self.market,
            workspace_id,
            price_scope,
            &market_types,
            &type_names,
            now,
        )
        .await
        .map_err(crate::contracts::ContractsError::from)?;
        let market_types: Vec<i64> = market_types.into_iter().collect();
        let lowest_sells =
            shared::lowest_sells(&*self.market, workspace_id, price_scope, &market_types).await?;

        let hit = hit_from_items(&stored, &items, &averages);
        let context = self
            .row_context(
                workspace_id,
                std::slice::from_ref(&hit),
                &[],
                HashMap::new(),
                self.graph().await?,
            )
            .await?;
        let line = |item: &PublicContractItem| {
            let quantity = Decimal::from(item.quantity);
            let average_price = averages.get(&item.type_id).copied().map(isk);
            let lowest_sell = item
                .blueprint
                .is_none()
                .then(|| lowest_sells.get(&item.type_id).copied())
                .flatten();
            PublicContractItemLine {
                record_id: item.record_id,
                type_id: item.type_id,
                type_name: type_names.get(&item.type_id).cloned(),
                quantity: item.quantity,
                blueprint: item.blueprint,
                average_price,
                line_average: average_price.map(|price| isk(price * quantity)),
                lowest_sell,
                line_lowest_sell: lowest_sell.map(|price| isk(price * quantity)),
            }
        };
        let bids = if stored.contract.contract_type == ContractType::Auction {
            self.bids(contract_id, now).await.map(|bids| {
                let mut bids: Vec<PublicContractBid> = bids
                    .into_iter()
                    .map(|bid| PublicContractBid {
                        bid_id: bid.bid_id,
                        amount: bid.amount,
                        date_bid: bid.date_bid,
                    })
                    .collect();
                bids.sort_by(|a, b| b.amount.cmp(&a.amount).then(b.date_bid.cmp(&a.date_bid)));
                bids
            })
        } else {
            None
        };
        Ok(PublicContractDetail {
            row: row(&hit, &context),
            gone_at: stored.gone_at,
            price_scope,
            offered_items: items
                .iter()
                .filter(|item| item.is_included)
                .map(line)
                .collect(),
            wanted_items: items
                .iter()
                .filter(|item| !item.is_included)
                .map(line)
                .collect(),
            bids,
        })
    }

    /// Cached for ESI's cache time; a failed read is logged, not cached.
    async fn bids(
        &self,
        contract_id: i64,
        now: DateTime<Utc>,
    ) -> Option<Vec<PublicContractBidObservation>> {
        if let Some(bids) = self.bids.lock().await.get(contract_id, now) {
            return Some(bids);
        }
        match self.transport.public_contract_bids(contract_id).await {
            Ok(response) => {
                self.bids
                    .lock()
                    .await
                    .put(contract_id, response.records.clone(), now);
                Some(response.records)
            }
            Err(error) => {
                tracing::warn!(contract_id, %error, "public contract bids unavailable");
                None
            }
        }
    }
}

#[cfg(test)]
mod tests;
