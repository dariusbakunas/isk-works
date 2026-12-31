-- Credentials a user creates for a tool that acts for them, such as an AI
-- agent. Only the SHA-256 of a token is stored; the hint is its last
-- characters, for telling tokens apart in a list.
CREATE TABLE access_tokens (
  id uuid PRIMARY KEY,
  user_id uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
  name text NOT NULL,
  token_hash text NOT NULL UNIQUE,
  token_hint text NOT NULL,
  created_at timestamptz NOT NULL,
  expires_at timestamptz NOT NULL,
  last_used_at timestamptz NULL
);

CREATE INDEX access_tokens_user_id_idx ON access_tokens (user_id);
