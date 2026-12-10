//! Recording an Invention ticket's outcome: inputs consumed, and one cost
//! per copy that came out. No output is posted -- invented copies are not
//! held in inventory.

use iskworks_core::order::{
    InventionRecordingDetail, RecordInventionInput, RecordInventionOutcome,
};

use super::inventory_posting::*;
use super::recording_preview::*;
use super::recording_queries::*;
use super::*;

/// `kind, owner_id, type_id, quantity, display_id` of the ticket being
/// recorded.
type InventionTicketRow = (String, Uuid, Option<i64>, Option<i64>, String);

impl PgOrderRepository {
    /// The body of `record_ticket_invention`. With `preview`, it records
    /// into the transaction, captures the touched balances before and
    /// after, then rolls back instead of committing.
    pub(super) async fn run_ticket_invention(
        &self,
        workspace_id: WorkspaceId,
        ticket_id: TicketId,
        input: RecordInventionInput,
        mut preview: Option<&mut PreviewCapture>,
    ) -> Result<RecordInventionOutcome, OrderError> {
        if input.attempts == 0 || input.successful_attempts > input.attempts {
            return Err(OrderError::InvalidInventionOutcome);
        }
        let mut input_quantities: BTreeMap<i64, u64> = BTreeMap::new();
        for line in &input.inputs {
            if line.quantity == 0 {
                return Err(OrderError::InvalidQuantity);
            }
            if input_quantities
                .insert(line.type_id, line.quantity)
                .is_some()
            {
                return Err(OrderError::InvalidInventionOutcome);
            }
        }

        let mut tx = self.pool.begin().await.map_err(map_error)?;

        // Lock the ticket: serializes concurrent recordings for it, so the
        // idempotency pre-check is race-free.
        // Item and quantity are NULL on a Generic ticket.
        let ticket_row: Option<InventionTicketRow> = sqlx::query_as(
            "SELECT kind, owner_id, type_id, quantity, display_id \
             FROM tickets WHERE workspace_id = $1 AND id = $2 FOR UPDATE",
        )
        .bind(workspace_id.0)
        .bind(ticket_id.0)
        .fetch_optional(&mut *tx)
        .await
        .map_err(map_error)?;
        let (kind_str, owner_id, blueprint_type_id, requested_attempts, display_id) =
            ticket_row.ok_or(OrderError::TicketNotFound)?;
        if ticket_kind_from_str(&kind_str)? != TicketKind::Invention {
            return Err(OrderError::RecordingRequiresInventionTicket);
        }
        let owner_id = OwnerId(owner_id);
        let missing = || OrderError::Persistence("invention ticket lacks its item".to_string());
        let blueprint_type_id = blueprint_type_id.ok_or_else(missing)?;
        let requested_attempts = u64_from_i64(requested_attempts.ok_or_else(missing)?)?;

        // Idempotent replay: this key was already recorded -- post nothing.
        if let Some(existing) =
            find_ticket_recording_by_key(&mut tx, ticket_id, input.idempotency_key).await?
        {
            let recorded = recorded_attempts_sum(&mut tx, ticket_id).await?;
            tx.commit().await.map_err(map_error)?;
            return Ok(RecordInventionOutcome {
                recording: existing,
                created: false,
                summary: derive_recording_summary(requested_attempts, recorded),
            });
        }

        if let Some(capture) = preview.as_deref_mut() {
            let items = input
                .inputs
                .iter()
                .map(|line| {
                    (
                        InventoryItemKey {
                            workspace_id,
                            owner_id,
                            type_id: line.type_id,
                        },
                        line.type_name.clone(),
                        RecordingPreviewEffect::Consumed,
                    )
                })
                .collect();
            capture.read_before(&mut tx, items).await?;
        }

        // Balance locks in type order, as every multi-balance writer takes
        // them.
        for type_id in input_quantities.keys() {
            sqlx::query(
                "SELECT revision FROM inventory_balances \
                 WHERE workspace_id = $1 AND owner_id = $2 AND type_id = $3 FOR UPDATE",
            )
            .bind(workspace_id.0)
            .bind(owner_id.0)
            .bind(type_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(map_error)?;
        }

        // An Invention ticket serves no Epic, so its inputs come from free
        // stock only: what an Epic has reserved is refused.
        super::reservations::plan_recording_draws(
            &mut tx,
            workspace_id,
            owner_id,
            &[],
            &input_quantities,
            &[],
        )
        .await?;

        // Consume each input at its balance's weighted average.
        let recorded_at = crate::db_now();
        let mut consumed_basis = Decimal::ZERO;
        let mut event_ids: Vec<Uuid> = Vec::with_capacity(input.inputs.len());
        for line in &input.inputs {
            let (event_id, consumed) = post_consumption_in_transaction(
                &mut tx,
                InventoryPostingLine {
                    key: InventoryItemKey {
                        workspace_id,
                        owner_id,
                        type_id: line.type_id,
                    },
                    type_name: &line.type_name,
                    quantity: line.quantity,
                    source_reference: &display_id,
                },
                recorded_at,
            )
            .await?;
            consumed_basis += consumed;
            event_ids.push(event_id.0);
        }

        let mut total_cost = consumed_basis + input.job_fees.0 + input.other_cost.0;
        total_cost.rescale(4);
        let total_cost = Money(total_cost);

        let recording_id = TicketInventoryRecordingId::new();
        let insert = sqlx::query(
            "INSERT INTO ticket_inventory_recordings \
               (id, ticket_id, kind, idempotency_key, runs_completed, installation_cost, \
                successful_attempts, decryptor_type_id, other_cost, invention_total_cost, \
                location_note, note, recorded_at) \
             VALUES ($1, $2, 'invention', $3, $4, $5, $6, $7, $8, $9, '', $10, $11)",
        )
        .bind(recording_id.0)
        .bind(ticket_id.0)
        .bind(input.idempotency_key)
        .bind(i64_from_u64(input.attempts)?)
        .bind(input.job_fees.0)
        .bind(i64_from_u64(input.successful_attempts)?)
        .bind(input.decryptor_type_id)
        .bind(input.other_cost.0)
        .bind(total_cost.0)
        .bind(&input.note)
        .bind(recorded_at)
        .execute(&mut *tx)
        .await;
        if let Err(error) = insert {
            if is_unique_violation(&error) {
                tx.rollback().await.map_err(map_error)?;
                let (recording, recorded) = self
                    .replay_ticket_recording(ticket_id, input.idempotency_key)
                    .await?;
                return Ok(RecordInventionOutcome {
                    recording,
                    created: false,
                    summary: derive_recording_summary(requested_attempts, recorded),
                });
            }
            return Err(map_error(error));
        }

        sqlx::query(
            "UPDATE inventory_events SET ticket_inventory_recording_id = $1 WHERE id = ANY($2)",
        )
        .bind(recording_id.0)
        .bind(&event_ids)
        .execute(&mut *tx)
        .await
        .map_err(map_error)?;

        // One pending cost per copy, each an equal share of the batch. A
        // batch with no copy has nothing to carry its cost: written off.
        if input.successful_attempts > 0 {
            let cost_per_copy = total_cost
                .checked_div_quantity(input.successful_attempts)
                .map_err(|error| OrderError::Persistence(error.to_string()))?;
            sqlx::query(
                "INSERT INTO blueprint_copy_costs \
                   (id, workspace_id, owner_id, recording_id, blueprint_type_id, \
                    material_efficiency, time_efficiency, original_runs, cost, created_at) \
                 SELECT gen_random_uuid(), $1, $2, $3, $4, $5, $6, $7, $8, $9 \
                 FROM generate_series(1, $10)",
            )
            .bind(workspace_id.0)
            .bind(owner_id.0)
            .bind(recording_id.0)
            .bind(blueprint_type_id)
            .bind(i16::from(input.copy.material_efficiency))
            .bind(i16::from(input.copy.time_efficiency))
            .bind(i64_from_u64(input.copy.runs)?)
            .bind(cost_per_copy.0)
            .bind(recorded_at)
            .bind(i64_from_u64(input.successful_attempts)?)
            .execute(&mut *tx)
            .await
            .map_err(map_error)?;
        }

        let recorded = recorded_attempts_sum(&mut tx, ticket_id).await?;
        match preview {
            Some(capture) => {
                capture.read_after(&mut tx).await?;
                tx.rollback().await.map_err(map_error)?;
            }
            None => tx.commit().await.map_err(map_error)?,
        }

        Ok(RecordInventionOutcome {
            recording: TicketInventoryRecording {
                id: recording_id,
                ticket_id,
                kind: TicketInventoryRecordingKind::Invention,
                recorded_quantity: None,
                runs_completed: Some(input.attempts),
                installation_cost: Some(input.job_fees),
                output_type_id: None,
                output_quantity: None,
                location_note: String::new(),
                note: input.note,
                recorded_at,
                reverted_at: None,
                status: TicketInventoryRecordingStatus::Recorded,
                effects: Vec::new(),
                invention: Some(InventionRecordingDetail {
                    successful_attempts: input.successful_attempts,
                    decryptor_type_id: input.decryptor_type_id,
                    other_cost: input.other_cost,
                    total_cost,
                    written_off_cost: if input.successful_attempts == 0 {
                        total_cost
                    } else {
                        Money::zero()
                    },
                    copies_attached: 0,
                }),
            },
            created: true,
            summary: derive_recording_summary(requested_attempts, recorded),
        })
    }
}
