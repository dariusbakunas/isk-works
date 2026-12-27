//! The workspace's shopping list: entries, their lines and its settings.

use std::collections::HashMap;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use iskworks_core::esi_scope::MARKET_ORDERS_SCOPE;
use iskworks_core::fitting::FitId;
use iskworks_core::order::OrderId;
use iskworks_core::shopping_list::{
    validated_line_quantity, validated_quantity, CharacterTradeSync, ShoppingAddition,
    ShoppingEntry, ShoppingEntryId, ShoppingEntryKind, ShoppingEntryLine, ShoppingLine,
    ShoppingListRepository, ShoppingListSettings, ShoppingOrigin, ShoppingPurchase,
};
use iskworks_core::{BuildId, CharacterSourceKind, MarketScope, Money, StoreError, WorkspaceId};
use rust_decimal::Decimal;
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

#[derive(Clone)]
pub struct PgShoppingListRepository {
    pool: PgPool,
}

impl PgShoppingListRepository {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

/// Whether an Epic was made from entry `e`'s Build since it was added, other
/// than a canceled one.
const BECAME_EPIC: &str = "EXISTS (SELECT 1 FROM orders o \
     WHERE o.source_build_id = e.build_id AND o.workspace_id = e.workspace_id \
       AND o.canceled_at IS NULL AND o.created_at > e.added_at)";

fn persistence(error: sqlx::Error) -> StoreError {
    StoreError::Persistence(error.to_string())
}

fn to_db(quantity: u64) -> Result<i64, StoreError> {
    i64::try_from(quantity).map_err(|_| StoreError::OutOfRange)
}

fn from_db(quantity: i64) -> Result<u64, StoreError> {
    u64::try_from(quantity).map_err(|_| StoreError::InvalidData)
}

/// Adds the lines to an entry's own, each `(type, to buy, from stock)`.
async fn add_lines(
    tx: &mut Transaction<'_, Postgres>,
    entry_id: Uuid,
    lines: &[(i64, u64, u64)],
) -> Result<(), StoreError> {
    let mut type_ids = Vec::with_capacity(lines.len());
    let mut quantities = Vec::with_capacity(lines.len());
    let mut from_stock = Vec::with_capacity(lines.len());
    for &(type_id, quantity, stock) in lines {
        type_ids.push(type_id);
        quantities.push(to_db(quantity)?);
        from_stock.push(to_db(stock)?);
    }
    let totals: Vec<i64> = sqlx::query_scalar(
        "INSERT INTO shopping_list_lines AS l (entry_id, type_id, quantity, from_stock) \
         SELECT $1, * FROM unnest($2::bigint[], $3::bigint[], $4::bigint[]) \
         ON CONFLICT (entry_id, type_id) DO UPDATE \
           SET quantity = l.quantity + excluded.quantity, \
               from_stock = l.from_stock + excluded.from_stock \
         RETURNING l.quantity",
    )
    .bind(entry_id)
    .bind(&type_ids)
    .bind(&quantities)
    .bind(&from_stock)
    .fetch_all(&mut **tx)
    .await
    .map_err(persistence)?;
    for total in totals.into_iter().filter(|&total| total > 0) {
        validated_line_quantity(from_db(total)?)?;
    }
    Ok(())
}

/// Refuses a Build that belongs to another plan, and an Epic whose Build is
/// on the list already.
async fn check_origin(
    tx: &mut Transaction<'_, Postgres>,
    workspace_id: WorkspaceId,
    origin: ShoppingOrigin,
) -> Result<(), StoreError> {
    match origin {
        ShoppingOrigin::Build(build_id) => {
            let is_root: Option<bool> = sqlx::query_scalar(
                "SELECT COALESCE(plan_root_build_id = id, false) FROM builds \
                 WHERE workspace_id = $1 AND id = $2",
            )
            .bind(workspace_id.0)
            .bind(build_id.0)
            .fetch_optional(&mut **tx)
            .await
            .map_err(persistence)?;
            if !is_root.ok_or(StoreError::NotFound)? {
                return Err(StoreError::Validation(
                    "only a plan's own Build can be added, not one it produces from".to_string(),
                ));
            }
        }
        ShoppingOrigin::Epic(order_id) => {
            let its_build: Option<String> = sqlx::query_scalar(&format!(
                "SELECT e.label FROM shopping_list_entries e \
                 JOIN orders epic ON epic.source_build_id = e.build_id \
                   AND epic.workspace_id = e.workspace_id AND epic.created_at > e.added_at \
                 WHERE e.workspace_id = $1 AND epic.id = $2 AND {BECAME_EPIC}"
            ))
            .bind(workspace_id.0)
            .bind(order_id.0)
            .fetch_optional(&mut **tx)
            .await
            .map_err(persistence)?;
            if let Some(label) = its_build {
                return Err(StoreError::Validation(format!(
                    "the Build this Epic was made from, {label}, is already on the list: \
                     remove it there first"
                )));
            }
        }
        ShoppingOrigin::Fit(_) | ShoppingOrigin::Invention => {}
    }
    Ok(())
}

/// The loose-items entry's id, created when missing.
async fn items_entry(
    tx: &mut Transaction<'_, Postgres>,
    workspace_id: WorkspaceId,
) -> Result<Uuid, StoreError> {
    // The no-op update makes `RETURNING` answer for an existing row too.
    sqlx::query_scalar(
        "INSERT INTO shopping_list_entries (id, workspace_id, kind, label) \
         VALUES ($1, $2, 'items', 'Items') \
         ON CONFLICT (workspace_id) WHERE kind = 'items' DO UPDATE SET label = excluded.label \
         RETURNING id",
    )
    .bind(Uuid::new_v4())
    .bind(workspace_id.0)
    .fetch_one(&mut **tx)
    .await
    .map_err(persistence)
}

#[derive(sqlx::FromRow)]
struct EntryRow {
    id: Uuid,
    kind: String,
    build_id: Option<Uuid>,
    fit_id: Option<Uuid>,
    order_id: Option<Uuid>,
    label: String,
    quantity: i64,
    added_at: DateTime<Utc>,
}

#[derive(sqlx::FromRow)]
struct LineRow {
    entry_id: Uuid,
    type_id: i64,
    quantity: i64,
    bought: i64,
    added_at: DateTime<Utc>,
}

#[derive(sqlx::FromRow)]
struct PurchaseRow {
    id: Uuid,
    type_id: i64,
    character_name: String,
    quantity: i64,
    unit_price: Decimal,
    transacted_at: DateTime<Utc>,
}

#[async_trait]
impl ShoppingListRepository for PgShoppingListRepository {
    async fn shopping_settings(
        &self,
        workspace_id: WorkspaceId,
    ) -> Result<ShoppingListSettings, StoreError> {
        let row: Option<(Option<i64>, Option<i64>)> = sqlx::query_as(
            "SELECT region_id, location_id FROM shopping_lists WHERE workspace_id = $1",
        )
        .bind(workspace_id.0)
        .fetch_optional(&self.pool)
        .await
        .map_err(persistence)?;
        Ok(ShoppingListSettings {
            market: row.and_then(|(region_id, location_id)| {
                region_id.map(|region_id| MarketScope {
                    region_id,
                    location_id,
                })
            }),
        })
    }

    async fn save_shopping_settings(
        &self,
        workspace_id: WorkspaceId,
        settings: ShoppingListSettings,
    ) -> Result<(), StoreError> {
        sqlx::query(
            "INSERT INTO shopping_lists (workspace_id, region_id, location_id) \
             VALUES ($1, $2, $3) \
             ON CONFLICT (workspace_id) DO UPDATE SET region_id = excluded.region_id, \
               location_id = excluded.location_id, updated_at = now()",
        )
        .bind(workspace_id.0)
        .bind(settings.market.map(|market| market.region_id))
        .bind(settings.market.and_then(|market| market.location_id))
        .execute(&self.pool)
        .await
        .map_err(persistence)?;
        Ok(())
    }

    async fn shopping_entries(
        &self,
        workspace_id: WorkspaceId,
    ) -> Result<Vec<ShoppingEntry>, StoreError> {
        // A Build goes by its current name; everything else by the label it
        // was added with.
        let rows: Vec<EntryRow> = sqlx::query_as(
            "SELECT e.id, e.kind, e.build_id, e.fit_id, e.order_id, \
               COALESCE(b.display_name, e.label) AS label, e.quantity, e.added_at \
             FROM shopping_list_entries e LEFT JOIN builds b ON b.id = e.build_id \
             WHERE e.workspace_id = $1 ORDER BY e.added_at, e.id",
        )
        .bind(workspace_id.0)
        .fetch_all(&self.pool)
        .await
        .map_err(persistence)?;
        let ids: Vec<Uuid> = rows.iter().map(|row| row.id).collect();
        let line_rows: Vec<LineRow> = sqlx::query_as(
            "SELECT entry_id, type_id, quantity, bought, added_at FROM shopping_list_lines \
             WHERE entry_id = ANY($1) ORDER BY type_id",
        )
        .bind(&ids)
        .fetch_all(&self.pool)
        .await
        .map_err(persistence)?;
        let mut lines: HashMap<Uuid, Vec<ShoppingEntryLine>> = HashMap::new();
        for row in line_rows {
            lines
                .entry(row.entry_id)
                .or_default()
                .push(ShoppingEntryLine {
                    type_id: row.type_id,
                    quantity: from_db(row.quantity)?,
                    bought: from_db(row.bought)?,
                    added_at: row.added_at,
                });
        }
        rows.into_iter()
            .map(|row| {
                Ok(ShoppingEntry {
                    kind: ShoppingEntryKind::from_db(&row.kind).ok_or(StoreError::InvalidData)?,
                    build_id: row.build_id.map(BuildId),
                    fit_id: row.fit_id.map(FitId),
                    order_id: row.order_id.map(OrderId),
                    label: row.label,
                    quantity: from_db(row.quantity)?,
                    added_at: row.added_at,
                    lines: lines.remove(&row.id).unwrap_or_default(),
                    id: ShoppingEntryId(row.id),
                })
            })
            .collect()
    }

    async fn shopping_claims(
        &self,
        workspace_id: WorkspaceId,
    ) -> Result<Vec<ShoppingLine>, StoreError> {
        let rows: Vec<(i64, i64)> = sqlx::query_as(&format!(
            "SELECT l.type_id, SUM(l.from_stock + l.bought)::bigint \
             FROM shopping_list_lines l JOIN shopping_list_entries e ON e.id = l.entry_id \
             WHERE e.workspace_id = $1 AND e.kind IN ('build', 'invention', 'fit') \
               AND NOT {BECAME_EPIC} \
             GROUP BY l.type_id ORDER BY l.type_id"
        ))
        .bind(workspace_id.0)
        .fetch_all(&self.pool)
        .await
        .map_err(persistence)?;
        rows.into_iter()
            .map(|(type_id, quantity)| {
                Ok(ShoppingLine {
                    type_id,
                    quantity: from_db(quantity)?,
                })
            })
            .collect()
    }

    async fn add_shopping_entry(
        &self,
        workspace_id: WorkspaceId,
        addition: ShoppingAddition,
    ) -> Result<(), StoreError> {
        let mut tx = self.pool.begin().await.map_err(persistence)?;
        check_origin(&mut tx, workspace_id, addition.origin).await?;
        // A Build added again counts from now: an Epic made from it before
        // has nothing to do with the new one.
        let (kind, id, from, again) = match addition.origin {
            ShoppingOrigin::Build(id) => (
                "build",
                Some(id.0),
                "builds",
                "quantity = e.quantity + excluded.quantity, added_at = excluded.added_at",
            ),
            ShoppingOrigin::Fit(id) => (
                "fit",
                Some(id.0),
                "fits",
                "quantity = e.quantity + excluded.quantity",
            ),
            ShoppingOrigin::Epic(id) => ("epic", Some(id.0), "orders", "quantity = 1"),
            ShoppingOrigin::Invention => ("invention", None, "", ""),
        };
        let query = match id {
            Some(_) => {
                let column = if kind == "epic" { "order" } else { kind };
                format!(
                    "INSERT INTO shopping_list_entries AS e \
                       (id, workspace_id, kind, label, quantity, {column}_id) \
                     SELECT $1, workspace_id, '{kind}', $3, $4, id \
                     FROM {from} WHERE workspace_id = $2 AND id = $5 \
                     ON CONFLICT (workspace_id, {column}_id) WHERE {column}_id IS NOT NULL \
                       DO UPDATE SET label = excluded.label, {again} \
                     RETURNING e.id, e.quantity"
                )
            }
            None => format!(
                "INSERT INTO shopping_list_entries AS e (id, workspace_id, kind, label, quantity) \
                 SELECT $1, $2, '{kind}', $3, $4 WHERE $5::uuid IS NULL \
                 RETURNING e.id, e.quantity"
            ),
        };
        let row: Option<(Uuid, i64)> = sqlx::query_as(&query)
            .bind(Uuid::new_v4())
            .bind(workspace_id.0)
            .bind(&addition.label)
            .bind(to_db(addition.quantity)?)
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(persistence)?;
        let (entry_id, quantity) = row.ok_or(StoreError::NotFound)?;
        validated_quantity(from_db(quantity)?)?;
        let lines: Vec<_> = addition
            .lines
            .iter()
            .map(|line| (line.type_id, line.quantity, line.from_stock))
            .collect();
        add_lines(&mut tx, entry_id, &lines).await?;
        tx.commit().await.map_err(persistence)
    }

    async fn add_shopping_items(
        &self,
        workspace_id: WorkspaceId,
        lines: Vec<ShoppingLine>,
    ) -> Result<(), StoreError> {
        let mut tx = self.pool.begin().await.map_err(persistence)?;
        let entry_id = items_entry(&mut tx, workspace_id).await?;
        let lines: Vec<_> = lines
            .iter()
            .map(|line| (line.type_id, line.quantity, 0))
            .collect();
        add_lines(&mut tx, entry_id, &lines).await?;
        tx.commit().await.map_err(persistence)
    }

    async fn set_shopping_line(
        &self,
        workspace_id: WorkspaceId,
        id: ShoppingEntryId,
        type_id: i64,
        quantity: u64,
    ) -> Result<(), StoreError> {
        let mut tx = self.pool.begin().await.map_err(persistence)?;
        // A line that stock covers part of stays, to remember that.
        let removed = sqlx::query(
            "DELETE FROM shopping_list_lines l USING shopping_list_entries e \
             WHERE e.id = l.entry_id AND e.workspace_id = $1 AND e.id = $2 AND l.type_id = $3 \
               AND $4::bigint = 0 AND l.from_stock = 0",
        )
        .bind(workspace_id.0)
        .bind(id.0)
        .bind(type_id)
        .bind(to_db(quantity)?)
        .execute(&mut *tx)
        .await
        .map_err(persistence)?;
        if removed.rows_affected() > 0 {
            sqlx::query(
                "DELETE FROM shopping_list_entries e WHERE e.id = $1 AND NOT EXISTS \
                   (SELECT 1 FROM shopping_list_lines l WHERE l.entry_id = e.id)",
            )
            .bind(id.0)
            .execute(&mut *tx)
            .await
            .map_err(persistence)?;
        } else {
            let updated = sqlx::query(
                "UPDATE shopping_list_lines l SET quantity = $4, bought = LEAST(l.bought, $4) \
                 FROM shopping_list_entries e \
                 WHERE e.id = l.entry_id AND e.workspace_id = $1 AND e.id = $2 \
                   AND l.type_id = $3",
            )
            .bind(workspace_id.0)
            .bind(id.0)
            .bind(type_id)
            .bind(to_db(quantity)?)
            .execute(&mut *tx)
            .await
            .map_err(persistence)?;
            if updated.rows_affected() == 0 {
                return Err(StoreError::NotFound);
            }
        }
        tx.commit().await.map_err(persistence)
    }

    async fn set_shopping_bought(
        &self,
        workspace_id: WorkspaceId,
        type_ids: &[i64],
        bought: bool,
    ) -> Result<(), StoreError> {
        sqlx::query(
            "UPDATE shopping_list_lines l SET bought = CASE WHEN $3 THEN l.quantity ELSE 0 END \
             FROM shopping_list_entries e \
             WHERE e.id = l.entry_id AND e.workspace_id = $1 AND l.type_id = ANY($2)",
        )
        .bind(workspace_id.0)
        .bind(type_ids)
        .bind(bought)
        .execute(&self.pool)
        .await
        .map_err(persistence)?;
        Ok(())
    }

    async fn remove_shopping_entry(
        &self,
        workspace_id: WorkspaceId,
        id: ShoppingEntryId,
    ) -> Result<(), StoreError> {
        let result =
            sqlx::query("DELETE FROM shopping_list_entries WHERE workspace_id = $1 AND id = $2")
                .bind(workspace_id.0)
                .bind(id.0)
                .execute(&self.pool)
                .await
                .map_err(persistence)?;
        if result.rows_affected() == 0 {
            return Err(StoreError::NotFound);
        }
        Ok(())
    }

    async fn clear_shopping_list(&self, workspace_id: WorkspaceId) -> Result<(), StoreError> {
        sqlx::query("DELETE FROM shopping_list_entries WHERE workspace_id = $1")
            .bind(workspace_id.0)
            .execute(&self.pool)
            .await
            .map_err(persistence)?;
        Ok(())
    }

    async fn unrecorded_purchases(
        &self,
        workspace_id: WorkspaceId,
        type_ids: &[i64],
        since: DateTime<Utc>,
    ) -> Result<Vec<ShoppingPurchase>, StoreError> {
        // Disconnected characters are left out, as in Finance, which is
        // where a purchase gets recorded.
        let rows: Vec<PurchaseRow> = sqlx::query_as(
            "SELECT w.id, w.type_id, c.character_name, w.quantity, w.unit_price, w.transacted_at \
             FROM esi_wallet_transactions w JOIN eve_connections c ON c.id = w.connection_id \
             WHERE c.workspace_id = $1 AND c.disconnected_at IS NULL \
               AND w.is_buy AND w.is_personal \
               AND w.type_id = ANY($2) AND w.transacted_at >= $3 \
               AND NOT EXISTS (SELECT 1 FROM inventory_event_sources s \
                 WHERE s.observation_id = w.id AND s.accounting_effect_kind = 'purchase' \
                   AND s.reverted_at IS NULL) \
             ORDER BY w.transacted_at DESC, w.id",
        )
        .bind(workspace_id.0)
        .bind(type_ids)
        .bind(since)
        .fetch_all(&self.pool)
        .await
        .map_err(persistence)?;
        rows.into_iter()
            .map(|row| {
                Ok(ShoppingPurchase {
                    observation_id: row.id,
                    type_id: row.type_id,
                    character_name: row.character_name,
                    quantity: from_db(row.quantity)?,
                    unit_price: Money(row.unit_price),
                    transacted_at: row.transacted_at,
                })
            })
            .collect()
    }

    async fn trade_syncs(
        &self,
        workspace_id: WorkspaceId,
    ) -> Result<Vec<CharacterTradeSync>, StoreError> {
        type Row = (String, bool, Option<DateTime<Utc>>, Option<DateTime<Utc>>);
        let rows: Vec<Row> = sqlx::query_as(
            "SELECT c.character_name, $2 = ANY(c.granted_scopes), \
               orders.observed_at, purchases.observed_at \
             FROM eve_connections c \
             LEFT JOIN character_source_sync_state orders \
               ON orders.connection_id = c.id AND orders.source_kind = $3 \
             LEFT JOIN character_source_sync_state purchases \
               ON purchases.connection_id = c.id AND purchases.source_kind = $4 \
             WHERE c.workspace_id = $1 AND c.disconnected_at IS NULL \
             ORDER BY c.character_name, c.id",
        )
        .bind(workspace_id.0)
        .bind(MARKET_ORDERS_SCOPE)
        .bind(CharacterSourceKind::MarketOrders.as_db_str())
        .bind(CharacterSourceKind::WalletTransactions.as_db_str())
        .fetch_all(&self.pool)
        .await
        .map_err(persistence)?;
        Ok(rows
            .into_iter()
            .map(
                |(character_name, orders_allowed, orders_synced_at, purchases_synced_at)| {
                    CharacterTradeSync {
                        character_name,
                        orders_allowed,
                        orders_synced_at,
                        purchases_synced_at,
                    }
                },
            )
            .collect())
    }
}
