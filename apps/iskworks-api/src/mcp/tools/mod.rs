//! One file per tool: its input, its answer, and the mapping from the
//! service behind the matching page.

pub(super) mod blueprints;
pub(super) mod build_plan;
pub(super) mod finances;
pub(super) mod inventory;
pub(super) mod item;
pub(super) mod jobs;
pub(super) mod market_orders;
pub(super) mod opportunities;
pub(super) mod overview;
pub(super) mod planets;
pub(super) mod skills;
pub(super) mod tickets;

use rmcp::handler::server::router::tool::ToolRouter;

use iskworks_core::{MarketScope, WorkspaceId};

use super::McpServer;
use crate::{ApiError, AppState};

/// The order `tools/list` uses. Keep it stable: clients cache the list.
pub(super) const NAMES: &[&str] = &[
    "get_overview",
    "list_jobs",
    "list_market_orders",
    "get_inventory",
    "get_build_plan",
    "find_opportunities",
    "get_skills",
    "lookup_item",
    "get_planets",
    "list_tickets",
    "list_blueprints",
    "get_finances",
];

pub(super) fn router() -> ToolRouter<McpServer> {
    McpServer::overview_router()
        + McpServer::jobs_router()
        + McpServer::market_orders_router()
        + McpServer::inventory_router()
        + McpServer::build_plan_router()
        + McpServer::opportunities_router()
        + McpServer::skills_router()
        + McpServer::item_router()
        + McpServer::planets_router()
        + McpServer::tickets_router()
        + McpServer::blueprints_router()
        + McpServer::finances_router()
}

/// The market the user prices things at, and its name when known.
async fn default_market(
    state: &AppState,
    workspace_id: WorkspaceId,
) -> Result<(MarketScope, Option<String>), ApiError> {
    let scope = state.workspace_default_market_scope(workspace_id).await?;
    let name = match scope.location_id {
        Some(location_id) => state
            .market_repository()?
            .resolve_order_location_names(workspace_id, &[location_id])
            .await?
            .remove(&location_id),
        None => None,
    };
    Ok((scope, name))
}
