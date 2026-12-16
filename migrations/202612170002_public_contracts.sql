-- Public contract search
-- (docs/superpowers/specs/2026-12-16-public-contract-search-design.md, §3).
--
-- ESI has no contract search, so every outstanding public contract in a
-- region someone searched is copied here, with each contract's items
-- fetched once. App-wide like public market books: no workspace.

-- One row per covered region: its list refresh lifecycle, mirroring
-- public_market_coverage. Dormant once nobody has searched it for a week.
CREATE TABLE public_contract_regions (
  region_id bigint PRIMARY KEY CHECK (region_id > 0),
  refresh_state text NOT NULL DEFAULT 'missing'
    CHECK (refresh_state IN ('missing', 'current', 'refreshing', 'failed')),
  last_attempted_at timestamptz,
  -- The last run that read every page.
  last_completed_at timestamptz,
  next_refresh_at timestamptz,
  refresh_not_before timestamptz,
  lease_expires_at timestamptz,
  consecutive_failures integer NOT NULL DEFAULT 0 CHECK (consecutive_failures >= 0),
  last_error text,
  last_needed_at timestamptz NOT NULL,
  page_count integer CHECK (page_count >= 0),
  contract_count bigint NOT NULL DEFAULT 0 CHECK (contract_count >= 0),
  items_pending bigint NOT NULL DEFAULT 0 CHECK (items_pending >= 0),
  created_at timestamptz NOT NULL,
  updated_at timestamptz NOT NULL,
  CONSTRAINT public_contract_regions_lease_consistent
    CHECK (refresh_state <> 'refreshing' OR lease_expires_at IS NOT NULL),
  CONSTRAINT public_contract_regions_failure_has_error
    CHECK (refresh_state <> 'failed' OR last_error IS NOT NULL)
);

-- One row per contract seen in a covered region. `gone_at` is set when a
-- complete list read missed it twice, when it expired, or when its items
-- answered 204.
CREATE TABLE public_contracts (
  contract_id bigint PRIMARY KEY CHECK (contract_id > 0),
  region_id bigint NOT NULL REFERENCES public_contract_regions (region_id) ON DELETE CASCADE,
  contract_type text NOT NULL
    CHECK (contract_type IN ('item_exchange', 'auction', 'courier', 'unknown')),
  issuer_id bigint NOT NULL,
  issuer_corporation_id bigint NOT NULL,
  for_corporation boolean NOT NULL,
  title text,
  date_issued timestamptz NOT NULL,
  date_expired timestamptz NOT NULL,
  days_to_complete integer,
  start_location_id bigint,
  end_location_id bigint,
  -- Filled once the start location resolves; null for an unknown structure.
  start_system_id bigint,
  price numeric(28, 4),
  buyout numeric(28, 4),
  reward numeric(28, 4),
  collateral numeric(28, 4),
  volume numeric(28, 4),
  first_seen_at timestamptz NOT NULL,
  last_seen_at timestamptz NOT NULL,
  missed_count integer NOT NULL DEFAULT 0 CHECK (missed_count >= 0),
  gone_at timestamptz,
  items_state text NOT NULL
    CHECK (items_state IN ('pending', 'fetched', 'gone', 'failed', 'not_applicable')),
  items_attempts integer NOT NULL DEFAULT 0 CHECK (items_attempts >= 0),
  items_next_attempt_at timestamptz,
  items_fetched_at timestamptz,
  -- Set when the contract offers exactly one type and asks for nothing.
  single_type_id bigint,
  offered_quantity bigint,
  CONSTRAINT public_contracts_couriers_have_no_items
    CHECK (contract_type IN ('item_exchange', 'auction') OR items_state = 'not_applicable'),
  CONSTRAINT public_contracts_single_type_has_quantity
    CHECK ((single_type_id IS NULL) = (offered_quantity IS NULL))
);

CREATE INDEX public_contracts_region_live_idx ON public_contracts (region_id, gone_at);
CREATE INDEX public_contracts_items_queue_idx
  ON public_contracts (region_id, date_issued DESC, contract_id DESC)
  WHERE items_state = 'pending' AND gone_at IS NULL;
CREATE INDEX public_contracts_single_type_idx
  ON public_contracts (region_id, single_type_id)
  WHERE gone_at IS NULL AND single_type_id IS NOT NULL;
CREATE INDEX public_contracts_start_system_idx ON public_contracts (start_system_id);
CREATE INDEX public_contracts_gone_idx ON public_contracts (gone_at) WHERE gone_at IS NOT NULL;

-- One row per item record. `is_blueprint_copy` is null for anything that
-- isn't a blueprint, false for an original (whose `runs` is null).
CREATE TABLE public_contract_items (
  contract_id bigint NOT NULL REFERENCES public_contracts (contract_id) ON DELETE CASCADE,
  record_id bigint NOT NULL,
  type_id bigint NOT NULL CHECK (type_id > 0),
  quantity bigint NOT NULL CHECK (quantity > 0),
  is_included boolean NOT NULL,
  is_blueprint_copy boolean,
  material_efficiency integer,
  time_efficiency integer,
  runs integer CHECK (runs > 0),
  PRIMARY KEY (contract_id, record_id),
  CONSTRAINT public_contract_items_blueprint_fields CHECK (
    is_blueprint_copy IS NOT NULL
    OR (material_efficiency IS NULL AND time_efficiency IS NULL AND runs IS NULL)
  )
);

CREATE INDEX public_contract_items_type_idx ON public_contract_items (type_id, contract_id);
