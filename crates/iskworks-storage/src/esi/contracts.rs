//! The characters' contracts per connection, with their items and auction
//! bids (the `contracts` character source).

use std::collections::HashMap;

use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};
use iskworks_core::contracts::{
    CharacterContract, CharacterContractRepository, ContractAvailability, ContractBid,
    ContractCharacter, ContractItem, ContractStatus, ContractType, StoredContract,
    MAX_CONTRACT_ITEM_ATTEMPTS,
};
use iskworks_core::esi_scope::CONTRACTS_SCOPE;
use iskworks_core::{
    CharacterConnectionReader, CharacterSourceKind, ConnectedCharacterId, MarketRefreshState,
    StoreError, WorkspaceId,
};
use rust_decimal::Decimal;
use serde_json::Value;
use uuid::Uuid;

use super::{map_sqlx, PgEsiRepository};

/// The first retry after a failed items fetch; it doubles per failure.
const ITEMS_RETRY_BASE: Duration = Duration::minutes(5);
const ITEMS_RETRY_CAP: Duration = Duration::hours(6);

/// How long to wait after the `attempts`-th failed items fetch.
pub(super) fn items_retry_after(attempts: i32) -> Duration {
    let doublings = u32::try_from(attempts.saturating_sub(1).clamp(0, 16)).unwrap_or(0);
    let wait = ITEMS_RETRY_BASE * 2_i32.saturating_pow(doublings);
    wait.min(ITEMS_RETRY_CAP)
}

impl PgEsiRepository {
    pub(super) async fn upsert_contracts(
        &self,
        connection_id: ConnectedCharacterId,
        contracts: &[CharacterContract],
        observed_at: DateTime<Utc>,
    ) -> Result<(), StoreError> {
        let mut tx = self.pool.begin().await.map_err(map_sqlx)?;
        for contract in contracts {
            sqlx::query(
                r#"INSERT INTO character_contracts (
                     connection_id, workspace_id, contract_id, contract_type, status,
                     availability, for_corporation, title, issuer_id, issuer_corporation_id,
                     assignee_id, acceptor_id, date_issued, date_expired, date_accepted,
                     date_completed, days_to_complete, start_location_id, end_location_id,
                     price, buyout, reward, collateral, volume,
                     first_seen_at, last_seen_at, status_changed_at
                   )
                   SELECT $1, c.workspace_id, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12,
                          $13, $14, $15, $16, $17, $18, $19, $20, $21, $22, $23,
                          $24, $24, CASE WHEN $4 = 'outstanding' THEN NULL ELSE $24 END
                   FROM eve_connections c WHERE c.id = $1
                   ON CONFLICT (connection_id, contract_id) DO UPDATE SET
                     contract_type = EXCLUDED.contract_type,
                     status = EXCLUDED.status,
                     availability = EXCLUDED.availability,
                     for_corporation = EXCLUDED.for_corporation,
                     title = EXCLUDED.title,
                     issuer_id = EXCLUDED.issuer_id,
                     issuer_corporation_id = EXCLUDED.issuer_corporation_id,
                     assignee_id = EXCLUDED.assignee_id,
                     acceptor_id = EXCLUDED.acceptor_id,
                     date_issued = EXCLUDED.date_issued,
                     date_expired = EXCLUDED.date_expired,
                     date_accepted = EXCLUDED.date_accepted,
                     date_completed = EXCLUDED.date_completed,
                     days_to_complete = EXCLUDED.days_to_complete,
                     start_location_id = EXCLUDED.start_location_id,
                     end_location_id = EXCLUDED.end_location_id,
                     price = EXCLUDED.price,
                     buyout = EXCLUDED.buyout,
                     reward = EXCLUDED.reward,
                     collateral = EXCLUDED.collateral,
                     volume = EXCLUDED.volume,
                     last_seen_at = EXCLUDED.last_seen_at,
                     status_changed_at = CASE
                       WHEN character_contracts.status <> EXCLUDED.status
                         THEN EXCLUDED.last_seen_at
                       ELSE character_contracts.status_changed_at
                     END"#,
            )
            .bind(connection_id.0)
            .bind(contract.contract_id)
            .bind(contract.contract_type.as_db_str())
            .bind(contract.status.as_db_str())
            .bind(contract.availability.as_db_str())
            .bind(contract.for_corporation)
            .bind(contract.title.as_deref())
            .bind(contract.issuer_id)
            .bind(contract.issuer_corporation_id)
            .bind(contract.assignee_id)
            .bind(contract.acceptor_id)
            .bind(contract.date_issued)
            .bind(contract.date_expired)
            .bind(contract.date_accepted)
            .bind(contract.date_completed)
            .bind(contract.days_to_complete)
            .bind(contract.start_location_id)
            .bind(contract.end_location_id)
            .bind(contract.price)
            .bind(contract.buyout)
            .bind(contract.reward)
            .bind(contract.collateral)
            .bind(contract.volume)
            .bind(observed_at)
            .execute(&mut *tx)
            .await
            .map_err(map_sqlx)?;
        }
        // Items are stored once per workspace: a contract this character sees
        // after another one fetched its items is already fetched.
        sqlx::query(
            r#"UPDATE character_contracts mine
               SET items_fetched_at = other.items_fetched_at
               FROM character_contracts other
               WHERE mine.connection_id = $1
                 AND mine.items_fetched_at IS NULL
                 AND other.workspace_id = mine.workspace_id
                 AND other.contract_id = mine.contract_id
                 AND other.items_fetched_at IS NOT NULL"#,
        )
        .bind(connection_id.0)
        .execute(&mut *tx)
        .await
        .map_err(map_sqlx)?;
        tx.commit().await.map_err(map_sqlx)
    }

    pub(super) async fn select_contracts_needing_items(
        &self,
        connection_id: ConnectedCharacterId,
        now: DateTime<Utc>,
        limit: i64,
    ) -> Result<Vec<i64>, StoreError> {
        sqlx::query_scalar(
            r#"SELECT mine.contract_id
               FROM character_contracts mine
               WHERE mine.connection_id = $1
                 AND mine.contract_type IN ('item_exchange', 'auction')
                 AND mine.items_fetched_at IS NULL
                 AND mine.items_attempts < $3
                 AND (mine.items_next_attempt_at IS NULL OR mine.items_next_attempt_at <= $2)
                 AND (mine.status IN ('outstanding', 'in_progress') OR mine.items_attempts = 0)
                 AND NOT EXISTS (
                   SELECT 1 FROM character_contracts other
                   WHERE other.workspace_id = mine.workspace_id
                     AND other.contract_id = mine.contract_id
                     AND other.items_fetched_at IS NOT NULL
                 )
               ORDER BY mine.date_issued DESC, mine.contract_id DESC
               LIMIT $4"#,
        )
        .bind(connection_id.0)
        .bind(now)
        .bind(MAX_CONTRACT_ITEM_ATTEMPTS)
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)
    }

    pub(super) async fn insert_contract_items(
        &self,
        connection_id: ConnectedCharacterId,
        contract_id: i64,
        items: &[ContractItem],
        observed_at: DateTime<Utc>,
    ) -> Result<(), StoreError> {
        let mut tx = self.pool.begin().await.map_err(map_sqlx)?;
        let workspace_id: uuid::Uuid =
            sqlx::query_scalar("SELECT workspace_id FROM eve_connections WHERE id = $1")
                .bind(connection_id.0)
                .fetch_one(&mut *tx)
                .await
                .map_err(map_sqlx)?;
        for item in items {
            sqlx::query(
                r#"INSERT INTO character_contract_items (
                     workspace_id, contract_id, record_id, type_id, quantity, raw_quantity,
                     is_singleton, is_included
                   ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
                   ON CONFLICT (workspace_id, contract_id, record_id) DO NOTHING"#,
            )
            .bind(workspace_id)
            .bind(contract_id)
            .bind(item.record_id)
            .bind(item.type_id)
            .bind(item.quantity)
            .bind(item.raw_quantity)
            .bind(item.is_singleton)
            .bind(item.is_included)
            .execute(&mut *tx)
            .await
            .map_err(map_sqlx)?;
        }
        sqlx::query(
            "UPDATE character_contracts SET items_fetched_at = $3, items_next_attempt_at = NULL
             WHERE workspace_id = $1 AND contract_id = $2 AND items_fetched_at IS NULL",
        )
        .bind(workspace_id)
        .bind(contract_id)
        .bind(observed_at)
        .execute(&mut *tx)
        .await
        .map_err(map_sqlx)?;
        tx.commit().await.map_err(map_sqlx)
    }

    pub(super) async fn count_contract_items_failure(
        &self,
        connection_id: ConnectedCharacterId,
        contract_id: i64,
        now: DateTime<Utc>,
    ) -> Result<(), StoreError> {
        let attempts: Option<i32> = sqlx::query_scalar(
            "UPDATE character_contracts SET items_attempts = items_attempts + 1
             WHERE connection_id = $1 AND contract_id = $2
             RETURNING items_attempts",
        )
        .bind(connection_id.0)
        .bind(contract_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_sqlx)?;
        let Some(attempts) = attempts else {
            return Ok(());
        };
        sqlx::query(
            "UPDATE character_contracts SET items_next_attempt_at = $3
             WHERE connection_id = $1 AND contract_id = $2",
        )
        .bind(connection_id.0)
        .bind(contract_id)
        .bind(now + items_retry_after(attempts))
        .execute(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(())
    }

    pub(super) async fn upsert_contract_bids(
        &self,
        connection_id: ConnectedCharacterId,
        contract_id: i64,
        bids: &[ContractBid],
    ) -> Result<(), StoreError> {
        let mut tx = self.pool.begin().await.map_err(map_sqlx)?;
        for bid in bids {
            sqlx::query(
                r#"INSERT INTO character_contract_bids (
                     workspace_id, contract_id, bid_id, bidder_id, amount, date_bid
                   )
                   SELECT c.workspace_id, $2, $3, $4, $5, $6
                   FROM eve_connections c WHERE c.id = $1
                   ON CONFLICT (workspace_id, contract_id, bid_id) DO NOTHING"#,
            )
            .bind(connection_id.0)
            .bind(contract_id)
            .bind(bid.bid_id)
            .bind(bid.bidder_id)
            .bind(bid.amount)
            .bind(bid.date_bid)
            .execute(&mut *tx)
            .await
            .map_err(map_sqlx)?;
        }
        tx.commit().await.map_err(map_sqlx)
    }
}

#[derive(sqlx::FromRow)]
struct ContractRow {
    connection_id: Uuid,
    contract_id: i64,
    contract_type: String,
    status: String,
    availability: String,
    for_corporation: bool,
    title: Option<String>,
    issuer_id: i64,
    issuer_corporation_id: i64,
    assignee_id: Option<i64>,
    acceptor_id: Option<i64>,
    date_issued: DateTime<Utc>,
    date_expired: DateTime<Utc>,
    date_accepted: Option<DateTime<Utc>>,
    date_completed: Option<DateTime<Utc>>,
    days_to_complete: Option<i32>,
    start_location_id: Option<i64>,
    end_location_id: Option<i64>,
    price: Option<Decimal>,
    buyout: Option<Decimal>,
    reward: Option<Decimal>,
    collateral: Option<Decimal>,
    volume: Option<Decimal>,
    status_changed_at: Option<DateTime<Utc>>,
    items_fetched: bool,
}

impl From<ContractRow> for StoredContract {
    fn from(row: ContractRow) -> Self {
        Self {
            connection_id: ConnectedCharacterId(row.connection_id),
            contract: CharacterContract {
                contract_id: row.contract_id,
                contract_type: ContractType::from_esi(&row.contract_type),
                status: ContractStatus::from_esi(&row.status),
                availability: ContractAvailability::from_esi(&row.availability),
                for_corporation: row.for_corporation,
                title: row.title,
                issuer_id: row.issuer_id,
                issuer_corporation_id: row.issuer_corporation_id,
                assignee_id: row.assignee_id,
                acceptor_id: row.acceptor_id,
                date_issued: row.date_issued,
                date_expired: row.date_expired,
                date_accepted: row.date_accepted,
                date_completed: row.date_completed,
                days_to_complete: row.days_to_complete,
                start_location_id: row.start_location_id,
                end_location_id: row.end_location_id,
                price: row.price,
                buyout: row.buyout,
                reward: row.reward,
                collateral: row.collateral,
                volume: row.volume,
            },
            status_changed_at: row.status_changed_at,
            items_fetched: row.items_fetched,
        }
    }
}

#[derive(sqlx::FromRow)]
struct ItemRow {
    contract_id: i64,
    record_id: i64,
    type_id: i64,
    quantity: i64,
    raw_quantity: Option<i64>,
    is_singleton: bool,
    is_included: bool,
}

#[derive(sqlx::FromRow)]
struct BidRow {
    contract_id: i64,
    bid_id: i64,
    bidder_id: i64,
    amount: Decimal,
    date_bid: DateTime<Utc>,
}

fn summary_i64(summary: Option<&Value>, key: &str) -> Option<i64> {
    summary
        .and_then(|summary| summary.get(key))
        .and_then(Value::as_i64)
}

#[async_trait]
impl CharacterContractRepository for PgEsiRepository {
    async fn workspace_contracts(
        &self,
        workspace_id: WorkspaceId,
    ) -> Result<Vec<StoredContract>, StoreError> {
        let rows: Vec<ContractRow> = sqlx::query_as(
            r#"SELECT k.connection_id, k.contract_id, k.contract_type, k.status, k.availability,
                      k.for_corporation, k.title, k.issuer_id, k.issuer_corporation_id,
                      k.assignee_id, k.acceptor_id, k.date_issued, k.date_expired,
                      k.date_accepted, k.date_completed, k.days_to_complete,
                      k.start_location_id, k.end_location_id, k.price, k.buyout, k.reward,
                      k.collateral, k.volume, k.status_changed_at,
                      k.items_fetched_at IS NOT NULL AS items_fetched
               FROM character_contracts k
               JOIN eve_connections c ON c.id = k.connection_id
               WHERE k.workspace_id = $1 AND c.disconnected_at IS NULL
               ORDER BY k.date_issued DESC, k.contract_id DESC, k.connection_id"#,
        )
        .bind(workspace_id.0)
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(rows.into_iter().map(StoredContract::from).collect())
    }

    async fn contract_items(
        &self,
        workspace_id: WorkspaceId,
        contract_ids: &[i64],
    ) -> Result<HashMap<i64, Vec<ContractItem>>, StoreError> {
        if contract_ids.is_empty() {
            return Ok(HashMap::new());
        }
        let rows: Vec<ItemRow> = sqlx::query_as(
            "SELECT contract_id, record_id, type_id, quantity, raw_quantity, is_singleton,
                    is_included
             FROM character_contract_items
             WHERE workspace_id = $1 AND contract_id = ANY($2)
             ORDER BY contract_id, record_id",
        )
        .bind(workspace_id.0)
        .bind(contract_ids)
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;
        let mut items: HashMap<i64, Vec<ContractItem>> = HashMap::new();
        for row in rows {
            items
                .entry(row.contract_id)
                .or_default()
                .push(ContractItem {
                    record_id: row.record_id,
                    type_id: row.type_id,
                    quantity: row.quantity,
                    raw_quantity: row.raw_quantity,
                    is_singleton: row.is_singleton,
                    is_included: row.is_included,
                });
        }
        Ok(items)
    }

    async fn contract_bids(
        &self,
        workspace_id: WorkspaceId,
        contract_ids: &[i64],
    ) -> Result<HashMap<i64, Vec<ContractBid>>, StoreError> {
        if contract_ids.is_empty() {
            return Ok(HashMap::new());
        }
        let rows: Vec<BidRow> = sqlx::query_as(
            "SELECT contract_id, bid_id, bidder_id, amount, date_bid
             FROM character_contract_bids
             WHERE workspace_id = $1 AND contract_id = ANY($2)
             ORDER BY contract_id, amount DESC, date_bid DESC",
        )
        .bind(workspace_id.0)
        .bind(contract_ids)
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx)?;
        let mut bids: HashMap<i64, Vec<ContractBid>> = HashMap::new();
        for row in rows {
            bids.entry(row.contract_id).or_default().push(ContractBid {
                bid_id: row.bid_id,
                bidder_id: row.bidder_id,
                amount: row.amount,
                date_bid: row.date_bid,
            });
        }
        Ok(bids)
    }

    async fn contract_characters(
        &self,
        workspace_id: WorkspaceId,
    ) -> Result<Vec<ContractCharacter>, StoreError> {
        let mut characters = Vec::new();
        for connection in self.list_connections(workspace_id).await? {
            if connection.disconnected_at.is_some() {
                continue;
            }
            let sources = self.character_source_state(connection.id).await?;
            let source = |kind| sources.iter().find(|source| source.source_kind == kind);
            let info = source(CharacterSourceKind::CharacterInfo)
                .and_then(|source| source.summary.as_ref());
            let contracts = source(CharacterSourceKind::Contracts);
            characters.push(ContractCharacter {
                connection_id: connection.id,
                eve_character_id: connection.eve_character_id,
                character_name: connection.character_name.clone(),
                corporation_id: summary_i64(info, "corporation_id"),
                alliance_id: summary_i64(info, "alliance_id"),
                contracts_scope_missing: !connection
                    .granted_scopes
                    .iter()
                    .any(|scope| scope == CONTRACTS_SCOPE),
                contracts_synced_at: contracts.and_then(|source| source.observed_at),
                contracts_sync_error: contracts
                    .filter(|source| source.refresh_state == MarketRefreshState::Failed)
                    .and_then(|source| source.last_error.clone()),
            });
        }
        characters.sort_by(|a, b| a.character_name.cmp(&b.character_name));
        Ok(characters)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn items_retry_doubles_from_five_minutes_and_caps_at_six_hours() {
        assert_eq!(items_retry_after(1), Duration::minutes(5));
        assert_eq!(items_retry_after(2), Duration::minutes(10));
        assert_eq!(items_retry_after(4), Duration::minutes(40));
        assert_eq!(items_retry_after(30), Duration::hours(6));
    }
}
