//! The Contracts page: every contract the workspace's characters are part
//! of, deduplicated, sorted into sections and valued (spec §5).

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use iskworks_core::contracts::{
    assign_sections, contract_value, contracts_summary, cost_basis, courier_figures, derived_state,
    ended_at, history_months, sale_figures, section_totals, CharacterContractRepository,
    ContractAvailability, ContractBid, ContractCharacter, ContractItem, ContractRole, ContractRow,
    ContractSection, ContractStatus, ContractType, ContractValue, ContractsSummary, CourierFigures,
    DerivedState, MonthTotal, SaleFigures, SectionTotal, TotalsRow, WorkspaceRole,
};
use iskworks_core::market_orders::Route;
use iskworks_core::{
    InventoryError, InventoryRepository, MarketCoverageRegistration, MarketError,
    MarketLocationClassification, MarketOrderSide, MarketRepository, MarketScope, OwnerId,
    StoreError, WorkspaceId,
};
use iskworks_sde::{SdeError, SdeReadRepository};
use rust_decimal::Decimal;
use serde::Serialize;
use thiserror::Error;

use crate::market_orders::StructureLocationResolver;
use crate::universe_graph::UniverseJumpGraph;

/// Structure IDs are far above every NPC station ID.
const MIN_STRUCTURE_ID: i64 = 1_000_000_000_000;
/// The SDE category of blueprints, which are never valued (Q4).
const BLUEPRINT_CATEGORY_ID: i64 = 9;
/// Longer routes than this are shown without a jump count.
const MAX_ROUTE_JUMPS: u32 = 200;

#[derive(Debug, Error)]
pub enum ContractsError {
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Market(#[from] MarketError),
    #[error(transparent)]
    Inventory(#[from] InventoryError),
    #[error(transparent)]
    Sde(#[from] SdeError),
    #[error("no workspace character is part of contract {0}")]
    NotFound(i64),
}

/// Names characters, corporations, alliances and solar systems:
/// best-effort, so a missing name never fails the page.
#[async_trait]
pub trait EntityNameSource: Send + Sync {
    async fn entity_names(&self, ids: &[i64]) -> HashMap<i64, String>;
}

/// A character, corporation or alliance on a contract.
#[derive(Debug, Clone, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContractParty {
    pub id: i64,
    pub name: Option<String>,
    /// One of the workspace's characters.
    pub mine: bool,
}

#[derive(Debug, Clone, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContractLocation {
    pub location_id: i64,
    /// `None` for a structure no character could resolve ("Structure #id").
    pub name: Option<String>,
    pub solar_system_id: Option<i64>,
    pub solar_system_name: Option<String>,
    pub security: Option<Decimal>,
}

/// "Ishtar", or "Ishtar + 14 more".
#[derive(Debug, Clone, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemsSummary {
    pub type_id: i64,
    pub type_name: Option<String>,
    pub more: u32,
}

#[derive(Debug, Clone, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContractListRow {
    pub contract_id: i64,
    pub contract_type: ContractType,
    pub status: ContractStatus,
    pub availability: ContractAvailability,
    pub for_corporation: bool,
    pub title: Option<String>,
    pub section: ContractSection,
    pub derived: Option<DerivedState>,
    pub roles: Vec<WorkspaceRole>,
    pub issuer: ContractParty,
    pub issuer_corporation: ContractParty,
    pub assignee: Option<ContractParty>,
    pub acceptor: Option<ContractParty>,
    pub date_issued: DateTime<Utc>,
    pub date_expired: DateTime<Utc>,
    pub date_accepted: Option<DateTime<Utc>>,
    pub date_completed: Option<DateTime<Utc>>,
    /// History's "Ended": ESI's completion date, else when a sync saw the
    /// status change.
    pub ended_at: Option<DateTime<Utc>>,
    pub start_location: Option<ContractLocation>,
    pub end_location: Option<ContractLocation>,
    pub price: Option<Decimal>,
    pub buyout: Option<Decimal>,
    pub reward: Option<Decimal>,
    pub collateral: Option<Decimal>,
    pub volume: Option<Decimal>,
    pub top_bid: Option<Decimal>,
    pub bid_count: u32,
    /// The items aren't stored yet (couriers always have none).
    pub items_pending: bool,
    pub items_summary: Option<ItemsSummary>,
    /// At today's prices; `None` without items or without any price.
    pub value: Option<ContractValue>,
    pub sale: Option<SaleFigures>,
    pub courier: Option<CourierFigures>,
}

#[derive(Debug, Clone, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContractsOverview {
    pub generated_at: DateTime<Utc>,
    pub characters: Vec<ContractCharacter>,
    /// Where items are priced: the workspace's default market scope, at the
    /// lowest sell order.
    pub price_scope: MarketScope,
    /// No stargates are imported, so courier routes have no jump count.
    pub stargates_missing: bool,
    pub summary: ContractsSummary,
    pub sections: Vec<SectionTotal>,
    pub history_months: Vec<MonthTotal>,
    pub rows: Vec<ContractListRow>,
}

#[derive(Debug, Clone, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContractItemLine {
    pub record_id: i64,
    pub type_id: i64,
    pub type_name: Option<String>,
    pub quantity: i64,
    /// `false`: the issuer asks for this item in return.
    pub is_included: bool,
    pub blueprint_copy: bool,
    /// Blueprints aren't valued.
    pub blueprint: bool,
    pub unit_price: Option<Decimal>,
    pub line_value: Option<Decimal>,
    pub unit_cost: Option<Decimal>,
    pub line_cost: Option<Decimal>,
}

#[derive(Debug, Clone, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContractBidLine {
    pub bid_id: i64,
    pub bidder: ContractParty,
    pub amount: Decimal,
    pub date_bid: DateTime<Utc>,
}

#[derive(Debug, Clone, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RouteSystem {
    pub solar_system_id: i64,
    pub name: Option<String>,
    pub security: Option<Decimal>,
}

#[derive(Debug, Clone, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContractDetail {
    #[serde(flatten)]
    pub row: ContractListRow,
    pub items: Vec<ContractItemLine>,
    pub bids: Vec<ContractBidLine>,
    /// A courier's shortest route, both ends included.
    pub route: Option<Vec<RouteSystem>>,
}

pub struct ContractsService {
    contracts: Arc<dyn CharacterContractRepository>,
    market: Arc<dyn MarketRepository>,
    sde: Arc<dyn SdeReadRepository>,
    inventory: Arc<dyn InventoryRepository>,
    names: Arc<dyn EntityNameSource>,
    universe: Arc<UniverseJumpGraph>,
    structures: Option<Arc<dyn StructureLocationResolver>>,
}

/// Everything a build reads, shared by the list and the detail.
struct Loaded {
    characters: Vec<ContractCharacter>,
    rows: Vec<ContractRow>,
    items: HashMap<i64, Vec<ContractItem>>,
    bids: HashMap<i64, Vec<ContractBid>>,
    type_names: HashMap<i64, String>,
    blueprint_types: HashSet<i64>,
    unit_prices: HashMap<i64, Decimal>,
    unit_costs: HashMap<i64, Decimal>,
    locations: HashMap<i64, ContractLocation>,
    names: HashMap<i64, String>,
    routes: HashMap<i64, Route>,
    security: HashMap<i64, Decimal>,
    stargates_missing: bool,
}

impl ContractsService {
    #[must_use]
    pub fn new(
        contracts: Arc<dyn CharacterContractRepository>,
        market: Arc<dyn MarketRepository>,
        sde: Arc<dyn SdeReadRepository>,
        inventory: Arc<dyn InventoryRepository>,
        names: Arc<dyn EntityNameSource>,
        universe: Arc<UniverseJumpGraph>,
    ) -> Self {
        Self {
            contracts,
            market,
            sde,
            inventory,
            names,
            universe,
            structures: None,
        }
    }

    #[must_use]
    pub fn with_structure_resolver(mut self, resolver: Arc<dyn StructureLocationResolver>) -> Self {
        self.structures = Some(resolver);
        self
    }

    /// Every contract of the workspace's characters, valued at
    /// `price_scope`. Registers market demand for the item types of
    /// outstanding contracts, so their prices are there on the next view;
    /// never calls ESI for market data itself.
    pub async fn overview(
        &self,
        workspace_id: WorkspaceId,
        owner_id: OwnerId,
        price_scope: MarketScope,
        now: DateTime<Utc>,
    ) -> Result<ContractsOverview, ContractsError> {
        let loaded = self
            .load(workspace_id, owner_id, price_scope, now, None)
            .await?;
        let rows: Vec<ContractListRow> = loaded
            .rows
            .iter()
            .map(|row| list_row(row, &loaded, now))
            .collect();
        let totals: Vec<TotalsRow<'_>> = loaded
            .rows
            .iter()
            .zip(&rows)
            .map(|(row, listed)| TotalsRow {
                row,
                derived: listed.derived,
                top_bid: listed.top_bid,
                item_value: listed.value.as_ref().map(|value| value.value),
            })
            .collect();
        Ok(ContractsOverview {
            generated_at: now,
            summary: contracts_summary(&totals),
            sections: section_totals(&totals),
            history_months: history_months(&totals),
            characters: loaded.characters.clone(),
            price_scope,
            stargates_missing: loaded.stargates_missing,
            rows,
        })
    }

    /// One contract with its item lines, bids and route.
    /// `ContractsError::NotFound` when no workspace character sees it.
    pub async fn detail(
        &self,
        workspace_id: WorkspaceId,
        owner_id: OwnerId,
        price_scope: MarketScope,
        contract_id: i64,
        now: DateTime<Utc>,
    ) -> Result<ContractDetail, ContractsError> {
        let loaded = self
            .load(workspace_id, owner_id, price_scope, now, Some(contract_id))
            .await?;
        let Some(row) = loaded.rows.first() else {
            return Err(ContractsError::NotFound(contract_id));
        };
        let listed = list_row(row, &loaded, now);
        let items = loaded
            .items
            .get(&contract_id)
            .map(|items| items.iter().map(|item| item_line(item, &loaded)).collect())
            .unwrap_or_default();
        let bids = loaded
            .bids
            .get(&contract_id)
            .map(|bids| {
                bids.iter()
                    .map(|bid| ContractBidLine {
                        bid_id: bid.bid_id,
                        bidder: party(bid.bidder_id, &loaded),
                        amount: bid.amount,
                        date_bid: bid.date_bid,
                    })
                    .collect()
            })
            .unwrap_or_default();
        let route = loaded.routes.get(&contract_id).map(|route| {
            route
                .systems
                .iter()
                .map(|system| RouteSystem {
                    solar_system_id: *system,
                    name: loaded.names.get(system).cloned(),
                    security: loaded.security.get(system).copied(),
                })
                .collect()
        });
        Ok(ContractDetail {
            row: listed,
            items,
            bids,
            route,
        })
    }

    async fn load(
        &self,
        workspace_id: WorkspaceId,
        owner_id: OwnerId,
        price_scope: MarketScope,
        now: DateTime<Utc>,
        only: Option<i64>,
    ) -> Result<Loaded, ContractsError> {
        let characters = self.contracts.contract_characters(workspace_id).await?;
        let mut stored = self.contracts.workspace_contracts(workspace_id).await?;
        if let Some(contract_id) = only {
            stored.retain(|copy| copy.contract.contract_id == contract_id);
        }
        let rows = assign_sections(&stored, &characters);
        let contract_ids: Vec<i64> = rows.iter().map(|row| row.contract.contract_id).collect();
        let items = self
            .contracts
            .contract_items(workspace_id, &contract_ids)
            .await?;
        let auctions: Vec<i64> = rows
            .iter()
            .filter(|row| row.contract.contract_type == ContractType::Auction)
            .map(|row| row.contract.contract_id)
            .collect();
        let bids = self
            .contracts
            .contract_bids(workspace_id, &auctions)
            .await?;

        let type_ids: Vec<i64> = items
            .values()
            .flatten()
            .map(|item| item.type_id)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let type_names: HashMap<i64, String> =
            self.sde.type_names(&type_ids).await?.into_iter().collect();
        let blueprint_types: HashSet<i64> = self
            .sde
            .type_classifications(&type_ids)
            .await?
            .into_iter()
            .filter(|(_, class)| class.category_id == Some(BLUEPRINT_CATEGORY_ID))
            .map(|(type_id, _)| type_id)
            .collect();
        let outstanding_types: BTreeSet<i64> = rows
            .iter()
            .filter(|row| row.contract.status == ContractStatus::Outstanding)
            .filter_map(|row| items.get(&row.contract.contract_id))
            .flatten()
            .map(|item| item.type_id)
            .filter(|type_id| !blueprint_types.contains(type_id))
            .collect();
        self.register_demand(
            workspace_id,
            price_scope,
            &outstanding_types,
            &type_names,
            now,
        )
        .await?;
        let unit_prices = self
            .lowest_sells(workspace_id, price_scope, &type_ids)
            .await?;
        let unit_costs: HashMap<i64, Decimal> = if type_ids.is_empty() {
            HashMap::new()
        } else {
            self.inventory
                .list_balances(workspace_id, owner_id)
                .await?
                .into_iter()
                .filter_map(|balance| {
                    balance
                        .average_unit_cost
                        .map(|cost| (balance.key.type_id, cost.0))
                })
                .collect()
        };

        let location_ids: BTreeSet<i64> = rows
            .iter()
            .flat_map(|row| [row.contract.start_location_id, row.contract.end_location_id])
            .flatten()
            .collect();
        let mut locations = self.locations(workspace_id, &location_ids).await?;

        let (routes, stargates_missing) = self.routes(&rows, &locations).await?;
        let mut systems: BTreeSet<i64> = locations
            .values()
            .filter_map(|location| location.solar_system_id)
            .collect();
        systems.extend(
            routes
                .values()
                .flat_map(|route| route.systems.iter().copied()),
        );
        let systems: Vec<i64> = systems.into_iter().collect();
        let security = self.sde.system_security(&systems).await?;

        // One batch for every party and every system name the SDE didn't
        // give.
        let mut name_ids: BTreeSet<i64> = BTreeSet::new();
        for row in &rows {
            let contract = &row.contract;
            name_ids.insert(contract.issuer_id);
            name_ids.insert(contract.issuer_corporation_id);
            name_ids.extend(contract.assignee_id);
            name_ids.extend(contract.acceptor_id);
        }
        if only.is_some() {
            name_ids.extend(bids.values().flatten().map(|bid| bid.bidder_id));
        }
        for location in locations.values() {
            if let (Some(system), None) = (location.solar_system_id, &location.solar_system_name) {
                name_ids.insert(system);
            }
        }
        if only.is_some() {
            name_ids.extend(
                routes
                    .values()
                    .flat_map(|route| route.systems.iter().copied()),
            );
        }
        for character in &characters {
            name_ids.remove(&character.eve_character_id);
        }
        let name_ids: Vec<i64> = name_ids.into_iter().collect();
        let mut names = if name_ids.is_empty() {
            HashMap::new()
        } else {
            self.names.entity_names(&name_ids).await
        };
        for character in &characters {
            names.insert(character.eve_character_id, character.character_name.clone());
        }
        for location in locations.values_mut() {
            if let Some(system) = location.solar_system_id {
                if location.solar_system_name.is_none() {
                    location.solar_system_name = names.get(&system).cloned();
                }
                location.security = security.get(&system).copied();
            }
        }

        Ok(Loaded {
            characters,
            rows,
            items,
            bids,
            type_names,
            blueprint_types,
            unit_prices,
            unit_costs,
            locations,
            names,
            routes,
            security,
            stargates_missing,
        })
    }

    /// Registers the types the worker should keep priced: the public book
    /// of the scope's region, or the structure's own book.
    async fn register_demand(
        &self,
        workspace_id: WorkspaceId,
        scope: MarketScope,
        type_ids: &BTreeSet<i64>,
        type_names: &HashMap<i64, String>,
        now: DateTime<Utc>,
    ) -> Result<(), ContractsError> {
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
            let source_id = self
                .market
                .ensure_esi_price_source_for_scope(workspace_id, scope)
                .await?;
            self.market
                .upsert_market_coverage(workspace_id, source_id, items)
                .await?;
        } else {
            self.market
                .register_public_market_demand(scope.region_id, items, false, now)
                .await?;
        }
        Ok(())
    }

    /// The lowest sell price of each type in `scope`.
    async fn lowest_sells(
        &self,
        workspace_id: WorkspaceId,
        scope: MarketScope,
        type_ids: &[i64],
    ) -> Result<HashMap<i64, Decimal>, ContractsError> {
        if type_ids.is_empty() {
            return Ok(HashMap::new());
        }
        let books = self
            .market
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
    async fn locations(
        &self,
        workspace_id: WorkspaceId,
        location_ids: &BTreeSet<i64>,
    ) -> Result<HashMap<i64, ContractLocation>, ContractsError> {
        let mut locations: HashMap<i64, ContractLocation> = HashMap::new();
        if location_ids.is_empty() {
            return Ok(locations);
        }
        let (structures, stations): (Vec<i64>, Vec<i64>) =
            location_ids.iter().partition(|id| **id >= MIN_STRUCTURE_ID);
        for station in self.sde.resolve_npc_stations(&stations).await? {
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
            match self
                .market
                .classify_location(workspace_id, *structure)
                .await?
            {
                MarketLocationClassification::Structure { solar_system_id } => {
                    structure_systems.insert(*structure, solar_system_id);
                }
                _ => unknown.push(*structure),
            }
        }
        if let (Some(resolver), false) = (&self.structures, unknown.is_empty()) {
            resolver
                .resolve_structure_locations(workspace_id, &unknown)
                .await;
            for structure in unknown {
                if let MarketLocationClassification::Structure { solar_system_id } = self
                    .market
                    .classify_location(workspace_id, structure)
                    .await?
                {
                    structure_systems.insert(structure, solar_system_id);
                }
            }
        }
        let structure_names = if structures.is_empty() {
            Default::default()
        } else {
            self.market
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

    /// Shortest routes for couriers whose both ends have a known system.
    async fn routes(
        &self,
        rows: &[ContractRow],
        locations: &HashMap<i64, ContractLocation>,
    ) -> Result<(HashMap<i64, Route>, bool), ContractsError> {
        let couriers: Vec<(i64, i64, i64)> = rows
            .iter()
            .filter(|row| row.contract.contract_type == ContractType::Courier)
            .filter_map(|row| {
                let system = |id: Option<i64>| {
                    id.and_then(|id| locations.get(&id))
                        .and_then(|location| location.solar_system_id)
                };
                Some((
                    row.contract.contract_id,
                    system(row.contract.start_location_id)?,
                    system(row.contract.end_location_id)?,
                ))
            })
            .collect();
        if couriers.is_empty() {
            return Ok((HashMap::new(), false));
        }
        let Some(graph) = self.universe.graph().await? else {
            return Ok((HashMap::new(), true));
        };
        if graph.is_empty() {
            return Ok((HashMap::new(), true));
        }
        Ok((
            couriers
                .into_iter()
                .filter_map(|(contract_id, from, to)| {
                    graph
                        .shortest_route(from, to, MAX_ROUTE_JUMPS)
                        .map(|route| (contract_id, route))
                })
                .collect(),
            false,
        ))
    }
}

#[async_trait]
impl EntityNameSource for crate::esi_service::EsiApplicationService {
    async fn entity_names(&self, ids: &[i64]) -> HashMap<i64, String> {
        self.resolve_entity_names(ids).await
    }
}

fn party(id: i64, loaded: &Loaded) -> ContractParty {
    ContractParty {
        id,
        name: loaded.names.get(&id).cloned(),
        mine: loaded
            .characters
            .iter()
            .any(|character| character.eve_character_id == id),
    }
}

fn list_row(row: &ContractRow, loaded: &Loaded, now: DateTime<Utc>) -> ContractListRow {
    let contract = &row.contract;
    let contract_id = contract.contract_id;
    let items = loaded
        .items
        .get(&contract_id)
        .map_or(&[][..], Vec::as_slice);
    let bids = loaded.bids.get(&contract_id).map_or(&[][..], Vec::as_slice);
    let top_bid = bids.iter().map(|bid| bid.amount).max();
    let value =
        contract_value(items, &loaded.unit_prices, &loaded.blueprint_types).filter(|value| {
            // Nothing priced at all is no value, not a zero one.
            value.unpriced_types == 0
                || value.offered > Decimal::ZERO
                || value.asked > Decimal::ZERO
        });
    let basis = cost_basis(items, &loaded.unit_costs, &loaded.blueprint_types);
    let mut sale = sale_figures(contract, value.as_ref(), basis, top_bid);
    // Margins mean something for listings I issued to someone else, and in
    // History only for ones that sold. A transfer between my characters
    // isn't a sale, whatever its price.
    if let Some(sale) = sale.as_mut() {
        let mine = row.has_role(ContractRole::Issuer);
        let between_mine = row.section == ContractSection::BetweenMyCharacters
            || (mine && row.has_role(ContractRole::Acceptor));
        let sold = row.section != ContractSection::History || contract.status.is_finished();
        if !mine || between_mine || !sold {
            sale.margin = None;
            sale.margin_at_buyout = None;
        }
    }
    let first = items.iter().find(|item| item.is_included).or(items.first());
    ContractListRow {
        contract_id,
        contract_type: contract.contract_type,
        status: contract.status,
        availability: contract.availability,
        for_corporation: contract.for_corporation,
        title: contract.title.clone(),
        section: row.section,
        derived: derived_state(contract, now),
        roles: row.roles.clone(),
        issuer: party(contract.issuer_id, loaded),
        issuer_corporation: party(contract.issuer_corporation_id, loaded),
        assignee: contract.assignee_id.map(|id| party(id, loaded)),
        acceptor: contract.acceptor_id.map(|id| party(id, loaded)),
        date_issued: contract.date_issued,
        date_expired: contract.date_expired,
        date_accepted: contract.date_accepted,
        date_completed: contract.date_completed,
        ended_at: (row.section == ContractSection::History)
            .then(|| ended_at(row))
            .flatten(),
        start_location: contract
            .start_location_id
            .and_then(|id| loaded.locations.get(&id).cloned()),
        end_location: contract
            .end_location_id
            .and_then(|id| loaded.locations.get(&id).cloned()),
        price: contract.price,
        buyout: contract.buyout,
        reward: contract.reward,
        collateral: contract.collateral,
        volume: contract.volume,
        top_bid,
        bid_count: u32::try_from(bids.len()).unwrap_or(u32::MAX),
        items_pending: contract.contract_type != ContractType::Courier && !row.items_fetched,
        items_summary: first.map(|item| ItemsSummary {
            type_id: item.type_id,
            type_name: loaded.type_names.get(&item.type_id).cloned(),
            more: u32::try_from(items.len().saturating_sub(1)).unwrap_or(u32::MAX),
        }),
        value,
        sale,
        courier: courier_figures(contract, loaded.routes.get(&contract_id), &loaded.security),
    }
}

fn item_line(item: &ContractItem, loaded: &Loaded) -> ContractItemLine {
    let blueprint = item.is_blueprint_copy() || loaded.blueprint_types.contains(&item.type_id);
    let quantity = Decimal::from(item.quantity);
    let unit_price = (!blueprint)
        .then(|| loaded.unit_prices.get(&item.type_id).copied())
        .flatten();
    let unit_cost = (!blueprint && item.is_included)
        .then(|| loaded.unit_costs.get(&item.type_id).copied())
        .flatten();
    ContractItemLine {
        record_id: item.record_id,
        type_id: item.type_id,
        type_name: loaded.type_names.get(&item.type_id).cloned(),
        quantity: item.quantity,
        is_included: item.is_included,
        blueprint_copy: item.is_blueprint_copy(),
        blueprint,
        unit_price,
        line_value: unit_price.map(|price| price * quantity),
        unit_cost,
        line_cost: unit_cost.map(|cost| cost * quantity),
    }
}

#[cfg(test)]
mod tests;
