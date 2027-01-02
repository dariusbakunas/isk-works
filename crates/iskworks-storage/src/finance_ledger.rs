//! The queries behind the MCP `get_finances` tool. They page and total in
//! SQL and never read the journal's `description` or `reason`: players type
//! those, and could address the agent in them.

use chrono::{DateTime, Duration, Utc};
use iskworks_core::{
    FinanceError, LedgerRange, Trade, TradePage, TradeQuery, TradingPartner, TradingPartners,
    WalletChanges, WalletFlow, WalletReason, WorkspaceId,
};
use rust_decimal::Decimal;
use sqlx::{Postgres, QueryBuilder};
use uuid::Uuid;

use crate::finance_analytics::{
    earliest_journal, earliest_observed, map_sqlx, midnight, money, JOURNAL_SCOPE,
};
use crate::sql::like_contains;
use crate::PgFinanceRepository;

/// The workspace's connected characters, which the user trades with at times.
const OWN_CHARACTERS: &str =
    "SELECT eve_character_id FROM eve_connections WHERE disconnected_at IS NULL AND workspace_id=";

fn ids(range: &LedgerRange) -> Vec<Uuid> {
    range.connection_ids.iter().map(|id| id.0).collect()
}

fn count(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

/// Opens `own` and `matched`: the trades in the range, with their names.
fn trades_query<'a>(workspace_id: WorkspaceId, range: &LedgerRange) -> QueryBuilder<'a, Postgres> {
    let mut query = QueryBuilder::new("WITH own AS (");
    query.push(OWN_CHARACTERS).push_bind(workspace_id.0);
    query.push(
        r"), matched AS (
          SELECT w.source_transaction_id, w.is_buy, w.quantity, w.unit_price, w.total_price,
                 w.transacted_at, w.client_id, c.character_name,
                 COALESCE(t.name_en, 'Unknown EVE type ' || w.type_id::text) AS item,
                 COALESCE(station.name_en, location.location_name) AS location,
                 entity.entity_name AS partner,
                 w.client_id IN (SELECT eve_character_id FROM own) AS own_trade
          FROM esi_wallet_transactions w
          JOIN eve_connections c ON c.id=w.connection_id
          LEFT JOIN sde_imports ai ON ai.active
          LEFT JOIN sde_types t ON t.import_id=ai.id AND t.type_id=w.type_id
          LEFT JOIN eve_entity_names entity ON entity.entity_id=w.client_id
          LEFT JOIN sde_npc_stations station
            ON station.import_id=ai.id AND station.station_id=w.location_id
          LEFT JOIN market_location_names location
            ON location.workspace_id=c.workspace_id AND location.location_id=w.location_id
          WHERE c.disconnected_at IS NULL AND c.workspace_id=",
    );
    query.push_bind(workspace_id.0);
    if !range.connection_ids.is_empty() {
        query.push(" AND w.connection_id = ANY(");
        query.push_bind(ids(range)).push(")");
    }
    query.push(" AND w.transacted_at >= ");
    query.push_bind(midnight(range.date_from));
    query.push(" AND w.transacted_at < ");
    query.push_bind(midnight(range.date_to + Duration::days(1)));
    query.push(") ");
    query
}

#[derive(sqlx::FromRow)]
struct TradeRow {
    item: String,
    is_buy: bool,
    quantity: i64,
    unit_price: Decimal,
    total_price: Decimal,
    transacted_at: DateTime<Utc>,
    character_name: String,
    location: Option<String>,
    partner: Option<String>,
    own_trade: bool,
    matches: i64,
    sold: Decimal,
    bought: Decimal,
}

#[derive(sqlx::FromRow)]
struct PartnerRow {
    is_buy: bool,
    partner: Option<String>,
    total: Decimal,
    trades: i64,
    last_traded_at: DateTime<Utc>,
}

impl PgFinanceRepository {
    /// ISK in and out of the wallets by reason, the largest first.
    pub async fn wallet_changes(
        &self,
        workspace_id: WorkspaceId,
        range: &LedgerRange,
    ) -> Result<WalletChanges, FinanceError> {
        let ids = ids(range);
        // An own-character market sale stays in: its buyer's side is an
        // escrow entry, which can't be told from any other.
        let sql = format!(
            r"
            SELECT ref_type, own_transfer,
                   COALESCE(SUM(amount) FILTER (WHERE amount > 0), 0),
                   COALESCE(-SUM(amount) FILTER (WHERE amount < 0), 0),
                   COUNT(*)
            FROM (
              SELECT j.ref_type, j.amount,
                     COALESCE(j.ref_type <> 'market_transaction'
                       AND j.first_party_id <> j.second_party_id
                       AND j.first_party_id IN ({OWN_CHARACTERS}$1)
                       AND j.second_party_id IN ({OWN_CHARACTERS}$1), false) AS own_transfer
              {JOURNAL_SCOPE}
                AND j.occurred_at >= $3 AND j.occurred_at < $4
            ) entries
            GROUP BY ref_type, own_transfer
            ORDER BY SUM(ABS(amount)) DESC, ref_type
            "
        );
        let rows = sqlx::query_as::<_, (String, bool, Decimal, Decimal, i64)>(&sql)
            .bind(workspace_id.0)
            .bind(ids.clone())
            .bind(midnight(range.date_from))
            .bind(midnight(range.date_to + Duration::days(1)))
            .fetch_all(&self.pool);
        let (rows, available_from) = tokio::try_join!(
            async { rows.await.map_err(map_sqlx) },
            earliest_journal(&self.pool, workspace_id, &ids),
        )?;
        let mut changes = WalletChanges {
            reasons: Vec::new(),
            own_transfers: WalletFlow::default(),
            available_from,
        };
        for (ref_type, own_transfer, isk_in, isk_out, entries) in rows {
            let flow = WalletFlow {
                isk_in: money(isk_in),
                isk_out: money(isk_out),
                entries: count(entries),
            };
            if own_transfer {
                let own = &mut changes.own_transfers;
                own.isk_in.0 += flow.isk_in.0;
                own.isk_out.0 += flow.isk_out.0;
                own.entries += flow.entries;
            } else {
                changes.reasons.push(WalletReason { ref_type, flow });
            }
        }
        Ok(changes)
    }

    /// The newest trades that match.
    pub async fn trades(
        &self,
        workspace_id: WorkspaceId,
        query: &TradeQuery,
    ) -> Result<TradePage, FinanceError> {
        let mut sql = trades_query(workspace_id, &query.range);
        sql.push(
            r"SELECT *, COUNT(*) OVER () AS matches,
                     COALESCE(SUM(total_price) FILTER (WHERE NOT is_buy) OVER (), 0) AS sold,
                     COALESCE(SUM(total_price) FILTER (WHERE is_buy) OVER (), 0) AS bought
              FROM matched WHERE true",
        );
        if let Some(is_buy) = query.is_buy {
            sql.push(" AND is_buy = ").push_bind(is_buy);
        }
        for (column, search) in [("item", &query.item), ("partner", &query.partner)] {
            if let Some(search) = search {
                sql.push(format!(" AND lower({column}) LIKE "));
                sql.push_bind(like_contains(&search.trim().to_lowercase()));
            }
        }
        sql.push(" ORDER BY transacted_at DESC, source_transaction_id DESC LIMIT ");
        sql.push_bind(i64::from(query.limit));
        let ids = ids(&query.range);
        let rows = sql.build_query_as::<TradeRow>().fetch_all(&self.pool);
        let (rows, earliest) = tokio::try_join!(
            async { rows.await.map_err(map_sqlx) },
            earliest_observed(&self.pool, workspace_id, &ids),
        )?;
        let first = rows.first();
        Ok(TradePage {
            total: first.map_or(0, |row| count(row.matches)),
            sold: money(first.map_or(Decimal::ZERO, |row| row.sold)),
            bought: money(first.map_or(Decimal::ZERO, |row| row.bought)),
            earliest,
            trades: rows
                .into_iter()
                .map(|row| Trade {
                    item: row.item,
                    is_buy: row.is_buy,
                    quantity: count(row.quantity),
                    unit_price: money(row.unit_price),
                    total: money(row.total_price),
                    traded_at: row.transacted_at,
                    character: row.character_name,
                    location: row.location,
                    partner: row.partner,
                    own_trade: row.own_trade,
                })
                .collect(),
        })
    }

    /// Whom the user sold the most to and bought the most from, at most
    /// `limit` of each.
    pub async fn trading_partners(
        &self,
        workspace_id: WorkspaceId,
        range: &LedgerRange,
        limit: u32,
    ) -> Result<TradingPartners, FinanceError> {
        let mut sql = trades_query(workspace_id, range);
        sql.push(
            r"SELECT is_buy, partner, total, trades, last_traded_at
              FROM (
                SELECT is_buy, client_id, MIN(partner) AS partner, SUM(total_price) AS total,
                       COUNT(*) AS trades, MAX(transacted_at) AS last_traded_at,
                       row_number() OVER (
                         PARTITION BY is_buy ORDER BY SUM(total_price) DESC, client_id
                       ) AS place
                FROM matched WHERE NOT own_trade GROUP BY is_buy, client_id
              ) ranked
              WHERE place <= ",
        );
        sql.push_bind(i64::from(limit));
        sql.push(" ORDER BY is_buy, place");
        let rows = sql
            .build_query_as::<PartnerRow>()
            .fetch_all(&self.pool)
            .await
            .map_err(map_sqlx)?;
        let mut partners = TradingPartners::default();
        for row in rows {
            let side = if row.is_buy {
                &mut partners.suppliers
            } else {
                &mut partners.customers
            };
            side.push(TradingPartner {
                name: row.partner,
                total: money(row.total),
                trades: count(row.trades),
                last_traded_at: row.last_traded_at,
            });
        }
        Ok(partners)
    }
}
