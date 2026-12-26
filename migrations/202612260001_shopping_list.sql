-- One shopping list per workspace. Builds are projected when the list is
-- read; invention, fits and loose items store the lines they were added
-- with. Type ids have no FK to sde_types: SDE rows are per import.
CREATE TABLE shopping_lists (
  workspace_id uuid PRIMARY KEY REFERENCES workspaces(id) ON DELETE CASCADE,
  -- Both null: the workspace's default market.
  region_id bigint NULL,
  location_id bigint NULL,
  include_epics boolean NOT NULL DEFAULT true,
  updated_at timestamptz NOT NULL DEFAULT now(),
  CONSTRAINT shopping_lists_location_in_region
    CHECK (location_id IS NULL OR region_id IS NOT NULL)
);

CREATE TABLE shopping_list_entries (
  id uuid PRIMARY KEY,
  workspace_id uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
  kind text NOT NULL CHECK (kind IN ('build', 'invention', 'fit', 'items')),
  build_id uuid NULL REFERENCES builds(id) ON DELETE CASCADE,
  -- A deleted fit keeps its lines: they may still be wanted.
  fit_id uuid NULL REFERENCES fits(id) ON DELETE SET NULL,
  label text NOT NULL CHECK (length(label) BETWEEN 1 AND 200),
  quantity bigint NOT NULL DEFAULT 1 CHECK (quantity > 0),
  added_at timestamptz NOT NULL DEFAULT now(),
  CONSTRAINT shopping_list_entries_build CHECK ((kind = 'build') = (build_id IS NOT NULL)),
  CONSTRAINT shopping_list_entries_fit CHECK (kind = 'fit' OR fit_id IS NULL)
);

CREATE INDEX shopping_list_entries_workspace_idx
  ON shopping_list_entries (workspace_id, added_at, id);
CREATE UNIQUE INDEX shopping_list_entries_build_unique
  ON shopping_list_entries (workspace_id, build_id) WHERE build_id IS NOT NULL;
CREATE UNIQUE INDEX shopping_list_entries_fit_unique
  ON shopping_list_entries (workspace_id, fit_id) WHERE fit_id IS NOT NULL;
CREATE UNIQUE INDEX shopping_list_entries_items_unique
  ON shopping_list_entries (workspace_id) WHERE kind = 'items';
-- For the foreign keys' own deletes.
CREATE INDEX shopping_list_entries_build_idx
  ON shopping_list_entries (build_id) WHERE build_id IS NOT NULL;
CREATE INDEX shopping_list_entries_fit_idx
  ON shopping_list_entries (fit_id) WHERE fit_id IS NOT NULL;

CREATE TABLE shopping_list_lines (
  entry_id uuid NOT NULL REFERENCES shopping_list_entries(id) ON DELETE CASCADE,
  type_id bigint NOT NULL CHECK (type_id > 0),
  -- Per unit of the entry's quantity.
  quantity bigint NOT NULL CHECK (quantity > 0),
  added_at timestamptz NOT NULL DEFAULT now(),
  PRIMARY KEY (entry_id, type_id)
);
