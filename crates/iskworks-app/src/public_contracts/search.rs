//! Public contract search (spec §5): turns a query into one search page,
//! with names, locations, jumps and valuation per row.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use chrono::{DateTime, Utc};
use iskworks_core::contracts::ContractType;
use iskworks_core::market_orders::JumpGraph;
use iskworks_core::public_contract::{
    BlueprintFilter, ContractSearch, CoveredRegion, ItemBlueprint, PublicContractRepository,
    PublicContractSearchRepository, SearchCursor, SearchHit, SearchSort, TypeMatch, MAX_NEAR_JUMPS,
    SEARCH_PAGE_SIZE,
};
use iskworks_core::{MarketRepository, StoreError, WorkspaceId};
use iskworks_esi::EsiTransport;
use iskworks_sde::{SdeError, SdeReadRepository};
use rust_decimal::Decimal;
use serde::Serialize;
use thiserror::Error;
use tokio::sync::Mutex;

use super::bids::BidCache;
use crate::contracts::{shared, ContractLocation, ContractParty, ContractsError, EntityNameSource};
use crate::market_orders::StructureLocationResolver;
use crate::universe_graph::UniverseJumpGraph;

/// Longer courier routes than this are shown without a jump count.
const MAX_ROUTE_JUMPS: u32 = 200;

#[derive(Debug, Error)]
pub enum PublicContractsError {
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Sde(#[from] SdeError),
    #[error(transparent)]
    Contracts(#[from] ContractsError),
    /// A query the search can't run: the message says why.
    #[error("{0}")]
    Invalid(String),
    #[error("public contract {0} is not known")]
    NotFound(i64),
}

/// A search as the route parsed it, before anything is expanded.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SearchRequest {
    pub region_ids: Vec<i64>,
    /// `None`: item exchanges.
    pub contract_type: Option<ContractType>,
    pub type_ids: Vec<i64>,
    pub type_match: TypeMatch,
    pub group_ids: Vec<i64>,
    pub category_ids: Vec<i64>,
    pub market_group_ids: Vec<i64>,
    pub blueprint: Option<BlueprintFilter>,
    pub min_price: Option<Decimal>,
    pub max_price: Option<Decimal>,
    /// `None`: hide contracts that ask for items.
    pub exclude_wanted: Option<bool>,
    pub location_id: Option<i64>,
    pub near_system_id: Option<i64>,
    pub max_jumps: Option<u8>,
    /// `None`: per unit for an exact type search, reward for couriers, vs
    /// market otherwise.
    pub sort: Option<SearchSort>,
    pub cursor: Option<String>,
}

/// A searched region's index: when its list was last read in full, and how
/// many contracts still wait for their items.
#[derive(Debug, Clone, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RegionCoverage {
    pub region_id: i64,
    pub region_name: Option<String>,
    /// `None` until the first complete read: the region is being indexed.
    pub listed_at: Option<DateTime<Utc>>,
    pub contract_count: i64,
    pub items_pending: i64,
}

/// "Ishtar", "Tritanium ×1,000" or "Ishtar + 14 more".
#[derive(Debug, Clone, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OfferedSummary {
    pub type_id: i64,
    pub type_name: Option<String>,
    /// For a single-type contract.
    pub quantity: Option<i64>,
    /// Other offered lines.
    pub more: u32,
}

#[derive(Debug, Clone, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PublicCourier {
    pub end_location: Option<ContractLocation>,
    /// Shortest route by stargates; `None` when an end has no known system.
    pub route_jumps: Option<u32>,
    pub reward: Option<Decimal>,
    pub collateral: Option<Decimal>,
    pub volume: Option<Decimal>,
    pub reward_per_jump: Option<Decimal>,
    pub reward_per_m3: Option<Decimal>,
    pub days_to_complete: Option<i32>,
}

#[derive(Debug, Clone, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PublicContractRow {
    pub contract_id: i64,
    pub contract_type: ContractType,
    pub region_id: i64,
    pub title: Option<String>,
    /// Issued on behalf of the issuer's corporation: show the corporation.
    pub for_corporation: bool,
    pub issuer: ContractParty,
    pub issuer_corporation: ContractParty,
    pub date_issued: DateTime<Utc>,
    pub date_expired: DateTime<Utc>,
    pub start_location: Option<ContractLocation>,
    /// From the searched near system.
    pub jumps: Option<u8>,
    /// The asking price, or an auction's starting bid.
    pub price: Option<Decimal>,
    pub buyout: Option<Decimal>,
    pub offered: Option<OfferedSummary>,
    /// The issuer wants items in return.
    pub asks_for_items: bool,
    pub price_per_unit: Option<Decimal>,
    /// At ESI's average prices; `None` when a blueprint copy is offered or
    /// nothing is priced.
    pub estimated_value: Option<Decimal>,
    /// `price / estimated_value − 1`: negative is cheaper than the estimate.
    pub vs_market: Option<Decimal>,
    pub offers_blueprint_copy: bool,
    pub unpriced_type_ids: Vec<i64>,
    /// A single-type blueprint contract's attributes.
    pub blueprint: Option<ItemBlueprint>,
    pub courier: Option<PublicCourier>,
}

#[derive(Debug, Clone, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PublicContractSearchPage {
    pub generated_at: DateTime<Utc>,
    pub sort: &'static str,
    pub regions: Vec<RegionCoverage>,
    pub rows: Vec<PublicContractRow>,
    /// Pass back as `cursor` for the next page; `None` on the last one.
    pub next_cursor: Option<String>,
}

pub struct PublicContractsService {
    pub(super) contracts: Arc<dyn PublicContractRepository>,
    pub(super) search: Arc<dyn PublicContractSearchRepository>,
    pub(super) market: Arc<dyn MarketRepository>,
    pub(super) sde: Arc<dyn SdeReadRepository>,
    pub(super) names: Arc<dyn EntityNameSource>,
    pub(super) universe: Arc<UniverseJumpGraph>,
    pub(super) structures: Option<Arc<dyn StructureLocationResolver>>,
    pub(super) transport: Arc<dyn EsiTransport>,
    pub(super) bids: Mutex<BidCache>,
}

/// What a page needs besides its hits: names, locations, graph distances.
pub(super) struct RowContext {
    pub(super) names: HashMap<i64, String>,
    pub(super) type_names: HashMap<i64, String>,
    pub(super) locations: HashMap<i64, ContractLocation>,
    pub(super) jumps: HashMap<i64, u8>,
    pub(super) graph: Option<Arc<JumpGraph>>,
}

impl PublicContractsService {
    #[must_use]
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        contracts: Arc<dyn PublicContractRepository>,
        search: Arc<dyn PublicContractSearchRepository>,
        market: Arc<dyn MarketRepository>,
        sde: Arc<dyn SdeReadRepository>,
        names: Arc<dyn EntityNameSource>,
        universe: Arc<UniverseJumpGraph>,
        transport: Arc<dyn EsiTransport>,
    ) -> Self {
        Self {
            contracts,
            search,
            market,
            sde,
            names,
            universe,
            structures: None,
            transport,
            bids: Mutex::new(BidCache::default()),
        }
    }

    #[must_use]
    pub fn with_structure_resolver(mut self, resolver: Arc<dyn StructureLocationResolver>) -> Self {
        self.structures = Some(resolver);
        self
    }

    /// One page of results. Every searched region is (kept) covered, so the
    /// worker indexes it; a region's first search returns its indexing
    /// state and no rows.
    pub async fn search(
        &self,
        workspace_id: WorkspaceId,
        request: SearchRequest,
        now: DateTime<Utc>,
    ) -> Result<PublicContractSearchPage, PublicContractsError> {
        let mut region_ids = request.region_ids.clone();
        region_ids.sort_unstable();
        region_ids.dedup();
        if region_ids.is_empty() {
            return Err(PublicContractsError::Invalid(
                "Choose at least one region.".to_string(),
            ));
        }
        let contract_type = request.contract_type.unwrap_or(ContractType::ItemExchange);
        if !matches!(
            contract_type,
            ContractType::ItemExchange | ContractType::Auction | ContractType::Courier
        ) {
            return Err(PublicContractsError::Invalid(
                "Search item exchanges, auctions or couriers.".to_string(),
            ));
        }
        let max_jumps = request.max_jumps.unwrap_or(5);
        if max_jumps > MAX_NEAR_JUMPS {
            return Err(PublicContractsError::Invalid(format!(
                "Search at most {MAX_NEAR_JUMPS} jumps away."
            )));
        }
        let type_ids = self.expand_types(&request).await?;
        let sort = request.sort.unwrap_or(match (contract_type, &type_ids) {
            (ContractType::Courier, _) => SearchSort::Price,
            (_, Some(_)) if request.type_match == TypeMatch::Exact => SearchSort::PricePerUnit,
            _ => SearchSort::VsMarket,
        });
        let after = match &request.cursor {
            None => None,
            Some(cursor) => match cursor.parse::<SearchCursor>() {
                Ok(cursor) if cursor.sort == sort => Some(cursor),
                _ => {
                    return Err(PublicContractsError::Invalid(
                        "That page link has expired; search again.".to_string(),
                    ))
                }
            },
        };

        for region_id in &region_ids {
            self.contracts
                .register_region_demand(*region_id, now)
                .await?;
        }

        let graph = self.graph().await?;
        let jumps: HashMap<i64, u8> = match request.near_system_id {
            None => HashMap::new(),
            Some(system) => {
                let Some(graph) = &graph else {
                    return Err(PublicContractsError::Invalid(
                        "Near-system search needs the SDE's stargates; import the SDE first."
                            .to_string(),
                    ));
                };
                graph.jump_distances(system, max_jumps)
            }
        };
        let mut system_ids: Option<Vec<i64>> = request
            .near_system_id
            .map(|_| jumps.keys().copied().collect());
        if let Some(systems) = system_ids.as_mut() {
            systems.sort_unstable();
        }

        // A group with no published types matches nothing.
        let hits = if type_ids.as_ref().is_some_and(Vec::is_empty) {
            Vec::new()
        } else {
            self.search
                .search(
                    &ContractSearch {
                        region_ids: region_ids.clone(),
                        contract_type,
                        type_ids,
                        type_match: request.type_match,
                        blueprint: request.blueprint,
                        min_price: request.min_price,
                        max_price: request.max_price,
                        exclude_wanted: request.exclude_wanted.unwrap_or(true),
                        location_id: request.location_id,
                        system_ids,
                        sort,
                        after,
                        limit: SEARCH_PAGE_SIZE,
                    },
                    now,
                )
                .await?
        };
        let next_cursor = (hits.len() as i64 == SEARCH_PAGE_SIZE)
            .then(|| hits.last())
            .flatten()
            .map(|last| {
                SearchCursor {
                    sort,
                    key: last.sort_key,
                    contract_id: last.contract.contract_id,
                }
                .to_string()
            });

        let covered: Vec<CoveredRegion> = self
            .contracts
            .covered_regions(now)
            .await?
            .into_iter()
            .filter(|region| region_ids.contains(&region.region_id))
            .collect();
        let context = self
            .row_context(workspace_id, &hits, &region_ids, jumps, graph)
            .await?;
        Ok(PublicContractSearchPage {
            generated_at: now,
            sort: sort.as_str(),
            regions: region_ids
                .iter()
                .map(|region_id| {
                    let covered = covered.iter().find(|r| r.region_id == *region_id);
                    RegionCoverage {
                        region_id: *region_id,
                        region_name: context.names.get(region_id).cloned(),
                        listed_at: covered.and_then(|region| region.listed_at),
                        contract_count: covered.map_or(0, |region| region.contracts),
                        items_pending: covered.map_or(0, |region| region.items_pending),
                    }
                })
                .collect(),
            rows: hits.iter().map(|hit| row(hit, &context)).collect(),
            next_cursor,
        })
    }

    /// Every region being searched, with its index state, for the picker.
    pub async fn regions(
        &self,
        now: DateTime<Utc>,
    ) -> Result<Vec<RegionCoverage>, PublicContractsError> {
        let covered = self.contracts.covered_regions(now).await?;
        let ids: Vec<i64> = covered.iter().map(|region| region.region_id).collect();
        let names = if ids.is_empty() {
            HashMap::new()
        } else {
            self.names.entity_names(&ids).await
        };
        Ok(covered
            .into_iter()
            .map(|region| RegionCoverage {
                region_name: names.get(&region.region_id).cloned(),
                region_id: region.region_id,
                listed_at: region.listed_at,
                contract_count: region.contracts,
                items_pending: region.items_pending,
            })
            .collect())
    }

    /// Explicit types plus every published type of the groups, categories
    /// and market groups. `None` when the query names none of them.
    async fn expand_types(
        &self,
        request: &SearchRequest,
    ) -> Result<Option<Vec<i64>>, PublicContractsError> {
        if request.type_ids.is_empty()
            && request.group_ids.is_empty()
            && request.category_ids.is_empty()
            && request.market_group_ids.is_empty()
        {
            return Ok(None);
        }
        let mut types: BTreeSet<i64> = request.type_ids.iter().copied().collect();
        if !request.group_ids.is_empty() || !request.category_ids.is_empty() {
            types.extend(
                self.sde
                    .published_type_ids_in(&request.group_ids, &request.category_ids)
                    .await?,
            );
        }
        for market_group in &request.market_group_ids {
            types.extend(
                self.sde
                    .list_market_group_subtree_item_ids(*market_group)
                    .await?
                    .into_iter()
                    .map(|candidate| candidate.type_id),
            );
        }
        Ok(Some(types.into_iter().collect()))
    }

    /// The universe graph, or `None` without stargates.
    pub(super) async fn graph(&self) -> Result<Option<Arc<JumpGraph>>, PublicContractsError> {
        Ok(self
            .universe
            .graph()
            .await?
            .filter(|graph| !graph.is_empty()))
    }

    /// Names (parties, regions, systems the SDE didn't name), type names
    /// and locations for `hits`, in one batch each.
    pub(super) async fn row_context(
        &self,
        workspace_id: WorkspaceId,
        hits: &[SearchHit],
        region_ids: &[i64],
        jumps: HashMap<i64, u8>,
        graph: Option<Arc<JumpGraph>>,
    ) -> Result<RowContext, PublicContractsError> {
        let location_ids: BTreeSet<i64> = hits
            .iter()
            .flat_map(|hit| [hit.contract.start_location_id, hit.contract.end_location_id])
            .flatten()
            .collect();
        let mut locations = shared::locations(
            &*self.sde,
            &*self.market,
            self.structures.as_deref(),
            workspace_id,
            &location_ids,
        )
        .await?;
        let systems: Vec<i64> = locations
            .values()
            .filter_map(|location| location.solar_system_id)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let security = if systems.is_empty() {
            HashMap::new()
        } else {
            self.sde.system_security(&systems).await?
        };

        let mut name_ids: BTreeSet<i64> = region_ids.iter().copied().collect();
        for hit in hits {
            name_ids.insert(hit.contract.issuer_id);
            name_ids.insert(hit.contract.issuer_corporation_id);
        }
        for location in locations.values() {
            if let (Some(system), None) = (location.solar_system_id, &location.solar_system_name) {
                name_ids.insert(system);
            }
        }
        let name_ids: Vec<i64> = name_ids.into_iter().collect();
        let names = self.names.entity_names(&name_ids).await;
        for location in locations.values_mut() {
            if let Some(system) = location.solar_system_id {
                if location.solar_system_name.is_none() {
                    location.solar_system_name = names.get(&system).cloned();
                }
                location.security = security.get(&system).copied();
            }
        }

        let type_ids: Vec<i64> = hits
            .iter()
            .filter_map(|hit| hit.first_offered_type_id)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let type_names = if type_ids.is_empty() {
            HashMap::new()
        } else {
            self.sde.type_names(&type_ids).await?.into_iter().collect()
        };
        Ok(RowContext {
            names,
            type_names,
            locations,
            jumps,
            graph,
        })
    }
}

/// ISK to the cent, without trailing zeros.
pub(super) fn isk(value: Decimal) -> Decimal {
    value.round_dp(2).normalize()
}

fn party(id: i64, context: &RowContext) -> ContractParty {
    ContractParty {
        id,
        name: context.names.get(&id).cloned(),
        mine: false,
    }
}

/// One result row from its hit.
pub(super) fn row(hit: &SearchHit, context: &RowContext) -> PublicContractRow {
    let contract = &hit.contract;
    let location = |id: Option<i64>| id.and_then(|id| context.locations.get(&id)).cloned();
    let start_location = location(contract.start_location_id);
    let courier = (contract.contract_type == ContractType::Courier).then(|| {
        let end_location = location(contract.end_location_id);
        let route_jumps = match (
            &context.graph,
            start_location.as_ref().and_then(|l| l.solar_system_id),
            end_location.as_ref().and_then(|l| l.solar_system_id),
        ) {
            (Some(graph), Some(from), Some(to)) => graph
                .shortest_route(from, to, MAX_ROUTE_JUMPS)
                .map(|route| route.jumps),
            _ => None,
        };
        let per = |divisor: Option<Decimal>| {
            contract
                .reward
                .zip(divisor.filter(|divisor| *divisor > Decimal::ZERO))
                .map(|(reward, divisor)| (reward / divisor).round_dp(2).normalize())
        };
        PublicCourier {
            route_jumps,
            reward: contract.reward,
            collateral: contract.collateral,
            volume: contract.volume,
            reward_per_jump: per(route_jumps.map(Decimal::from)),
            reward_per_m3: per(contract.volume),
            days_to_complete: contract.days_to_complete,
            end_location,
        }
    });
    let offered = hit.first_offered_type_id.map(|type_id| OfferedSummary {
        type_id,
        type_name: context.type_names.get(&type_id).cloned(),
        quantity: hit.offered_quantity,
        more: u32::try_from(hit.offered_lines.saturating_sub(1)).unwrap_or(u32::MAX),
    });
    let price_per_unit = contract
        .price
        .zip(hit.offered_quantity.filter(|quantity| *quantity > 0))
        .map(|(price, quantity)| (price / Decimal::from(quantity)).round_dp(2).normalize());
    let vs_market = contract
        .price
        .zip(hit.estimated_value.filter(|value| *value > Decimal::ZERO))
        .map(|(price, value)| (price / value - Decimal::ONE).round_dp(4).normalize());
    PublicContractRow {
        contract_id: contract.contract_id,
        contract_type: contract.contract_type,
        region_id: contract.region_id,
        title: contract.title.clone(),
        for_corporation: contract.for_corporation,
        issuer: party(contract.issuer_id, context),
        issuer_corporation: party(contract.issuer_corporation_id, context),
        date_issued: contract.date_issued,
        date_expired: contract.date_expired,
        jumps: hit
            .start_system_id
            .and_then(|system| context.jumps.get(&system).copied()),
        start_location,
        price: contract.price,
        buyout: contract.buyout,
        offered,
        asks_for_items: hit.wanted_lines > 0,
        price_per_unit,
        estimated_value: hit.estimated_value.map(isk),
        vs_market,
        offers_blueprint_copy: hit.offers_blueprint_copy,
        unpriced_type_ids: hit.unpriced_type_ids.clone(),
        blueprint: hit.single_type_id.and(hit.first_offered_blueprint),
        courier,
    }
}

#[cfg(test)]
pub(super) mod tests;
