//! Asking the worker for prices, without fetching any.

use std::collections::{BTreeSet, HashMap};

use chrono::{DateTime, Utc};
use iskworks_core::{
    MarketCoverageRegistration, MarketError, MarketRepository, MarketScope, WorkspaceId,
};

use crate::contracts::MIN_STRUCTURE_ID;

/// Registers the types the worker should keep priced: the public book
/// of the scope's region, or the structure's own book. It only records the
/// demand and never fetches: `PublicMarketService::register_and_refresh`
/// does both.
pub async fn register_price_demand(
    market: &dyn MarketRepository,
    workspace_id: WorkspaceId,
    scope: MarketScope,
    type_ids: &BTreeSet<i64>,
    type_names: &HashMap<i64, String>,
    now: DateTime<Utc>,
) -> Result<(), MarketError> {
    if type_ids.is_empty() {
        return Ok(());
    }
    let items: Vec<MarketCoverageRegistration> = type_ids
        .iter()
        .map(|type_id| MarketCoverageRegistration {
            type_id: *type_id,
            type_name: type_names.get(type_id).cloned().unwrap_or_default(),
        })
        .collect();
    if scope.location_id.is_some_and(|id| id >= MIN_STRUCTURE_ID) {
        let source_id = market
            .ensure_esi_price_source_for_scope(workspace_id, scope)
            .await?;
        market
            .upsert_market_coverage(workspace_id, source_id, items)
            .await?;
    } else {
        market
            .register_public_market_demand(scope.region_id, items, false, now)
            .await?;
    }
    Ok(())
}
