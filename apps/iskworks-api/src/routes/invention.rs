use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::Utc;
use iskworks_app::{InventionProductSearch, InventionQuoteCommand, InventionQuoteResponse};
use iskworks_core::order::{NewTicket, OrderError, Ticket, TicketId, TicketKind};
use iskworks_core::ConnectedCharacterId;
use serde::Deserialize;

use crate::routes::fittings::register_price_coverage;
use crate::{workspace_context, ApiError, AppState};

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route("/api/invention/products", get(search_products))
        .route("/api/invention/quote", post(quote))
        .route("/api/invention/tickets", post(create_ticket))
}

#[derive(Debug, Deserialize)]
struct SearchParams {
    #[serde(default)]
    query: String,
}

/// Items whose blueprint can be invented, matched on the item's name.
async fn search_products(
    State(state): State<AppState>,
    Query(params): Query<SearchParams>,
) -> Result<Json<InventionProductSearch>, ApiError> {
    let _ = workspace_context(&state).await?;
    Ok(Json(
        state
            .invention_service()?
            .search_products(&params.query)
            .await?,
    ))
}

/// "No decryptor" and every decryptor compared for one product. A read: it
/// is a `POST` only for its body. The types it priced are registered with
/// the market worker, so a missing price is there on a later load.
async fn quote(
    State(state): State<AppState>,
    Json(command): Json<InventionQuoteCommand>,
) -> Result<Json<InventionQuoteResponse>, ApiError> {
    let (workspace_id, _) = workspace_context(&state).await?;
    let scope = state.workspace_default_market_scope(workspace_id).await?;
    let mut response = state
        .invention_service()?
        .quote(workspace_id, scope, command, Utc::now())
        .await?;
    register_price_coverage(
        &state,
        workspace_id,
        scope,
        std::mem::take(&mut response.priced_types),
    );
    Ok(Json(response))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreateInventionTicketRequest {
    /// The inputs the page quoted with. The ticket's figures come from
    /// running that quote again here, never from the client.
    quote: InventionQuoteCommand,
    /// The option to freeze; absent for "no decryptor".
    #[serde(default)]
    decryptor_type_id: Option<i64>,
    attempts: u64,
    #[serde(default)]
    notes: String,
    #[serde(default)]
    assignee_character_id: Option<uuid::Uuid>,
}

/// Creates a standalone Invention ticket from one option of a quote. It
/// has its own route, apart from `POST /api/tickets`, because it is created
/// from a quote's inputs and belongs to no Epic.
async fn create_ticket(
    State(state): State<AppState>,
    Json(request): Json<CreateInventionTicketRequest>,
) -> Result<(StatusCode, Json<Ticket>), ApiError> {
    let (workspace_id, owner_id) = workspace_context(&state).await?;
    let repository = state.order_repository()?;
    let scope = state.workspace_default_market_scope(workspace_id).await?;
    let plan = state
        .invention_service()?
        .ticket_plan(
            workspace_id,
            scope,
            request.quote,
            request.decryptor_type_id,
            request.attempts,
            Utc::now(),
        )
        .await?;
    register_price_coverage(&state, workspace_id, scope, plan.priced_types);

    let assignee_character_id = request.assignee_character_id.map(ConnectedCharacterId);
    repository
        .verify_ticket_references(workspace_id, None, assignee_character_id, None)
        .await?;
    let attempt_cost = plan.snapshot.attempt_cost;
    let estimated_line_total = attempt_cost
        .map(|cost| cost.checked_mul_quantity(plan.attempts))
        .transpose()
        .map_err(|_| OrderError::InvalidQuantity)?;
    let (ticket, _) = repository
        .create_ticket(NewTicket {
            id: TicketId::new(),
            workspace_id,
            owner_id,
            order_id: None,
            kind: TicketKind::Invention,
            type_id: Some(plan.blueprint_type_id),
            captured_name: plan.blueprint_name,
            quantity: Some(plan.attempts),
            source_build_id: None,
            estimated_unit_cost: attempt_cost,
            estimated_line_total,
            market_region_id: None,
            market_location_id: None,
            price_source_id: None,
            notes: request.notes,
            assignee_character_id,
            execution_snapshot: None,
            prerequisites: Vec::new(),
            occurrence_key: None,
            parent_ticket_id: None,
            produced_quantity: None,
            material_component_cost: None,
            own_installation_cost: None,
            total_production_cost: None,
            plan_evidence: None,
            invention_snapshot: Some(plan.snapshot),
        })
        .await?;
    Ok((StatusCode::CREATED, Json(ticket)))
}
