//! Planetary › Planner: planets around a home system, the readings the
//! player enters for them, the product ranking, and the planets to use for
//! the products they picked.

use std::collections::BTreeMap;

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use iskworks_app::{
    DensityWriteDto, PlanetSettingsWriteDto, PlannerCharacterSkillsDto, PlannerPlanetsDto,
    PlannerProductDto, PlannerRankingDto, PlannerScenarioDto, PlannerSolutionDto,
    RecommendationsDto,
};
use iskworks_core::{MarketScope, WorkspaceId};
use serde::Deserialize;

use super::planetary::register_coverage;
use crate::{workspace_context, ApiError, AppState};

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route("/api/planetary/planner/planets", get(planets))
        .route("/api/planetary/planner/products", get(products))
        .route("/api/planetary/planner/characters", get(characters))
        .route("/api/planetary/planner/densities", put(put_densities))
        .route(
            "/api/planetary/planner/planet-settings",
            put(put_planet_settings),
        )
        .route("/api/planetary/planner/rank", post(rank))
        .route("/api/planetary/planner/recommend", post(recommend))
        .route("/api/planetary/planner/solve", post(solve))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PlanetsQuery {
    system_id: i64,
    #[serde(default)]
    radius: u8,
}

async fn planets(
    State(state): State<AppState>,
    Query(query): Query<PlanetsQuery>,
) -> Result<Json<PlannerPlanetsDto>, ApiError> {
    let (workspace_id, _) = workspace_context(&state).await?;
    Ok(Json(
        state
            .pi_planner_service()?
            .planets(workspace_id, query.system_id, query.radius)
            .await?,
    ))
}

async fn products(State(state): State<AppState>) -> Result<Json<Vec<PlannerProductDto>>, ApiError> {
    workspace_context(&state).await?;
    Ok(Json(state.pi_planner_service()?.products().await?))
}

async fn characters(
    State(state): State<AppState>,
) -> Result<Json<Vec<PlannerCharacterSkillsDto>>, ApiError> {
    let (workspace_id, _) = workspace_context(&state).await?;
    Ok(Json(
        state.pi_planner_service()?.characters(workspace_id).await?,
    ))
}

async fn put_densities(
    State(state): State<AppState>,
    Json(writes): Json<Vec<DensityWriteDto>>,
) -> Result<StatusCode, ApiError> {
    let (workspace_id, _) = workspace_context(&state).await?;
    state
        .pi_planner_service()?
        .save_densities(workspace_id, writes)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn put_planet_settings(
    State(state): State<AppState>,
    Json(writes): Json<Vec<PlanetSettingsWriteDto>>,
) -> Result<StatusCode, ApiError> {
    let (workspace_id, _) = workspace_context(&state).await?;
    state
        .pi_planner_service()?
        .save_planet_settings(workspace_id, writes)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The market the scenario names, or the workspace's default one.
async fn scenario_market(
    state: &AppState,
    workspace_id: WorkspaceId,
    scenario: &PlannerScenarioDto,
) -> Result<MarketScope, ApiError> {
    match scenario.market {
        Some(market) => Ok(market),
        None => state.workspace_default_market_scope(workspace_id).await,
    }
}

async fn rank(
    State(state): State<AppState>,
    Json(scenario): Json<PlannerScenarioDto>,
) -> Result<Json<PlannerRankingDto>, ApiError> {
    let (workspace_id, _) = workspace_context(&state).await?;
    let scope = scenario_market(&state, workspace_id, &scenario).await?;
    let ranking = state
        .pi_planner_service()?
        .rank(workspace_id, scope, scenario)
        .await?;
    // Every product, ranked or not: an unpriced one is out of reach only
    // until the market worker covers it.
    let items: BTreeMap<i64, String> = ranking
        .ranked
        .iter()
        .map(|product| (product.type_id, product.name.clone()))
        .chain(
            ranking
                .out_of_reach
                .iter()
                .map(|product| (product.type_id, product.name.clone())),
        )
        .collect();
    register_coverage(&state, workspace_id, scope, items);
    Ok(Json(ranking))
}

async fn recommend(
    State(state): State<AppState>,
    Json(scenario): Json<PlannerScenarioDto>,
) -> Result<Json<RecommendationsDto>, ApiError> {
    let (workspace_id, _) = workspace_context(&state).await?;
    Ok(Json(
        state
            .pi_planner_service()?
            .recommend(workspace_id, scenario)
            .await?,
    ))
}

async fn solve(
    State(state): State<AppState>,
    Json(scenario): Json<PlannerScenarioDto>,
) -> Result<Json<PlannerSolutionDto>, ApiError> {
    let (workspace_id, _) = workspace_context(&state).await?;
    let scope = scenario_market(&state, workspace_id, &scenario).await?;
    let solution = state
        .pi_planner_service()?
        .solve(workspace_id, scope, scenario)
        .await?;
    let items: BTreeMap<i64, String> = iskworks_app::pi_planner_traded_types(&solution)
        .into_iter()
        .map(|entry| (entry.type_id, entry.name))
        .collect();
    register_coverage(&state, workspace_id, scope, items);
    Ok(Json(solution))
}
