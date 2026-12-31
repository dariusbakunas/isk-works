//! One file per tool: its input, its answer, and the mapping from the
//! service behind the matching page.

pub(super) mod build_plan;
pub(super) mod inventory;
pub(super) mod jobs;
pub(super) mod market_orders;
pub(super) mod overview;

use rmcp::handler::server::router::tool::ToolRouter;

use super::McpServer;

/// The order `tools/list` uses. Keep it stable: clients cache the list.
pub(super) const NAMES: &[&str] = &[
    "get_overview",
    "list_jobs",
    "list_market_orders",
    "get_inventory",
    "get_build_plan",
];

pub(super) fn router() -> ToolRouter<McpServer> {
    McpServer::overview_router()
        + McpServer::jobs_router()
        + McpServer::market_orders_router()
        + McpServer::inventory_router()
        + McpServer::build_plan_router()
}
