use super::*;
use crate::error::{HolderView, InsufficientAvailableDetail, ShortageView};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RecordAcquisitionRequest {
    /// A preview ignores it.
    idempotency_key: uuid::Uuid,
    quantity: u64,
    #[serde(default)]
    unit_cost: Option<String>,
    #[serde(default)]
    location_note: String,
    #[serde(default)]
    note: String,
    #[serde(default)]
    effective_at: Option<chrono::DateTime<Utc>>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RecordAcquisitionResponse {
    recording: TicketInventoryRecording,
    summary: TicketRecordingSummary,
}

fn acquisition_input(
    request: RecordAcquisitionRequest,
) -> Result<RecordAcquisitionInput, ApiError> {
    if request.quantity == 0 {
        return Err(OrderError::InvalidQuantity.into());
    }
    let unit_cost = request
        .unit_cost
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(iskworks_core::Money::parse)
        .transpose()?;
    Ok(RecordAcquisitionInput {
        idempotency_key: request.idempotency_key,
        quantity: request.quantity,
        unit_cost,
        location_note: request.location_note.trim().to_string(),
        note: request.note.trim().to_string(),
        effective_at: request.effective_at.unwrap_or_else(Utc::now),
    })
}

/// What recording this acquisition would do to inventory -- the same body
/// as `record-acquisition`, nothing recorded. `idempotencyKey` is ignored.
pub(super) async fn preview_ticket_acquisition_route(
    State(state): State<AppState>,
    Path(ticket_id): Path<uuid::Uuid>,
    Json(request): Json<RecordAcquisitionRequest>,
) -> Result<Json<iskworks_core::order::RecordingPreview>, ApiError> {
    let (workspace_id, _owner_id) = workspace_context(&state).await?;
    let input = acquisition_input(request)?;
    Ok(Json(
        state
            .order_repository()?
            .preview_ticket_acquisition(workspace_id, TicketId(ticket_id), input)
            .await?,
    ))
}

/// Explicit "I acquired this" recording -- the first explicit
/// inventory-recording action.
/// Posts exactly one `Purchase` for `quantity` and records immutable
/// provenance, in one transaction. **Does not** change the ticket's
/// status, cancel/complete/start it, cascade dependents, or touch any
/// Build/Order/allocation. Idempotent on `idempotencyKey`: a replay posts
/// nothing and returns `200` with the prior recording (`201` on first
/// post).
pub(super) async fn record_ticket_acquisition_route(
    State(state): State<AppState>,
    Path(ticket_id): Path<uuid::Uuid>,
    Json(request): Json<RecordAcquisitionRequest>,
) -> Result<(StatusCode, Json<RecordAcquisitionResponse>), ApiError> {
    let (workspace_id, _owner_id) = workspace_context(&state).await?;
    let input = acquisition_input(request)?;
    let outcome = state
        .order_repository()?
        .record_ticket_acquisition(
            workspace_id,
            iskworks_core::order::TicketId(ticket_id),
            input,
        )
        .await?;
    let status = if outcome.created {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok((
        status,
        Json(RecordAcquisitionResponse {
            recording: outcome.recording,
            summary: outcome.summary,
        }),
    ))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RecordProductionOutputRequest {
    type_id: i64,
    quantity: u64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RecordProductionInputRequest {
    type_id: i64,
    quantity: u64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RecordProductionRequest {
    /// A preview ignores it.
    idempotency_key: uuid::Uuid,
    runs_completed: u64,
    output: RecordProductionOutputRequest,
    inputs: Vec<RecordProductionInputRequest>,
    installation_cost: String,
    #[serde(default)]
    location_note: String,
    #[serde(default)]
    note: String,
    #[serde(default)]
    effective_at: Option<chrono::DateTime<Utc>>,
    /// Epics the user agreed to take reserved stock from, per type, after
    /// a `409 insufficient_available`.
    #[serde(default)]
    take_from: Vec<TakeFromRequest>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct TakeFromRequest {
    order_id: uuid::Uuid,
    type_id: i64,
}

/// `ApiError::InsufficientAvailable` for `shortages`, with each item's
/// name and each holding Epic's display name (one read for all of them).
async fn insufficient_available(
    state: &AppState,
    workspace_id: iskworks_core::WorkspaceId,
    ticket_id: iskworks_core::order::TicketId,
    shortages: Vec<iskworks_core::order::AvailabilityShortage>,
) -> ApiError {
    match shortage_views(state, workspace_id, ticket_id, shortages).await {
        Ok(shortages) => ApiError::InsufficientAvailable(InsufficientAvailableDetail { shortages }),
        Err(error) => error,
    }
}

async fn shortage_views(
    state: &AppState,
    workspace_id: iskworks_core::WorkspaceId,
    ticket_id: iskworks_core::order::TicketId,
    shortages: Vec<iskworks_core::order::AvailabilityShortage>,
) -> Result<Vec<ShortageView>, ApiError> {
    let repository = state.order_repository()?;
    let names: HashMap<i64, String> = repository
        .list_ticket_prerequisites(ticket_id)
        .await?
        .into_iter()
        .map(|prerequisite| (prerequisite.type_id, prerequisite.captured_name))
        .collect();
    let holder_ids: Vec<iskworks_core::order::OrderId> = shortages
        .iter()
        .flat_map(|shortage| shortage.holders.iter().map(|holder| holder.order_id))
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    let holder_names: HashMap<iskworks_core::order::OrderId, String> = repository
        .get_orders(workspace_id, &holder_ids)
        .await?
        .into_iter()
        .map(|order| (order.id, order.display_name))
        .collect();
    Ok(shortages
        .into_iter()
        .map(|shortage| ShortageView {
            type_id: shortage.type_id,
            type_name: names.get(&shortage.type_id).cloned().unwrap_or_default(),
            needed: shortage.needed,
            own: shortage.own,
            free: shortage.free,
            holders: shortage
                .holders
                .into_iter()
                .map(|holder| HolderView {
                    order_id: holder.order_id,
                    // A reservation always names an Epic in this workspace;
                    // the fallback only covers one deleted meanwhile.
                    display_name: holder_names
                        .get(&holder.order_id)
                        .cloned()
                        .unwrap_or_else(|| "Another reservation".to_string()),
                    quantity: holder.quantity,
                })
                .collect(),
        })
        .collect())
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RecordProductionResponse {
    recording: TicketInventoryRecording,
    summary: TicketRecordingSummary,
}

fn production_input(request: RecordProductionRequest) -> Result<RecordProductionInput, ApiError> {
    if request.runs_completed == 0 {
        return Err(OrderError::InvalidQuantity.into());
    }
    if request.inputs.iter().any(|line| line.quantity == 0) {
        return Err(OrderError::InvalidQuantity.into());
    }
    // `Money::parse` rejects a negative value, so `installationCost >= 0`
    // (and `0`) fall out for free.
    let installation_cost = iskworks_core::Money::parse(request.installation_cost.trim())?;
    Ok(RecordProductionInput {
        idempotency_key: request.idempotency_key,
        runs_completed: request.runs_completed,
        output_type_id: request.output.type_id,
        output_quantity: request.output.quantity,
        inputs: request
            .inputs
            .into_iter()
            .map(|line| RecordProductionInputLine {
                type_id: line.type_id,
                quantity: line.quantity,
            })
            .collect(),
        installation_cost,
        location_note: request.location_note.trim().to_string(),
        note: request.note.trim().to_string(),
        effective_at: request.effective_at.unwrap_or_else(Utc::now),
        take_from: request
            .take_from
            .into_iter()
            .map(|take| TakeFrom {
                order_id: iskworks_core::order::OrderId(take.order_id),
                type_id: take.type_id,
            })
            .collect(),
    })
}

/// What recording this production would do to inventory -- the same body
/// as `record-production`, nothing recorded. `idempotencyKey` is ignored;
/// other Epics' reservations answer the same `409 insufficient_available`.
pub(super) async fn preview_ticket_production_route(
    State(state): State<AppState>,
    Path(ticket_id): Path<uuid::Uuid>,
    Json(request): Json<RecordProductionRequest>,
) -> Result<axum::response::Response, ApiError> {
    let (workspace_id, _owner_id) = workspace_context(&state).await?;
    let input = production_input(request)?;
    let ticket_id = TicketId(ticket_id);
    match state
        .order_repository()?
        .preview_ticket_production(workspace_id, ticket_id, input)
        .await
    {
        Ok(preview) => Ok(Json(preview).into_response()),
        Err(OrderError::InsufficientAvailable(shortages)) => {
            Err(insufficient_available(&state, workspace_id, ticket_id, shortages).await)
        }
        Err(error) => Err(error.into()),
    }
}

/// Explicit "I produced this" recording. In one transaction:
/// one `Consumption` per input at the material's current inventory
/// weighted average, then -- when `output.quantity > 0` -- one
/// `ProductionOutput` whose basis is `Σ consumed basis + installationCost`
/// (`Known` quality). **Does not** change the ticket's status, cascade
/// dependents, or touch any Build/Order/allocation. Idempotent on
/// `idempotencyKey` (`200` on replay, `201` on first post).
pub(super) async fn record_ticket_production_route(
    State(state): State<AppState>,
    Path(ticket_id): Path<uuid::Uuid>,
    Json(request): Json<RecordProductionRequest>,
) -> Result<axum::response::Response, ApiError> {
    let (workspace_id, _owner_id) = workspace_context(&state).await?;
    let input = production_input(request)?;
    let ticket_id = iskworks_core::order::TicketId(ticket_id);
    let repository = state.order_repository()?;
    let outcome = match repository
        .record_ticket_production(workspace_id, ticket_id, input)
        .await
    {
        Ok(outcome) => outcome,
        Err(OrderError::InsufficientAvailable(shortages)) => {
            return Err(insufficient_available(&state, workspace_id, ticket_id, shortages).await);
        }
        Err(error) => return Err(error.into()),
    };
    let status = if outcome.created {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok((
        status,
        Json(RecordProductionResponse {
            recording: outcome.recording,
            summary: outcome.summary,
        }),
    )
        .into_response())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RecordInventionRequest {
    /// A preview ignores it.
    idempotency_key: uuid::Uuid,
    /// Attempts this recording covers.
    attempts: u64,
    /// How many of them yielded a copy.
    succeeded: u64,
    /// The decryptor actually used; absent for none. It may differ from
    /// the one the ticket planned.
    #[serde(default)]
    decryptor_type_id: Option<i64>,
    /// What installing the jobs cost.
    job_fees: String,
    /// Anything else the batch cost, e.g. the Tech I copy runs.
    #[serde(default)]
    other_cost: Option<String>,
    #[serde(default)]
    note: String,
}

/// The repository input for `request`: the inputs consumed and the copy
/// yielded come from the ticket's frozen quote and the SDE, never from the
/// client.
async fn invention_input(
    state: &AppState,
    workspace_id: iskworks_core::WorkspaceId,
    ticket_id: TicketId,
    request: RecordInventionRequest,
) -> Result<RecordInventionInput, ApiError> {
    if request.attempts == 0 || request.succeeded > request.attempts {
        return Err(OrderError::InvalidInventionOutcome.into());
    }
    let job_fees = Money::parse(request.job_fees.trim())?;
    let other_cost = match request.other_cost.as_deref().map(str::trim) {
        Some(value) if !value.is_empty() => Money::parse(value)?,
        _ => Money::zero(),
    };
    let ticket = state
        .order_repository()?
        .get_ticket(workspace_id, ticket_id)
        .await?;
    let (Some(snapshot), Some(blueprint_type_id)) = (&ticket.invention_snapshot, ticket.type_id)
    else {
        return Err(OrderError::RecordingRequiresInventionTicket.into());
    };
    let plan = state
        .invention_service()?
        .recording_plan(
            blueprint_type_id,
            snapshot,
            request.decryptor_type_id,
            request.attempts,
        )
        .await?;
    Ok(RecordInventionInput {
        idempotency_key: request.idempotency_key,
        attempts: request.attempts,
        successful_attempts: request.succeeded,
        decryptor_type_id: request.decryptor_type_id,
        copy: plan.copy,
        inputs: plan.inputs,
        job_fees,
        other_cost,
        note: request.note.trim().to_string(),
    })
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct InventionRecordingPreviewResponse {
    /// The datacores and decryptor leaving inventory.
    lines: Vec<iskworks_core::order::RecordingPreviewLine>,
    /// The copy each successful attempt yields.
    copy: iskworks_core::invention::InventedCopy,
    /// Consumed inputs + job fees + other cost.
    total_cost: Money,
    /// `total cost / succeeded`; absent when nothing succeeded.
    cost_per_copy: Option<Money>,
    /// The whole cost when nothing succeeded: no copy carries it.
    written_off_cost: Money,
}

/// What recording this outcome would do -- the same body as
/// `record-invention`, nothing recorded. `idempotencyKey` is ignored.
pub(super) async fn preview_ticket_invention_route(
    State(state): State<AppState>,
    Path(ticket_id): Path<uuid::Uuid>,
    Json(request): Json<RecordInventionRequest>,
) -> Result<axum::response::Response, ApiError> {
    let (workspace_id, _owner_id) = workspace_context(&state).await?;
    let ticket_id = TicketId(ticket_id);
    let input = invention_input(&state, workspace_id, ticket_id, request).await?;
    let (copy, succeeded) = (input.copy, input.successful_attempts);
    let fees = input.job_fees.0 + input.other_cost.0;
    let preview = match state
        .order_repository()?
        .preview_ticket_invention(workspace_id, ticket_id, input)
        .await
    {
        Ok(preview) => preview,
        Err(OrderError::InsufficientAvailable(shortages)) => {
            return Err(insufficient_available(&state, workspace_id, ticket_id, shortages).await);
        }
        Err(error) => return Err(error.into()),
    };
    let consumed: rust_decimal::Decimal = preview
        .lines
        .iter()
        .map(|line| line.current.total_historical_cost.0 - line.resulting.total_historical_cost.0)
        .sum();
    let total_cost = Money(consumed + fees);
    let cost_per_copy = if succeeded > 0 {
        Some(
            total_cost
                .checked_div_quantity(succeeded)
                .map_err(|_| OrderError::InvalidInventionOutcome)?,
        )
    } else {
        None
    };
    Ok(Json(InventionRecordingPreviewResponse {
        lines: preview.lines,
        copy,
        total_cost,
        cost_per_copy,
        written_off_cost: if succeeded == 0 {
            total_cost
        } else {
            Money::zero()
        },
    })
    .into_response())
}

/// Explicit "these attempts are done" recording for an Invention ticket.
/// In one transaction: one `Consumption` per datacore (and the decryptor)
/// at its inventory weighted average, and one cost per copy that came out
/// -- an equal share of `consumed inputs + jobFees + otherCost`. No output
/// enters inventory: an invented copy is not an inventory item, its cost
/// shows on its row in the Blueprints library once the blueprints sync
/// reports it. With `succeeded = 0` the cost is written off. **Does not**
/// change the ticket's status. Idempotent on `idempotencyKey` (`200` on
/// replay, `201` on first post).
pub(super) async fn record_ticket_invention_route(
    State(state): State<AppState>,
    Path(ticket_id): Path<uuid::Uuid>,
    Json(request): Json<RecordInventionRequest>,
) -> Result<axum::response::Response, ApiError> {
    let (workspace_id, _owner_id) = workspace_context(&state).await?;
    let ticket_id = TicketId(ticket_id);
    let input = invention_input(&state, workspace_id, ticket_id, request).await?;
    let outcome = match state
        .order_repository()?
        .record_ticket_invention(workspace_id, ticket_id, input)
        .await
    {
        Ok(outcome) => outcome,
        Err(OrderError::InsufficientAvailable(shortages)) => {
            return Err(insufficient_available(&state, workspace_id, ticket_id, shortages).await);
        }
        Err(error) => return Err(error.into()),
    };
    // Copies already synced take their cost straight away.
    state.attach_copy_costs(workspace_id).await;
    let status = if outcome.created {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok((
        status,
        Json(RecordProductionResponse {
            recording: outcome.recording,
            summary: outcome.summary,
        }),
    )
        .into_response())
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RevertTicketInventoryRecordingResponse {
    recording: TicketInventoryRecording,
    summary: TicketRecordingSummary,
    recordings: Vec<TicketInventoryRecording>,
}

pub(super) async fn revert_ticket_inventory_recording_route(
    State(state): State<AppState>,
    Path((ticket_id, recording_id)): Path<(uuid::Uuid, uuid::Uuid)>,
) -> Result<Json<RevertTicketInventoryRecordingResponse>, ApiError> {
    let (workspace_id, _owner_id) = workspace_context(&state).await?;
    let repository = state.order_repository()?;
    let outcome = repository
        .revert_ticket_inventory_recording(
            workspace_id,
            TicketId(ticket_id),
            iskworks_core::order::TicketInventoryRecordingId(recording_id),
        )
        .await?;
    let recordings = repository
        .list_ticket_inventory_recordings(TicketId(ticket_id))
        .await?;
    let recording = recordings
        .iter()
        .find(|recording| recording.id.0 == recording_id)
        .cloned()
        .ok_or(OrderError::RecordingNotFound)?;
    Ok(Json(RevertTicketInventoryRecordingResponse {
        recording,
        summary: outcome.summary,
        recordings,
    }))
}
