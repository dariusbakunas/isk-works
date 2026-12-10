-- Invention tickets: a standalone ticket for invention attempts on one
-- output blueprint. `type_id` is the invented blueprint, `quantity` the
-- attempts, and `invention_snapshot` the Invention page option it was
-- created from.

ALTER TABLE tickets DROP CONSTRAINT tickets_kind_check;
ALTER TABLE tickets ADD CONSTRAINT tickets_kind_check
  CHECK (kind IN ('acquisition', 'manufacturing', 'reaction', 'generic', 'invention'));

-- An Invention ticket executes no Build.
ALTER TABLE tickets DROP CONSTRAINT tickets_source_build_matches_kind;
ALTER TABLE tickets ADD CONSTRAINT tickets_source_build_matches_kind CHECK (
  (kind IN ('acquisition', 'generic', 'invention') AND source_build_id IS NULL)
  OR kind IN ('manufacturing', 'reaction')
);

ALTER TABLE tickets ADD COLUMN invention_snapshot jsonb;
ALTER TABLE tickets ADD CONSTRAINT tickets_invention_snapshot_matches_kind
  CHECK ((kind = 'invention') = (invention_snapshot IS NOT NULL));

-- Standalone: never part of an Epic, never a step of a plan.
ALTER TABLE tickets ADD CONSTRAINT tickets_invention_is_standalone
  CHECK (kind <> 'invention'
         OR (order_id IS NULL AND parent_ticket_id IS NULL AND occurrence_key IS NULL));
