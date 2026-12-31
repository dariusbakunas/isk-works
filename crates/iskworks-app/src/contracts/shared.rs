//! Location and price lookups shared by the own-contracts page and public
//! contract search.

use std::collections::{BTreeSet, HashMap};

use iskworks_core::{
    MarketLocationClassification, MarketOrderSide, MarketRepository, MarketScope, WorkspaceId,
};
use iskworks_sde::SdeReadRepository;
use rust_decimal::Decimal;

use super::{ContractLocation, ContractsError, MIN_STRUCTURE_ID};
use crate::market_orders::StructureLocationResolver;

/// The lowest sell price of each type in `scope`.
pub(crate) async fn lowest_sells(
    market: &dyn MarketRepository,
    workspace_id: WorkspaceId,
    scope: MarketScope,
    type_ids: &[i64],
) -> Result<HashMap<i64, Decimal>, ContractsError> {
    if type_ids.is_empty() {
        return Ok(HashMap::new());
    }
    let books = market
        .scoped_order_books(workspace_id, scope, type_ids)
        .await?;
    Ok(books
        .into_iter()
        .filter_map(|(type_id, orders)| {
            orders
                .iter()
                .filter(|order| order.side == MarketOrderSide::Sell)
                .map(|order| order.price.0)
                .min()
                .map(|price| (type_id, price))
        })
        .collect())
}

/// Names and systems for contract locations. Stations come from the
/// SDE; structures from what ISK Works knows, after asking ESI about
/// unknown ones. A structure nobody can resolve stays nameless.
pub(crate) async fn locations(
    sde: &dyn SdeReadRepository,
    market: &dyn MarketRepository,
    structure_resolver: Option<&dyn StructureLocationResolver>,
    workspace_id: WorkspaceId,
    location_ids: &BTreeSet<i64>,
) -> Result<HashMap<i64, ContractLocation>, ContractsError> {
    let mut locations: HashMap<i64, ContractLocation> = HashMap::new();
    if location_ids.is_empty() {
        return Ok(locations);
    }
    let (structures, stations): (Vec<i64>, Vec<i64>) =
        location_ids.iter().partition(|id| **id >= MIN_STRUCTURE_ID);
    for station in sde.resolve_npc_stations(&stations).await? {
        locations.insert(
            station.station_id,
            ContractLocation {
                location_id: station.station_id,
                name: Some(station.station_name),
                solar_system_id: Some(station.solar_system_id),
                solar_system_name: Some(station.solar_system_name),
                security: None,
            },
        );
    }
    let mut structure_systems: HashMap<i64, i64> = HashMap::new();
    let mut unknown: Vec<i64> = Vec::new();
    for structure in &structures {
        match market.classify_location(workspace_id, *structure).await? {
            MarketLocationClassification::Structure { solar_system_id } => {
                structure_systems.insert(*structure, solar_system_id);
            }
            _ => unknown.push(*structure),
        }
    }
    if let (Some(resolver), false) = (structure_resolver, unknown.is_empty()) {
        resolver
            .resolve_structure_locations(workspace_id, &unknown)
            .await;
        for structure in unknown {
            if let MarketLocationClassification::Structure { solar_system_id } =
                market.classify_location(workspace_id, structure).await?
            {
                structure_systems.insert(structure, solar_system_id);
            }
        }
    }
    let structure_names = if structures.is_empty() {
        Default::default()
    } else {
        market
            .resolve_order_location_names(workspace_id, &structures)
            .await?
    };
    for structure in structures {
        locations.insert(
            structure,
            ContractLocation {
                location_id: structure,
                name: structure_names.get(&structure).cloned(),
                solar_system_id: structure_systems.get(&structure).copied(),
                solar_system_name: None,
                security: None,
            },
        );
    }
    // A station missing from the SDE still gets a row.
    for location_id in location_ids {
        locations
            .entry(*location_id)
            .or_insert_with(|| ContractLocation {
                location_id: *location_id,
                name: None,
                solar_system_id: None,
                solar_system_name: None,
                security: None,
            });
    }
    Ok(locations)
}
