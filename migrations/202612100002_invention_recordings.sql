-- Recording an Invention ticket's outcome, and the cost of the blueprint
-- copies it produced.
--
-- An invention recording consumes its inputs (datacores, decryptor) and
-- posts no output: invented copies are not held in inventory. The batch
-- cost is divided among the copies that came out and stored per copy in
-- `blueprint_copy_costs`.

ALTER TABLE ticket_inventory_recordings
  -- Attempts that yielded a copy. `runs_completed` holds the attempts and
  -- `installation_cost` the job fees.
  ADD COLUMN successful_attempts bigint,
  -- NULL for "no decryptor".
  ADD COLUMN decryptor_type_id bigint,
  -- Costs outside inventory and job fees, e.g. the Tech I copy runs.
  ADD COLUMN other_cost numeric(24, 4),
  -- Consumed inputs + job fees + other cost. With no successful attempt
  -- this is written off: no copy carries it.
  ADD COLUMN invention_total_cost numeric(24, 4);

ALTER TABLE ticket_inventory_recordings
  DROP CONSTRAINT ticket_inventory_recordings_kind_valid;
ALTER TABLE ticket_inventory_recordings
  ADD CONSTRAINT ticket_inventory_recordings_kind_valid
    CHECK (kind IN ('acquisition', 'production', 'invention')),
  ADD CONSTRAINT ticket_inventory_recordings_invention_shape CHECK (
    kind <> 'invention' OR (
      recorded_quantity IS NULL
      AND output_type_id IS NULL AND output_quantity IS NULL
      AND runs_completed IS NOT NULL AND runs_completed > 0
      AND successful_attempts IS NOT NULL
      AND successful_attempts BETWEEN 0 AND runs_completed
      AND installation_cost IS NOT NULL AND installation_cost >= 0
      AND other_cost IS NOT NULL AND other_cost >= 0
      AND invention_total_cost IS NOT NULL AND invention_total_cost >= 0
      AND (decryptor_type_id IS NULL OR decryptor_type_id > 0)
    )
  ),
  ADD CONSTRAINT ticket_inventory_recordings_invention_columns CHECK (
    kind = 'invention' OR (
      successful_attempts IS NULL AND decryptor_type_id IS NULL
      AND other_cost IS NULL AND invention_total_cost IS NULL
    )
  );

-- What one invented blueprint copy cost: one row per successful attempt of
-- a recording. A row starts pending (`eve_item_id IS NULL`), because ESI
-- does not say which items a job produced, and is attached to a physical
-- copy once a blueprints sync shows one that fits.
--
-- Kept apart from `blueprint_observations` on purpose: that row belongs to
-- the ESI sync and is deleted as soon as a sync stops reporting the item.
-- This row stays, as the record of what the copy cost.
CREATE TABLE blueprint_copy_costs (
  id uuid PRIMARY KEY,
  workspace_id uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
  owner_id uuid NOT NULL REFERENCES owners(id) ON DELETE CASCADE,
  recording_id uuid NOT NULL
    REFERENCES ticket_inventory_recordings(id) ON DELETE CASCADE,
  blueprint_type_id bigint NOT NULL CHECK (blueprint_type_id > 0),
  material_efficiency smallint NOT NULL CHECK (material_efficiency BETWEEN 0 AND 10),
  time_efficiency smallint NOT NULL CHECK (time_efficiency BETWEEN 0 AND 20),
  -- Runs on the copy when invented; cost per run is `cost / original_runs`
  -- however many runs are left.
  original_runs bigint NOT NULL CHECK (original_runs > 0),
  cost numeric(24, 4) NOT NULL CHECK (cost >= 0),
  eve_item_id bigint CHECK (eve_item_id > 0),
  attached_at timestamptz,
  created_at timestamptz NOT NULL,
  CONSTRAINT blueprint_copy_costs_attached_together
    CHECK ((eve_item_id IS NULL) = (attached_at IS NULL))
);

-- A physical copy carries at most one cost.
CREATE UNIQUE INDEX blueprint_copy_costs_item_key
  ON blueprint_copy_costs (workspace_id, eve_item_id)
  WHERE eve_item_id IS NOT NULL;
CREATE INDEX blueprint_copy_costs_pending_idx
  ON blueprint_copy_costs (workspace_id, blueprint_type_id)
  WHERE eve_item_id IS NULL;
CREATE INDEX blueprint_copy_costs_recording_idx
  ON blueprint_copy_costs (recording_id);
