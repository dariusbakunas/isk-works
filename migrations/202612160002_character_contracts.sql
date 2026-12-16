-- Contracts the workspace's characters are part of, as
-- `/characters/{id}/contracts/` returns them: one row per connection that
-- sees the contract (an alt-to-alt contract has two). The `contracts`
-- character source upserts what ESI returns and never deletes: ESI drops
-- contracts after 30 days, so older rows are history. ESI's type, status and
-- availability spellings are kept; values ESI adds later read as 'unknown'.
CREATE TABLE character_contracts (
    connection_id uuid NOT NULL REFERENCES eve_connections(id) ON DELETE CASCADE,
    workspace_id uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    contract_id bigint NOT NULL CHECK (contract_id > 0),
    contract_type text NOT NULL
      CHECK (contract_type IN ('item_exchange', 'auction', 'courier', 'loan', 'unknown')),
    status text NOT NULL CHECK (status IN (
      'outstanding', 'in_progress', 'finished_issuer', 'finished_contractor', 'finished',
      'cancelled', 'rejected', 'failed', 'deleted', 'reversed', 'unknown')),
    availability text NOT NULL
      CHECK (availability IN ('public', 'personal', 'corporation', 'alliance', 'unknown')),
    for_corporation boolean NOT NULL,
    title text,
    issuer_id bigint NOT NULL,
    issuer_corporation_id bigint NOT NULL,
    assignee_id bigint,
    acceptor_id bigint,
    date_issued timestamptz NOT NULL,
    date_expired timestamptz NOT NULL,
    date_accepted timestamptz,
    date_completed timestamptz,
    days_to_complete integer,
    start_location_id bigint,
    end_location_id bigint,
    price numeric(24, 4),
    buyout numeric(24, 4),
    reward numeric(24, 4),
    collateral numeric(24, 4),
    volume numeric(24, 4),
    first_seen_at timestamptz NOT NULL,
    last_seen_at timestamptz NOT NULL,
    -- When a sync saw a different status than the stored one (or first saw
    -- the contract already past outstanding). ESI dates only finished
    -- contracts, so History uses this for cancelled, rejected and the rest.
    status_changed_at timestamptz,
    -- Items are fetched once per contract and workspace; these track it.
    items_fetched_at timestamptz,
    items_attempts integer NOT NULL DEFAULT 0 CHECK (items_attempts >= 0),
    items_next_attempt_at timestamptz,
    PRIMARY KEY (connection_id, contract_id)
);

CREATE INDEX character_contracts_workspace_contract_idx
    ON character_contracts (workspace_id, contract_id);
CREATE INDEX character_contracts_workspace_status_idx
    ON character_contracts (workspace_id, status);

-- A contract's items, the same whichever character reads them.
CREATE TABLE character_contract_items (
    workspace_id uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    contract_id bigint NOT NULL,
    record_id bigint NOT NULL,
    type_id bigint NOT NULL CHECK (type_id > 0),
    quantity bigint NOT NULL,
    -- -1 singleton, -2 blueprint copy; null when ESI omits it.
    raw_quantity bigint,
    is_singleton boolean NOT NULL,
    -- false: the issuer asks for this item in return.
    is_included boolean NOT NULL,
    PRIMARY KEY (workspace_id, contract_id, record_id)
);

-- Auction bids; ESI never changes a bid, only adds new ones.
CREATE TABLE character_contract_bids (
    workspace_id uuid NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    contract_id bigint NOT NULL,
    bid_id bigint NOT NULL,
    bidder_id bigint NOT NULL,
    amount numeric(24, 4) NOT NULL CHECK (amount > 0),
    date_bid timestamptz NOT NULL,
    PRIMARY KEY (workspace_id, contract_id, bid_id)
);
