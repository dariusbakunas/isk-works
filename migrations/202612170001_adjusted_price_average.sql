-- ESI's average_price from /markets/prices/: the "estimated price" the game
-- client shows on contracts. Public contract search values contract items
-- with it, without registering market demand for every type it sees.
ALTER TABLE industry_adjusted_price_observations
  ADD COLUMN average_price numeric(28, 10) NULL CHECK (average_price >= 0);
