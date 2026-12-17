//! Postgres storage for public contracts (app-wide, no workspace). See
//! `iskworks_core::public_contract` for the rules each method follows.

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use iskworks_core::contracts::ContractType;
use iskworks_core::public_contract::{
    derive_single_type, CoveredRegion, ListRunOutcome, PruneOutcome, PublicContract,
    PublicContractItem, PublicContractRepository, RegionClaim, DORMANT_REGION_RETENTION,
    GONE_AFTER_MISSES, GONE_CONTRACT_RETENTION, ITEMS_RETRY, LIST_RETRY, MAX_ITEMS_ATTEMPTS,
    REGION_DORMANT_AFTER,
};
use iskworks_core::StoreError;
use sqlx::{PgPool, Postgres, QueryBuilder, Transaction};

mod search;

#[derive(Clone)]
pub struct PgPublicContractRepository {
    pool: PgPool,
}

impl PgPublicContractRepository {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

fn persistence(error: sqlx::Error) -> StoreError {
    StoreError::Persistence(error.to_string())
}

/// Rows per insert statement; well under Postgres's 65,535 bind limit.
const UPSERT_CHUNK: usize = 1_000;

/// Whether `claim` still holds its region's lease, locking the row.
async fn owns_claim(
    tx: &mut Transaction<'_, Postgres>,
    claim: RegionClaim,
) -> Result<bool, StoreError> {
    sqlx::query_scalar(
        r#"SELECT EXISTS (
             SELECT 1 FROM public_contract_regions
             WHERE region_id = $1 AND refresh_state = 'refreshing'
               AND last_attempted_at = $2
             FOR UPDATE)"#,
    )
    .bind(claim.region_id)
    .bind(claim.claimed_at)
    .fetch_one(&mut **tx)
    .await
    .map_err(persistence)
}

#[async_trait]
impl PublicContractRepository for PgPublicContractRepository {
    async fn register_region_demand(
        &self,
        region_id: i64,
        now: DateTime<Utc>,
    ) -> Result<(), StoreError> {
        sqlx::query(
            r#"INSERT INTO public_contract_regions
                 (region_id, next_refresh_at, last_needed_at, created_at, updated_at)
               VALUES ($1, $2, $2, $2, $2)
               ON CONFLICT (region_id) DO UPDATE
                 SET last_needed_at = GREATEST(public_contract_regions.last_needed_at, $2),
                     updated_at = $2"#,
        )
        .bind(region_id)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(persistence)?;
        Ok(())
    }

    async fn claim_due_regions(
        &self,
        now: DateTime<Utc>,
        lease_until: DateTime<Utc>,
        limit: i64,
    ) -> Result<Vec<RegionClaim>, StoreError> {
        let region_ids: Vec<i64> = sqlx::query_scalar(
            r#"WITH due AS (
                 SELECT region_id FROM public_contract_regions
                 WHERE last_needed_at > $2
                   AND (refresh_state <> 'refreshing' OR lease_expires_at <= $1)
                   AND (next_refresh_at IS NULL OR next_refresh_at <= $1)
                   AND (refresh_not_before IS NULL OR refresh_not_before <= $1)
                 ORDER BY next_refresh_at NULLS FIRST, region_id
                 LIMIT $4
                 FOR UPDATE SKIP LOCKED)
               UPDATE public_contract_regions region
                 SET refresh_state = 'refreshing', last_attempted_at = $1,
                     lease_expires_at = $3, updated_at = $1
               FROM due WHERE region.region_id = due.region_id
               RETURNING region.region_id"#,
        )
        .bind(now)
        .bind(now - REGION_DORMANT_AFTER)
        .bind(lease_until)
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(persistence)?;
        Ok(region_ids
            .into_iter()
            .map(|region_id| RegionClaim {
                region_id,
                claimed_at: now,
            })
            .collect())
    }

    async fn store_list_page(
        &self,
        contracts: &[PublicContract],
        now: DateTime<Utc>,
    ) -> Result<(), StoreError> {
        // ESI lists loans but the game doesn't use them.
        let contracts: Vec<_> = contracts
            .iter()
            .filter(|contract| contract.contract_type != ContractType::Loan)
            .collect();
        for chunk in contracts.chunks(UPSERT_CHUNK) {
            let mut query = QueryBuilder::<Postgres>::new(
                "INSERT INTO public_contracts (contract_id, region_id, contract_type, issuer_id, \
                 issuer_corporation_id, for_corporation, title, date_issued, date_expired, \
                 days_to_complete, start_location_id, end_location_id, price, buyout, reward, \
                 collateral, volume, first_seen_at, last_seen_at, items_state) ",
            );
            query.push_values(chunk, |mut row, contract| {
                row.push_bind(contract.contract_id)
                    .push_bind(contract.region_id)
                    .push_bind(contract.contract_type.as_db_str())
                    .push_bind(contract.issuer_id)
                    .push_bind(contract.issuer_corporation_id)
                    .push_bind(contract.for_corporation)
                    .push_bind(&contract.title)
                    .push_bind(contract.date_issued)
                    .push_bind(contract.date_expired)
                    .push_bind(contract.days_to_complete)
                    .push_bind(contract.start_location_id)
                    .push_bind(contract.end_location_id)
                    .push_bind(contract.price)
                    .push_bind(contract.buyout)
                    .push_bind(contract.reward)
                    .push_bind(contract.collateral)
                    .push_bind(contract.volume)
                    .push_bind(now)
                    .push_bind(now)
                    .push_bind(contract.initial_items_state().as_db_str());
            });
            // A contract seen again is outstanding: it loses its misses, and
            // a gone mark from misses (not from a 204) is lifted.
            query.push(
                " ON CONFLICT (contract_id) DO UPDATE SET \
                 region_id = EXCLUDED.region_id, \
                 title = EXCLUDED.title, \
                 date_expired = EXCLUDED.date_expired, \
                 price = EXCLUDED.price, buyout = EXCLUDED.buyout, \
                 reward = EXCLUDED.reward, collateral = EXCLUDED.collateral, \
                 volume = EXCLUDED.volume, \
                 last_seen_at = EXCLUDED.last_seen_at, missed_count = 0, \
                 gone_at = CASE WHEN public_contracts.items_state = 'gone' \
                   THEN public_contracts.gone_at ELSE NULL END",
            );
            query
                .build()
                .execute(&self.pool)
                .await
                .map_err(persistence)?;
        }
        Ok(())
    }

    async fn complete_list_run(
        &self,
        claim: RegionClaim,
        seen: &[i64],
        page_count: i32,
        next_refresh_at: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> Result<Option<ListRunOutcome>, StoreError> {
        let mut tx = self.pool.begin().await.map_err(persistence)?;
        if !owns_claim(&mut tx, claim).await? {
            tx.rollback().await.map_err(persistence)?;
            return Ok(None);
        }
        // Missing and expired: gone now. Missing otherwise: one more miss,
        // and gone at GONE_AFTER_MISSES.
        let gone_flags: Vec<bool> = sqlx::query_scalar(
            r#"UPDATE public_contracts
                 SET missed_count = missed_count + 1,
                     gone_at = CASE
                       WHEN date_expired <= $3 OR missed_count + 1 >= $4 THEN $3
                       ELSE NULL END
               WHERE region_id = $1 AND gone_at IS NULL
                 AND NOT (contract_id = ANY($2))
               RETURNING gone_at IS NOT NULL"#,
        )
        .bind(claim.region_id)
        .bind(seen)
        .bind(now)
        .bind(GONE_AFTER_MISSES)
        .fetch_all(&mut *tx)
        .await
        .map_err(persistence)?;
        let gone = gone_flags.iter().filter(|gone| **gone).count() as u64;
        // Start systems for the near-system search: stations from the active
        // SDE, structures from any workspace that resolved one. Structures
        // resolved since the last run are picked up here too.
        sqlx::query(
            r#"UPDATE public_contracts c
                 SET start_system_id = coalesce(
                   (SELECT station.solar_system_id
                      FROM sde_npc_stations station
                      JOIN sde_imports import ON import.id = station.import_id AND import.active
                     WHERE station.station_id = c.start_location_id),
                   (SELECT known.solar_system_id
                      FROM market_location_names known
                     WHERE known.location_id = c.start_location_id
                       AND known.structure_type_id IS NOT NULL
                     LIMIT 1))
               WHERE c.region_id = $1 AND c.gone_at IS NULL
                 AND c.start_system_id IS NULL AND c.start_location_id IS NOT NULL"#,
        )
        .bind(claim.region_id)
        .execute(&mut *tx)
        .await
        .map_err(persistence)?;
        let (contracts, items_pending): (i64, i64) = sqlx::query_as(
            r#"SELECT count(*), count(*) FILTER (WHERE items_state = 'pending')
               FROM public_contracts WHERE region_id = $1 AND gone_at IS NULL"#,
        )
        .bind(claim.region_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(persistence)?;
        sqlx::query(
            r#"UPDATE public_contract_regions
                 SET refresh_state = 'current', last_completed_at = $2,
                     next_refresh_at = $3, refresh_not_before = NULL,
                     lease_expires_at = NULL, consecutive_failures = 0,
                     last_error = NULL, page_count = $4, contract_count = $5,
                     items_pending = $6, updated_at = $2
               WHERE region_id = $1"#,
        )
        .bind(claim.region_id)
        .bind(now)
        .bind(next_refresh_at)
        .bind(page_count)
        .bind(contracts)
        .bind(items_pending)
        .execute(&mut *tx)
        .await
        .map_err(persistence)?;
        tx.commit().await.map_err(persistence)?;
        Ok(Some(ListRunOutcome {
            gone,
            contracts,
            items_pending,
        }))
    }

    async fn fail_list_run(
        &self,
        claim: RegionClaim,
        error: &str,
        not_before: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> Result<bool, StoreError> {
        let error: String = error.chars().take(500).collect();
        let mut tx = self.pool.begin().await.map_err(persistence)?;
        if !owns_claim(&mut tx, claim).await? {
            tx.rollback().await.map_err(persistence)?;
            return Ok(false);
        }
        let failures: i32 = sqlx::query_scalar(
            "SELECT consecutive_failures FROM public_contract_regions WHERE region_id = $1",
        )
        .bind(claim.region_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(persistence)?;
        let retry_at = LIST_RETRY.retry_at(now, failures.unsigned_abs(), not_before);
        sqlx::query(
            r#"UPDATE public_contract_regions
                 SET refresh_state = 'failed', next_refresh_at = $2,
                     refresh_not_before = $2, lease_expires_at = NULL,
                     consecutive_failures = consecutive_failures + 1,
                     last_error = $3, updated_at = $4
               WHERE region_id = $1"#,
        )
        .bind(claim.region_id)
        .bind(retry_at)
        .bind(error)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(persistence)?;
        tx.commit().await.map_err(persistence)?;
        Ok(true)
    }

    async fn covered_regions(&self, now: DateTime<Utc>) -> Result<Vec<CoveredRegion>, StoreError> {
        let rows: Vec<(i64, Option<DateTime<Utc>>, i64, i64)> = sqlx::query_as(
            r#"SELECT region.region_id, region.last_completed_at,
                      count(contract.contract_id),
                      count(contract.contract_id) FILTER (WHERE contract.items_state = 'pending')
               FROM public_contract_regions region
               LEFT JOIN public_contracts contract
                 ON contract.region_id = region.region_id AND contract.gone_at IS NULL
               WHERE region.last_needed_at > $1
               GROUP BY region.region_id, region.last_completed_at
               ORDER BY region.region_id"#,
        )
        .bind(now - REGION_DORMANT_AFTER)
        .fetch_all(&self.pool)
        .await
        .map_err(persistence)?;
        Ok(rows
            .into_iter()
            .map(
                |(region_id, listed_at, contracts, items_pending)| CoveredRegion {
                    region_id,
                    listed_at,
                    contracts,
                    items_pending,
                },
            )
            .collect())
    }

    async fn due_items(
        &self,
        region_id: i64,
        now: DateTime<Utc>,
        limit: i64,
    ) -> Result<Vec<i64>, StoreError> {
        sqlx::query_scalar(
            r#"SELECT contract_id FROM public_contracts
               WHERE region_id = $1 AND items_state = 'pending' AND gone_at IS NULL
                 AND (items_next_attempt_at IS NULL OR items_next_attempt_at <= $2)
               ORDER BY date_issued DESC, contract_id DESC
               LIMIT $3"#,
        )
        .bind(region_id)
        .bind(now)
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(persistence)
    }

    async fn store_items(
        &self,
        contract_id: i64,
        items: &[PublicContractItem],
        now: DateTime<Utc>,
    ) -> Result<(), StoreError> {
        let single = derive_single_type(items);
        let mut tx = self.pool.begin().await.map_err(persistence)?;
        let updated = sqlx::query(
            r#"UPDATE public_contracts
                 SET items_state = 'fetched', items_fetched_at = $2,
                     items_next_attempt_at = NULL,
                     single_type_id = $3, offered_quantity = $4
               WHERE contract_id = $1"#,
        )
        .bind(contract_id)
        .bind(now)
        .bind(single.map(|single| single.type_id))
        .bind(single.map(|single| single.quantity))
        .execute(&mut *tx)
        .await
        .map_err(persistence)?;
        // Pruned while its items were in flight: nothing to attach them to.
        if updated.rows_affected() == 0 {
            tx.rollback().await.map_err(persistence)?;
            return Ok(());
        }
        sqlx::query("DELETE FROM public_contract_items WHERE contract_id = $1")
            .bind(contract_id)
            .execute(&mut *tx)
            .await
            .map_err(persistence)?;
        for chunk in items.chunks(UPSERT_CHUNK) {
            let mut query = QueryBuilder::<Postgres>::new(
                "INSERT INTO public_contract_items (contract_id, record_id, type_id, quantity, \
                 is_included, is_blueprint_copy, material_efficiency, time_efficiency, runs) ",
            );
            query.push_values(chunk, |mut row, item| {
                row.push_bind(contract_id)
                    .push_bind(item.record_id)
                    .push_bind(item.type_id)
                    .push_bind(item.quantity)
                    .push_bind(item.is_included)
                    .push_bind(item.blueprint.map(|blueprint| blueprint.copy))
                    .push_bind(
                        item.blueprint
                            .map(|blueprint| blueprint.material_efficiency),
                    )
                    .push_bind(item.blueprint.map(|blueprint| blueprint.time_efficiency))
                    .push_bind(item.blueprint.and_then(|blueprint| blueprint.runs));
            });
            query.build().execute(&mut *tx).await.map_err(persistence)?;
        }
        tx.commit().await.map_err(persistence)?;
        Ok(())
    }

    async fn mark_items_gone(
        &self,
        contract_id: i64,
        now: DateTime<Utc>,
    ) -> Result<(), StoreError> {
        sqlx::query(
            r#"UPDATE public_contracts
                 SET items_state = 'gone', gone_at = COALESCE(gone_at, $2),
                     items_next_attempt_at = NULL
               WHERE contract_id = $1"#,
        )
        .bind(contract_id)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(persistence)?;
        Ok(())
    }

    async fn mark_items_not_applicable(
        &self,
        contract_id: i64,
        _now: DateTime<Utc>,
    ) -> Result<(), StoreError> {
        sqlx::query(
            r#"UPDATE public_contracts
                 SET items_state = 'not_applicable', items_next_attempt_at = NULL
               WHERE contract_id = $1"#,
        )
        .bind(contract_id)
        .execute(&self.pool)
        .await
        .map_err(persistence)?;
        Ok(())
    }

    async fn record_items_failure(
        &self,
        contract_id: i64,
        now: DateTime<Utc>,
    ) -> Result<(), StoreError> {
        let mut tx = self.pool.begin().await.map_err(persistence)?;
        let attempts: Option<i32> = sqlx::query_scalar(
            "SELECT items_attempts FROM public_contracts WHERE contract_id = $1 FOR UPDATE",
        )
        .bind(contract_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(persistence)?;
        let Some(attempts) = attempts else {
            tx.rollback().await.map_err(persistence)?;
            return Ok(());
        };
        let attempts = attempts + 1;
        let (state, next_attempt) = if attempts >= MAX_ITEMS_ATTEMPTS {
            ("failed", None)
        } else {
            let wait = ITEMS_RETRY.backoff((attempts - 1).unsigned_abs());
            ("pending", Some(now + wait))
        };
        sqlx::query(
            r#"UPDATE public_contracts
                 SET items_attempts = $2, items_state = $3, items_next_attempt_at = $4
               WHERE contract_id = $1"#,
        )
        .bind(contract_id)
        .bind(attempts)
        .bind(state)
        .bind(next_attempt)
        .execute(&mut *tx)
        .await
        .map_err(persistence)?;
        tx.commit().await.map_err(persistence)?;
        Ok(())
    }

    async fn prune(&self, now: DateTime<Utc>) -> Result<PruneOutcome, StoreError> {
        let gone = sqlx::query("DELETE FROM public_contracts WHERE gone_at <= $1")
            .bind(now - GONE_CONTRACT_RETENTION)
            .execute(&self.pool)
            .await
            .map_err(persistence)?;
        let dormant = sqlx::query(
            r#"DELETE FROM public_contracts contract
               USING public_contract_regions region
               WHERE contract.region_id = region.region_id
                 AND region.last_needed_at <= $1"#,
        )
        .bind(now - DORMANT_REGION_RETENTION)
        .execute(&self.pool)
        .await
        .map_err(persistence)?;
        Ok(PruneOutcome {
            gone_contracts: gone.rows_affected(),
            dormant_contracts: dormant.rows_affected(),
        })
    }
}
