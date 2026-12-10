//! `BlueprintCopyCostRepository` for `PgOrderRepository`: the costs of
//! invented blueprint copies (`blueprint_copy_costs`) and the synced copies
//! (`blueprint_observations`) they attach to.

use iskworks_core::order::{
    BlueprintCopyCostRepository, CopyCostMatch, PendingCopyCost, UncostedCopy,
};

use super::*;

#[async_trait]
impl BlueprintCopyCostRepository for PgOrderRepository {
    async fn pending_copy_costs(
        &self,
        workspace_id: WorkspaceId,
    ) -> Result<Vec<PendingCopyCost>, OrderError> {
        #[allow(clippy::type_complexity)]
        let rows: Vec<(
            Uuid,
            Uuid,
            i64,
            i16,
            i16,
            i64,
            DateTime<Utc>,
            Option<Uuid>,
            DateTime<Utc>,
        )> = sqlx::query_as(
            "SELECT c.id, c.owner_id, c.blueprint_type_id, c.material_efficiency, \
                    c.time_efficiency, c.original_runs, t.created_at, t.assignee_character_id, \
                    c.created_at \
             FROM blueprint_copy_costs c \
             JOIN ticket_inventory_recordings r ON r.id = c.recording_id \
             JOIN tickets t ON t.id = r.ticket_id \
             WHERE c.workspace_id = $1 AND c.eve_item_id IS NULL AND r.reverted_at IS NULL \
             ORDER BY c.created_at, c.id",
        )
        .bind(workspace_id.0)
        .fetch_all(&self.pool)
        .await
        .map_err(map_error)?;
        rows.into_iter()
            .map(
                |(
                    id,
                    owner_id,
                    blueprint_type_id,
                    me,
                    te,
                    runs,
                    ticket_created_at,
                    assignee,
                    at,
                )| {
                    Ok(PendingCopyCost {
                        id,
                        owner_id: OwnerId(owner_id),
                        blueprint_type_id,
                        material_efficiency: efficiency(me)?,
                        time_efficiency: efficiency(te)?,
                        original_runs: u64_from_i64(runs)?,
                        ticket_created_at,
                        assignee: assignee.map(ConnectedCharacterId),
                        created_at: at,
                    })
                },
            )
            .collect()
    }

    async fn uncosted_copies(
        &self,
        workspace_id: WorkspaceId,
        blueprint_type_ids: &[i64],
    ) -> Result<Vec<UncostedCopy>, OrderError> {
        if blueprint_type_ids.is_empty() {
            return Ok(Vec::new());
        }
        #[allow(clippy::type_complexity)]
        let rows: Vec<(
            i64,
            Uuid,
            Option<Uuid>,
            i64,
            i16,
            i16,
            Option<i64>,
            DateTime<Utc>,
        )> = sqlx::query_as(
            // `imported_at` is set when the row is first inserted and kept
            // on every later sync: when the copy was first seen.
            "SELECT bo.eve_item_id, bo.owner_id, bo.connection_id, bo.blueprint_type_id, \
                    bo.material_efficiency, bo.time_efficiency, bo.licensed_runs, bo.imported_at \
             FROM blueprint_observations bo \
             WHERE bo.workspace_id = $1 AND bo.blueprint_kind = 'copy' \
               AND bo.blueprint_type_id = ANY($2) \
               AND NOT EXISTS (SELECT 1 FROM blueprint_copy_costs c \
                               WHERE c.workspace_id = bo.workspace_id \
                                 AND c.eve_item_id = bo.eve_item_id) \
             ORDER BY bo.eve_item_id",
        )
        .bind(workspace_id.0)
        .bind(blueprint_type_ids)
        .fetch_all(&self.pool)
        .await
        .map_err(map_error)?;
        rows.into_iter()
            .map(
                |(eve_item_id, owner_id, connection_id, blueprint_type_id, me, te, runs, seen)| {
                    Ok(UncostedCopy {
                        eve_item_id,
                        owner_id: OwnerId(owner_id),
                        connection_id: connection_id.map(ConnectedCharacterId),
                        blueprint_type_id,
                        material_efficiency: efficiency(me)?,
                        time_efficiency: efficiency(te)?,
                        licensed_runs: runs.map(u64_from_i64).transpose()?,
                        first_seen_at: seen,
                    })
                },
            )
            .collect()
    }

    async fn attach_copy_costs(
        &self,
        workspace_id: WorkspaceId,
        matches: &[CopyCostMatch],
        now: DateTime<Utc>,
    ) -> Result<u64, OrderError> {
        let mut attached = 0;
        for found in matches {
            // Still pending, and the copy still free: a concurrent attach
            // of either leaves this one for the next pass.
            let result = sqlx::query(
                "UPDATE blueprint_copy_costs c SET eve_item_id = $3, attached_at = $4 \
                 WHERE c.workspace_id = $1 AND c.id = $2 AND c.eve_item_id IS NULL \
                   AND NOT EXISTS (SELECT 1 FROM blueprint_copy_costs other \
                                   WHERE other.workspace_id = $1 AND other.eve_item_id = $3)",
            )
            .bind(workspace_id.0)
            .bind(found.cost_id)
            .bind(found.eve_item_id)
            .bind(now)
            .execute(&self.pool)
            .await;
            match result {
                Ok(done) => attached += done.rows_affected(),
                Err(error) if is_unique_violation(&error) => {}
                Err(error) => return Err(map_error(error)),
            }
        }
        Ok(attached)
    }
}

fn efficiency(value: i16) -> Result<u8, OrderError> {
    u8::try_from(value)
        .map_err(|_| OrderError::Persistence(format!("blueprint efficiency {value} out of range")))
}
