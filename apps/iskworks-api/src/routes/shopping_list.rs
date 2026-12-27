//! The workspace's shopping list. See `docs/implementation/shopping-list.md`.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use iskworks_app::{ListedBuildView, ShoppingListView};
use iskworks_core::fitting::FitId;
use iskworks_core::order::OrderId;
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
    Epic {
        order_id: OrderId,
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
    /// How many items it was missing; 0 when stock covers everything.
    missing: usize,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ListedBuildsResponse {
    builds: Vec<ListedBuildView>,
}

#[derive(Debug, Deserialize)]
struct QuantityRequest {
    quantity: u64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BoughtRequest {
    type_ids: Vec<i64>,
    bought: bool,
}

#[derive(Debug, Deserialize)]
struct SettingsRequest {
    /// Null for the workspace's default market.
    market: Option<MarketScope>,
}

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route("/api/shopping-list", get(view_list).delete(clear_list))
        .route("/api/shopping-list/builds", get(listed_builds))
        .route("/api/shopping-list/entries", post(add_entry))
        .route("/api/shopping-list/entries/:id", delete(remove_entry))
        .route(
            "/api/shopping-list/entries/:id/items/:type_id",
            put(set_line),
        )
        .route("/api/shopping-list/items", post(add_items))
        .route("/api/shopping-list/bought", put(set_bought))
        .route("/api/shopping-list/settings", put(save_settings))
}

async fn view_list(State(state): State<AppState>) -> Result<Json<ShoppingListView>, ApiError> {
    let (workspace_id, _) = workspace_context(&state).await?;
    let default_market = state.workspace_default_market_scope(workspace_id).await?;
    let view = state
        .shopping_list_service()?
        .view(workspace_id, default_market)
        .await?;
    // Keeps what is left to buy priced from now on, and what is on order
    // compared with other buyers.
    let items = view
        .items
        .iter()
        .filter(|item| item.to_buy > 0 || !item.orders.is_empty())
        .map(|item| (item.type_id, item.name.clone()))
        .collect();
    register_price_coverage(&state, workspace_id, view.market.scope, items);
    Ok(Json(view))
}

/// Which Builds are on the list, without pricing anything.
async fn listed_builds(
    State(state): State<AppState>,
) -> Result<Json<ListedBuildsResponse>, ApiError> {
    let (workspace_id, _) = workspace_context(&state).await?;
    let builds = state
        .shopping_list_service()?
        .listed_builds(workspace_id)
        .await?;
    Ok(Json(ListedBuildsResponse { builds }))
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
    let (workspace_id, owner_id) = workspace_context(&state).await?;
    let service = state.shopping_list_service()?;
    let missing = match request {
        AddEntryRequest::Build { build_id } => {
            service.add_build(workspace_id, owner_id, build_id).await?
        }
        AddEntryRequest::Epic { order_id } => {
            service.add_epic(workspace_id, owner_id, order_id).await?
        }
        AddEntryRequest::Fit { fit_id, quantity } => {
            service
                .add_fit(workspace_id, owner_id, fit_id, quantity)
                .await?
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
            service.add_invention(workspace_id, owner_id, entry).await?
        }
    };
    Ok((StatusCode::CREATED, Json(AddEntryResponse { missing })))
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

/// Sets how many of a type to buy for an entry; 0 takes it off.
async fn set_line(
    State(state): State<AppState>,
    Path((id, type_id)): Path<(Uuid, i64)>,
    Json(request): Json<QuantityRequest>,
) -> Result<StatusCode, ApiError> {
    let (workspace_id, _) = workspace_context(&state).await?;
    state
        .shopping_list_service()?
        .set_line(workspace_id, ShoppingEntryId(id), type_id, request.quantity)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Marks everything listed of the types as bought, or not bought.
async fn set_bought(
    State(state): State<AppState>,
    Json(request): Json<BoughtRequest>,
) -> Result<StatusCode, ApiError> {
    let (workspace_id, _) = workspace_context(&state).await?;
    state
        .shopping_list_service()?
        .set_bought(workspace_id, &request.type_ids, request.bought)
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
    };
    state
        .shopping_list_service()?
        .save_settings(workspace_id, settings)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
