//! The workspace's shopping list: entries, their lines and its settings.

use std::collections::HashMap;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use iskworks_core::esi_scope::MARKET_ORDERS_SCOPE;
use iskworks_core::fitting::FitId;
use iskworks_core::shopping_list::{
    fixed_quantity, validated_line_quantity, validated_quantity, CharacterTradeSync,
    NewShoppingEntry, ShoppingEntry, ShoppingEntryId, ShoppingEntryKind, ShoppingEntryLine,
    ShoppingLine, ShoppingListRepository, ShoppingListSettings, ShoppingPurchase,
    SHOPPING_BUILDS_MAX,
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

/// Whether entry `e` still counts: no Epic made from its Build since it was
/// added, other than canceled ones. A completed Epic still replaces it.
const COUNTED: &str = "NOT EXISTS (SELECT 1 FROM orders o \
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

fn line_arrays(lines: &[ShoppingLine]) -> Result<(Vec<i64>, Vec<i64>), StoreError> {
    lines
        .iter()
        .map(|line| Ok((line.type_id, to_db(line.quantity)?)))
        .collect()
}

async fn insert_lines(
    tx: &mut Transaction<'_, Postgres>,
    entry_id: Uuid,
    lines: &[ShoppingLine],
) -> Result<(), StoreError> {
    let (type_ids, quantities) = line_arrays(lines)?;
    sqlx::query(
        "INSERT INTO shopping_list_lines (entry_id, type_id, quantity) \
         SELECT $1, * FROM unnest($2::bigint[], $3::bigint[])",
    )
    .bind(entry_id)
    .bind(&type_ids)
    .bind(&quantities)
    .execute(&mut **tx)
    .await
    .map_err(persistence)?;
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
    label: String,
    quantity: i64,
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
        let row: Option<(Option<i64>, Option<i64>, bool)> = sqlx::query_as(
            "SELECT region_id, location_id, include_epics FROM shopping_lists \
             WHERE workspace_id = $1",
        )
        .bind(workspace_id.0)
        .fetch_optional(&self.pool)
        .await
        .map_err(persistence)?;
        Ok(row.map_or_else(
            ShoppingListSettings::default,
            |(region_id, location_id, include_epics)| ShoppingListSettings {
                market: region_id.map(|region_id| MarketScope {
                    region_id,
                    location_id,
                }),
                include_epics,
            },
        ))
    }

    async fn save_shopping_settings(
        &self,
        workspace_id: WorkspaceId,
        settings: ShoppingListSettings,
    ) -> Result<(), StoreError> {
        sqlx::query(
            "INSERT INTO shopping_lists (workspace_id, region_id, location_id, include_epics) \
             VALUES ($1, $2, $3, $4) \
             ON CONFLICT (workspace_id) DO UPDATE SET region_id = excluded.region_id, \
               location_id = excluded.location_id, include_epics = excluded.include_epics, \
               updated_at = now()",
        )
        .bind(workspace_id.0)
        .bind(settings.market.map(|market| market.region_id))
        .bind(settings.market.and_then(|market| market.location_id))
        .bind(settings.include_epics)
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
        let rows: Vec<EntryRow> = sqlx::query_as(&format!(
            "SELECT e.id, e.kind, e.build_id, e.fit_id, \
               COALESCE(b.display_name, e.label) AS label, e.quantity, e.added_at \
             FROM shopping_list_entries e LEFT JOIN builds b ON b.id = e.build_id \
             WHERE e.workspace_id = $1 AND {COUNTED} ORDER BY e.added_at, e.id"
        ))
        .bind(workspace_id.0)
        .fetch_all(&self.pool)
        .await
        .map_err(persistence)?;
        let ids: Vec<Uuid> = rows.iter().map(|row| row.id).collect();
        let line_rows: Vec<(Uuid, i64, i64, DateTime<Utc>)> = sqlx::query_as(
            "SELECT l.entry_id, l.type_id, l.quantity, \
               CASE WHEN e.kind = 'items' THEN l.added_at ELSE e.added_at END \
             FROM shopping_list_lines l JOIN shopping_list_entries e ON e.id = l.entry_id \
             WHERE l.entry_id = ANY($1) ORDER BY l.type_id",
        )
        .bind(&ids)
        .fetch_all(&self.pool)
        .await
        .map_err(persistence)?;
        let mut lines: HashMap<Uuid, Vec<ShoppingEntryLine>> = HashMap::new();
        for (entry_id, type_id, quantity, added_at) in line_rows {
            lines.entry(entry_id).or_default().push(ShoppingEntryLine {
                type_id,
                quantity: from_db(quantity)?,
                added_at,
            });
        }
        rows.into_iter()
            .map(|row| {
                Ok(ShoppingEntry {
                    kind: ShoppingEntryKind::from_db(&row.kind).ok_or(StoreError::InvalidData)?,
                    build_id: row.build_id.map(BuildId),
                    fit_id: row.fit_id.map(FitId),
                    label: row.label,
                    quantity: from_db(row.quantity)?,
                    added_at: row.added_at,
                    lines: lines.remove(&row.id).unwrap_or_default(),
                    id: ShoppingEntryId(row.id),
                })
            })
            .collect()
    }

    async fn add_shopping_build(
        &self,
        workspace_id: WorkspaceId,
        build_id: BuildId,
    ) -> Result<ShoppingEntryId, StoreError> {
        let is_root: Option<bool> = sqlx::query_scalar(
            "SELECT COALESCE(plan_root_build_id = id, false) FROM builds \
             WHERE workspace_id = $1 AND id = $2",
        )
        .bind(workspace_id.0)
        .bind(build_id.0)
        .fetch_optional(&self.pool)
        .await
        .map_err(persistence)?;
        if !is_root.ok_or(StoreError::NotFound)? {
            return Err(StoreError::Validation(
                "only a plan's own Build can be added, not one it produces from".to_string(),
            ));
        }
        let others: i64 = sqlx::query_scalar(&format!(
            "SELECT count(*) FROM shopping_list_entries e \
             WHERE e.workspace_id = $1 AND e.kind = 'build' AND e.build_id <> $2 AND {COUNTED}"
        ))
        .bind(workspace_id.0)
        .bind(build_id.0)
        .fetch_one(&self.pool)
        .await
        .map_err(persistence)?;
        if from_db(others)? >= SHOPPING_BUILDS_MAX as u64 {
            return Err(StoreError::Validation(format!(
                "a shopping list holds at most {SHOPPING_BUILDS_MAX} Builds"
            )));
        }
        sqlx::query_scalar(
            "INSERT INTO shopping_list_entries (id, workspace_id, kind, build_id, label) \
             SELECT $1, workspace_id, 'build', id, left(display_name, 200) \
             FROM builds WHERE workspace_id = $2 AND id = $3 \
             ON CONFLICT (workspace_id, build_id) WHERE build_id IS NOT NULL \
               DO UPDATE SET added_at = excluded.added_at, label = excluded.label \
             RETURNING id",
        )
        .bind(Uuid::new_v4())
        .bind(workspace_id.0)
        .bind(build_id.0)
        .fetch_optional(&self.pool)
        .await
        .map_err(persistence)?
        .map(ShoppingEntryId)
        .ok_or(StoreError::NotFound)
    }

    async fn add_shopping_fit(
        &self,
        workspace_id: WorkspaceId,
        fit_id: FitId,
        entry: NewShoppingEntry,
    ) -> Result<ShoppingEntryId, StoreError> {
        let mut tx = self.pool.begin().await.map_err(persistence)?;
        let row: Option<(Uuid, i64)> = sqlx::query_as(
            "INSERT INTO shopping_list_entries AS e \
               (id, workspace_id, kind, fit_id, label, quantity) \
             SELECT $1, workspace_id, 'fit', id, $4, $5 \
             FROM fits WHERE workspace_id = $2 AND id = $3 \
             ON CONFLICT (workspace_id, fit_id) WHERE fit_id IS NOT NULL \
               DO UPDATE SET label = excluded.label, quantity = e.quantity + excluded.quantity \
             RETURNING e.id, e.quantity",
        )
        .bind(Uuid::new_v4())
        .bind(workspace_id.0)
        .bind(fit_id.0)
        .bind(&entry.label)
        .bind(to_db(entry.quantity)?)
        .fetch_optional(&mut *tx)
        .await
        .map_err(persistence)?;
        let (id, quantity) = row.ok_or(StoreError::NotFound)?;
        validated_quantity(from_db(quantity)?)?;
        sqlx::query("DELETE FROM shopping_list_lines WHERE entry_id = $1")
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(persistence)?;
        insert_lines(&mut tx, id, &entry.lines).await?;
        tx.commit().await.map_err(persistence)?;
        Ok(ShoppingEntryId(id))
    }

    async fn add_shopping_invention(
        &self,
        workspace_id: WorkspaceId,
        entry: NewShoppingEntry,
    ) -> Result<ShoppingEntryId, StoreError> {
        let id = Uuid::new_v4();
        let mut tx = self.pool.begin().await.map_err(persistence)?;
        sqlx::query(
            "INSERT INTO shopping_list_entries (id, workspace_id, kind, label, quantity) \
             VALUES ($1, $2, 'invention', $3, $4)",
        )
        .bind(id)
        .bind(workspace_id.0)
        .bind(&entry.label)
        .bind(to_db(entry.quantity)?)
        .execute(&mut *tx)
        .await
        .map_err(persistence)?;
        insert_lines(&mut tx, id, &entry.lines).await?;
        tx.commit().await.map_err(persistence)?;
        Ok(ShoppingEntryId(id))
    }

    async fn add_shopping_items(
        &self,
        workspace_id: WorkspaceId,
        lines: Vec<ShoppingLine>,
    ) -> Result<(), StoreError> {
        let (type_ids, quantities) = line_arrays(&lines)?;
        let mut tx = self.pool.begin().await.map_err(persistence)?;
        let entry_id = items_entry(&mut tx, workspace_id).await?;
        let totals: Vec<i64> = sqlx::query_scalar(
            "INSERT INTO shopping_list_lines AS l (entry_id, type_id, quantity) \
             SELECT $1, * FROM unnest($2::bigint[], $3::bigint[]) \
             ON CONFLICT (entry_id, type_id) \
               DO UPDATE SET quantity = l.quantity + excluded.quantity \
             RETURNING l.quantity",
        )
        .bind(entry_id)
        .bind(&type_ids)
        .bind(&quantities)
        .fetch_all(&mut *tx)
        .await
        .map_err(persistence)?;
        for total in totals {
            validated_line_quantity(from_db(total)?)?;
        }
        tx.commit().await.map_err(persistence)
    }

    async fn set_shopping_item(
        &self,
        workspace_id: WorkspaceId,
        type_id: i64,
        quantity: u64,
    ) -> Result<(), StoreError> {
        let mut tx = self.pool.begin().await.map_err(persistence)?;
        let entry_id = items_entry(&mut tx, workspace_id).await?;
        if quantity > 0 {
            sqlx::query(
                "INSERT INTO shopping_list_lines (entry_id, type_id, quantity) \
                 VALUES ($1, $2, $3) \
                 ON CONFLICT (entry_id, type_id) DO UPDATE SET quantity = excluded.quantity",
            )
            .bind(entry_id)
            .bind(type_id)
            .bind(to_db(quantity)?)
            .execute(&mut *tx)
            .await
            .map_err(persistence)?;
        } else {
            sqlx::query("DELETE FROM shopping_list_lines WHERE entry_id = $1 AND type_id = $2")
                .bind(entry_id)
                .bind(type_id)
                .execute(&mut *tx)
                .await
                .map_err(persistence)?;
            sqlx::query(
                "DELETE FROM shopping_list_entries e WHERE e.id = $1 AND NOT EXISTS \
                   (SELECT 1 FROM shopping_list_lines l WHERE l.entry_id = e.id)",
            )
            .bind(entry_id)
            .execute(&mut *tx)
            .await
            .map_err(persistence)?;
        }
        tx.commit().await.map_err(persistence)
    }

    async fn set_shopping_quantity(
        &self,
        workspace_id: WorkspaceId,
        id: ShoppingEntryId,
        quantity: u64,
    ) -> Result<(), StoreError> {
        let kind: Option<String> = sqlx::query_scalar(
            "SELECT kind FROM shopping_list_entries WHERE workspace_id = $1 AND id = $2",
        )
        .bind(workspace_id.0)
        .bind(id.0)
        .fetch_optional(&self.pool)
        .await
        .map_err(persistence)?;
        let kind = ShoppingEntryKind::from_db(&kind.ok_or(StoreError::NotFound)?)
            .ok_or(StoreError::InvalidData)?;
        if !kind.has_quantity() {
            return Err(fixed_quantity());
        }
        sqlx::query(
            "UPDATE shopping_list_entries SET quantity = $3 WHERE workspace_id = $1 AND id = $2",
        )
        .bind(workspace_id.0)
        .bind(id.0)
        .bind(to_db(quantity)?)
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

    async fn market_purchases(
        &self,
        workspace_id: WorkspaceId,
        type_ids: &[i64],
        since: DateTime<Utc>,
        recorded: bool,
    ) -> Result<Vec<ShoppingPurchase>, StoreError> {
        // Disconnected characters are left out, as in Finance, which is
        // where a purchase gets recorded.
        let rows: Vec<PurchaseRow> = sqlx::query_as(
            "SELECT w.id, w.type_id, c.character_name, w.quantity, w.unit_price, w.transacted_at \
             FROM esi_wallet_transactions w JOIN eve_connections c ON c.id = w.connection_id \
             WHERE c.workspace_id = $1 AND c.disconnected_at IS NULL \
               AND w.is_buy AND w.is_personal \
               AND w.type_id = ANY($2) AND w.transacted_at >= $3 \
               AND $4 = EXISTS (SELECT 1 FROM inventory_event_sources s \
                 WHERE s.observation_id = w.id AND s.accounting_effect_kind = 'purchase' \
                   AND s.reverted_at IS NULL) \
             ORDER BY w.transacted_at DESC, w.id",
        )
        .bind(workspace_id.0)
        .bind(type_ids)
        .bind(since)
        .bind(recorded)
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
