//! The workspace's shopping list. See `docs/implementation/shopping-list.md`.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, patch, post, put};
use axum::{Json, Router};
use iskworks_app::ShoppingListView;
use iskworks_core::fitting::FitId;
use iskworks_core::shopping_list::{
    NewShoppingEntry, ShoppingEntryId, ShoppingLine, ShoppingListSettings,
};
use iskworks_core::{BuildId, MarketScope};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::routes::fittings::register_price_coverage;
use crate::{workspace_context, ApiError, AppState};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LineRequest {
    type_id: i64,
    quantity: u64,
}

fn lines(requests: Vec<LineRequest>) -> Vec<ShoppingLine> {
    requests
        .into_iter()
        .map(|line| ShoppingLine {
            type_id: line.type_id,
            quantity: line.quantity,
        })
        .collect()
}

#[derive(Debug, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
enum AddEntryRequest {
    Build {
        build_id: BuildId,
    },
    Fit {
        fit_id: FitId,
        quantity: u64,
    },
    /// `lines` are what one attempt needs.
    Invention {
        label: String,
        attempts: u64,
        lines: Vec<LineRequest>,
    },
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct AddEntryResponse {
    entry_id: ShoppingEntryId,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ListedBuildsResponse {
    build_ids: Vec<BuildId>,
}

#[derive(Debug, Deserialize)]
struct QuantityRequest {
    quantity: u64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SettingsRequest {
    /// Null for the workspace's default market.
    market: Option<MarketScope>,
    include_epics: bool,
}

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route("/api/shopping-list", get(view_list).delete(clear_list))
        .route("/api/shopping-list/builds", get(listed_builds))
        .route("/api/shopping-list/entries", post(add_entry))
        .route(
            "/api/shopping-list/entries/:id",
            patch(set_quantity).delete(remove_entry),
        )
        .route("/api/shopping-list/items", post(add_items))
        .route("/api/shopping-list/items/:type_id", put(set_item))
        .route("/api/shopping-list/settings", put(save_settings))
}

async fn view_list(State(state): State<AppState>) -> Result<Json<ShoppingListView>, ApiError> {
    let (workspace_id, owner_id) = workspace_context(&state).await?;
    let default_market = state.workspace_default_market_scope(workspace_id).await?;
    let view = state
        .shopping_list_service()?
        .view(workspace_id, owner_id, default_market)
        .await?;
    // Keeps what is left to buy priced from now on, and what is on order
    // compared with other buyers.
    let items = view
        .items
        .iter()
        .filter(|item| item.to_buy + item.on_order > 0)
        .map(|item| (item.type_id, item.name.clone()))
        .collect();
    register_price_coverage(&state, workspace_id, view.market.scope, items);
    Ok(Json(view))
}

/// Which Builds are on the list, without working out what they need.
async fn listed_builds(
    State(state): State<AppState>,
) -> Result<Json<ListedBuildsResponse>, ApiError> {
    let (workspace_id, _) = workspace_context(&state).await?;
    let build_ids = state
        .shopping_list_service()?
        .listed_builds(workspace_id)
        .await?;
    Ok(Json(ListedBuildsResponse { build_ids }))
}

async fn clear_list(State(state): State<AppState>) -> Result<StatusCode, ApiError> {
    let (workspace_id, _) = workspace_context(&state).await?;
    state.shopping_list_service()?.clear(workspace_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn add_entry(
    State(state): State<AppState>,
    Json(request): Json<AddEntryRequest>,
) -> Result<(StatusCode, Json<AddEntryResponse>), ApiError> {
    let (workspace_id, _) = workspace_context(&state).await?;
    let service = state.shopping_list_service()?;
    let entry_id = match request {
        AddEntryRequest::Build { build_id } => service.add_build(workspace_id, build_id).await?,
        AddEntryRequest::Fit { fit_id, quantity } => {
            service.add_fit(workspace_id, fit_id, quantity).await?
        }
        AddEntryRequest::Invention {
            label,
            attempts,
            lines: per_attempt,
        } => {
            let entry = NewShoppingEntry {
                label,
                quantity: attempts,
                lines: lines(per_attempt),
            };
            service.add_invention(workspace_id, entry).await?
        }
    };
    Ok((StatusCode::CREATED, Json(AddEntryResponse { entry_id })))
}

async fn set_quantity(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
    Json(request): Json<QuantityRequest>,
) -> Result<StatusCode, ApiError> {
    let (workspace_id, _) = workspace_context(&state).await?;
    state
        .shopping_list_service()?
        .set_quantity(workspace_id, ShoppingEntryId(id), request.quantity)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn remove_entry(
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    let (workspace_id, _) = workspace_context(&state).await?;
    state
        .shopping_list_service()?
        .remove_entry(workspace_id, ShoppingEntryId(id))
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn add_items(
    State(state): State<AppState>,
    Json(request): Json<Vec<LineRequest>>,
) -> Result<StatusCode, ApiError> {
    let (workspace_id, _) = workspace_context(&state).await?;
    state
        .shopping_list_service()?
        .add_items(workspace_id, lines(request))
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Sets a loose item's quantity; 0 removes it.
async fn set_item(
    State(state): State<AppState>,
    Path(type_id): Path<i64>,
    Json(request): Json<QuantityRequest>,
) -> Result<StatusCode, ApiError> {
    let (workspace_id, _) = workspace_context(&state).await?;
    state
        .shopping_list_service()?
        .set_item(workspace_id, type_id, request.quantity)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn save_settings(
    State(state): State<AppState>,
    Json(request): Json<SettingsRequest>,
) -> Result<StatusCode, ApiError> {
    let (workspace_id, _) = workspace_context(&state).await?;
    let settings = ShoppingListSettings {
        market: request.market,
        include_epics: request.include_epics,
    };
    state
        .shopping_list_service()?
        .save_settings(workspace_id, settings)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
