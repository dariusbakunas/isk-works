//! Public contract search (spec §5): `GET /api/contracts/search`, one
//! contract's detail and the covered regions for the region picker.

use axum::extract::{Path, Query, State};
use axum::routing::get;
use axum::{Json, Router};
use chrono::Utc;
use iskworks_app::{PublicContractDetail, PublicContractSearchPage, RegionCoverage, SearchRequest};
use iskworks_core::contracts::ContractType;
use iskworks_core::public_contract::{BlueprintFilter, BlueprintKind, SearchSort, TypeMatch};
use iskworks_core::StoreError;
use rust_decimal::Decimal;
use serde::Deserialize;

use crate::{workspace_context, ApiError, AppState};

pub(super) fn router() -> Router<AppState> {
    Router::new()
        .route("/api/contracts/search", get(search_contracts))
        .route("/api/contracts/public/regions", get(covered_regions))
        .route(
            "/api/contracts/public/:contract_id",
            get(get_public_contract),
        )
}

/// Lists are comma-separated (`region=10000002,10000043`).
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SearchParams {
    region: Option<String>,
    contract_type: Option<String>,
    #[serde(rename = "type")]
    type_ids: Option<String>,
    #[serde(rename = "match")]
    type_match: Option<String>,
    group: Option<String>,
    category: Option<String>,
    market_group: Option<String>,
    /// `bpc`, `bpo` or `any`.
    blueprint: Option<String>,
    min_me: Option<i32>,
    min_te: Option<i32>,
    min_runs: Option<i32>,
    min_price: Option<String>,
    max_price: Option<String>,
    exclude_wanted: Option<bool>,
    location: Option<i64>,
    near_system: Option<i64>,
    max_jumps: Option<u8>,
    sort: Option<String>,
    cursor: Option<String>,
}

fn invalid(message: impl Into<String>) -> ApiError {
    ApiError::Store(StoreError::Validation(message.into()))
}

fn ids(value: Option<&str>, name: &str) -> Result<Vec<i64>, ApiError> {
    value
        .unwrap_or("")
        .split(',')
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(|id| {
            id.parse::<i64>()
                .ok()
                .filter(|id| *id > 0)
                .ok_or_else(|| invalid(format!("{name} must be a list of IDs.")))
        })
        .collect()
}

fn price(value: Option<&str>, name: &str) -> Result<Option<Decimal>, ApiError> {
    value
        .map(|value| {
            value
                .parse::<Decimal>()
                .ok()
                .filter(|price| *price >= Decimal::ZERO)
                .ok_or_else(|| invalid(format!("{name} must be an amount of ISK.")))
        })
        .transpose()
}

impl SearchParams {
    fn into_request(self) -> Result<SearchRequest, ApiError> {
        let contract_type = match self.contract_type.as_deref() {
            None => None,
            Some("item_exchange") => Some(ContractType::ItemExchange),
            Some("auction") => Some(ContractType::Auction),
            Some("courier") => Some(ContractType::Courier),
            Some(_) => {
                return Err(invalid(
                    "contractType must be item_exchange, auction or courier.",
                ))
            }
        };
        let type_match = match self.type_match.as_deref() {
            None | Some("exact") => TypeMatch::Exact,
            Some("contains") => TypeMatch::Contains,
            Some(_) => return Err(invalid("match must be exact or contains.")),
        };
        let kind = match self.blueprint.as_deref() {
            None | Some("any") => BlueprintKind::Any,
            Some("bpc") => BlueprintKind::Copy,
            Some("bpo") => BlueprintKind::Original,
            Some(_) => return Err(invalid("blueprint must be bpc, bpo or any.")),
        };
        let blueprint = (self.blueprint.is_some()
            || self.min_me.is_some()
            || self.min_te.is_some()
            || self.min_runs.is_some())
        .then_some(BlueprintFilter {
            kind,
            min_material_efficiency: self.min_me,
            min_time_efficiency: self.min_te,
            min_runs: self.min_runs,
        });
        let sort = self
            .sort
            .as_deref()
            .map(|sort| {
                SearchSort::parse(sort).ok_or_else(|| {
                    invalid("sort must be price, pricePerUnit, vsMarket, issued or expires.")
                })
            })
            .transpose()?;
        Ok(SearchRequest {
            region_ids: ids(self.region.as_deref(), "region")?,
            contract_type,
            type_ids: ids(self.type_ids.as_deref(), "type")?,
            type_match,
            group_ids: ids(self.group.as_deref(), "group")?,
            category_ids: ids(self.category.as_deref(), "category")?,
            market_group_ids: ids(self.market_group.as_deref(), "marketGroup")?,
            blueprint,
            min_price: price(self.min_price.as_deref(), "minPrice")?,
            max_price: price(self.max_price.as_deref(), "maxPrice")?,
            exclude_wanted: self.exclude_wanted,
            location_id: self.location,
            near_system_id: self.near_system,
            max_jumps: self.max_jumps,
            sort,
            cursor: self.cursor,
        })
    }
}

/// One page of public contracts. Searching a region keeps the worker
/// indexing it; a first search shows the region as being indexed.
async fn search_contracts(
    State(state): State<AppState>,
    params: Result<Query<SearchParams>, axum::extract::rejection::QueryRejection>,
) -> Result<Json<PublicContractSearchPage>, ApiError> {
    let Query(params) = params.map_err(|rejection| invalid(rejection.body_text()))?;
    let request = params.into_request()?;
    let (workspace_id, _) = workspace_context(&state).await?;
    Ok(Json(
        state
            .public_contracts_service()?
            .search(workspace_id, request, Utc::now())
            .await?,
    ))
}

async fn covered_regions(
    State(state): State<AppState>,
) -> Result<Json<Vec<RegionCoverage>>, ApiError> {
    workspace_context(&state).await?;
    Ok(Json(
        state
            .public_contracts_service()?
            .regions(Utc::now())
            .await?,
    ))
}

/// 404 for a contract never seen, or gone and pruned.
async fn get_public_contract(
    State(state): State<AppState>,
    Path(contract_id): Path<i64>,
) -> Result<Json<PublicContractDetail>, ApiError> {
    let (workspace_id, _) = workspace_context(&state).await?;
    let scope = state.workspace_default_market_scope(workspace_id).await?;
    Ok(Json(
        state
            .public_contracts_service()?
            .detail(workspace_id, scope, contract_id, Utc::now())
            .await?,
    ))
}
