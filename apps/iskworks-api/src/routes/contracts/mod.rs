//! The Contracts page: every contract the workspace's characters are part
//! of, valued at the workspace's default market scope; and public contract
//! search (`search.rs`).

mod search;

use axum::extract::{Path, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::Utc;
use iskworks_app::{CharacterSyncOutcome, ContractDetail, ContractsOverview};
use iskworks_core::{CharacterConnectionReader, CharacterSourceKind, ConnectedCharacterId};
use serde::Serialize;

use crate::{workspace_context, ApiError, AppState};

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route("/api/contracts", get(get_contracts))
        .route("/api/contracts/refresh", post(refresh_contracts))
        .route("/api/contracts/:contract_id", get(get_contract))
        .merge(search::router())
}

async fn get_contracts(State(state): State<AppState>) -> Result<Json<ContractsOverview>, ApiError> {
    let (workspace_id, owner_id) = workspace_context(&state).await?;
    let scope = state.workspace_default_market_scope(workspace_id).await?;
    Ok(Json(
        state
            .contracts_service()?
            .overview(workspace_id, owner_id, scope, Utc::now())
            .await?,
    ))
}

/// 404 unless one of this workspace's characters is part of the contract.
async fn get_contract(
    State(state): State<AppState>,
    Path(contract_id): Path<i64>,
) -> Result<Json<ContractDetail>, ApiError> {
    let (workspace_id, owner_id) = workspace_context(&state).await?;
    let scope = state.workspace_default_market_scope(workspace_id).await?;
    Ok(Json(
        state
            .contracts_service()?
            .detail(workspace_id, owner_id, scope, contract_id, Utc::now())
            .await?,
    ))
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ContractsRefreshOutcome {
    connection_id: ConnectedCharacterId,
    character_name: String,
    outcome: CharacterSyncOutcome,
}

/// Syncs every character's due sources, as the character page's "sync
/// now" does: contracts that synced within their 15-minute cache window
/// are skipped, which is the rate limit.
async fn refresh_contracts(
    State(state): State<AppState>,
) -> Result<Json<Vec<ContractsRefreshOutcome>>, ApiError> {
    let (workspace_id, _) = workspace_context(&state).await?;
    let sync = state.character_sync_service()?;
    let connections = state
        .esi_repository()?
        .list_connections(workspace_id)
        .await?;
    // Characters sync side by side: one after another, five characters'
    // due sources took over 20 seconds.
    let mut syncs = tokio::task::JoinSet::new();
    for (index, connection) in connections.into_iter().enumerate() {
        let sync = sync.clone();
        syncs.spawn(async move {
            // A manual request with its own lifecycle: never cancelled.
            let cancel = tokio_util::sync::CancellationToken::new();
            let outcome = sync
                .sync_connection(connection.id, &cancel)
                .await
                .into_iter()
                .find(|(kind, _)| *kind == CharacterSourceKind::Contracts)
                .map_or(CharacterSyncOutcome::Skipped, |(_, outcome)| outcome);
            (
                index,
                ContractsRefreshOutcome {
                    connection_id: connection.id,
                    character_name: connection.character_name,
                    outcome,
                },
            )
        });
    }
    let mut outcomes: Vec<(usize, ContractsRefreshOutcome)> = Vec::new();
    while let Some(joined) = syncs.join_next().await {
        match joined {
            Ok(outcome) => outcomes.push(outcome),
            Err(error) => tracing::warn!(%error, "contracts refresh task failed"),
        }
    }
    outcomes.sort_by_key(|(index, _)| *index);
    let outcomes: Vec<ContractsRefreshOutcome> =
        outcomes.into_iter().map(|(_, outcome)| outcome).collect();
    Ok(Json(outcomes))
}
