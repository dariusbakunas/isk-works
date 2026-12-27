-- The shopping list keeps the quantities it was given instead of working
-- them out on every read. Builds had none stored, and fits and invention
-- stored needs without stock taken off, so those have to be added again.
-- Loose items stay as they are.
DELETE FROM shopping_list_entries WHERE kind <> 'items';

ALTER TABLE shopping_lists DROP COLUMN include_epics;

ALTER TABLE shopping_list_entries
  DROP CONSTRAINT shopping_list_entries_kind_check,
  DROP CONSTRAINT shopping_list_entries_build,
  DROP CONSTRAINT shopping_list_entries_build_id_fkey,
  -- What was added stays when its Build, fit or Epic is deleted.
  ADD CONSTRAINT shopping_list_entries_build_id_fkey
    FOREIGN KEY (build_id) REFERENCES builds(id) ON DELETE SET NULL,
  ADD COLUMN order_id uuid NULL REFERENCES orders(id) ON DELETE SET NULL,
  ADD CONSTRAINT shopping_list_entries_kind_check
    CHECK (kind IN ('build', 'invention', 'fit', 'epic', 'items')),
  ADD CONSTRAINT shopping_list_entries_build CHECK (kind = 'build' OR build_id IS NULL),
  ADD CONSTRAINT shopping_list_entries_epic CHECK (kind = 'epic' OR order_id IS NULL);

CREATE UNIQUE INDEX shopping_list_entries_order_unique
  ON shopping_list_entries (workspace_id, order_id) WHERE order_id IS NOT NULL;
CREATE INDEX shopping_list_entries_order_idx
  ON shopping_list_entries (order_id) WHERE order_id IS NOT NULL;

-- `quantity` is now the total to buy for the entry, not per unit of it. It is
-- 0 for what stock covered: `from_stock` is remembered, so that nothing added
-- later counts on the same units.
ALTER TABLE shopping_list_lines
  DROP CONSTRAINT shopping_list_lines_quantity_check,
  ADD COLUMN from_stock bigint NOT NULL DEFAULT 0 CHECK (from_stock >= 0),
  ADD COLUMN bought bigint NOT NULL DEFAULT 0,
  ADD CONSTRAINT shopping_list_lines_quantity_check
    CHECK (quantity >= 0 AND quantity + from_stock > 0),
  ADD CONSTRAINT shopping_list_lines_bought_check CHECK (bought BETWEEN 0 AND quantity);
