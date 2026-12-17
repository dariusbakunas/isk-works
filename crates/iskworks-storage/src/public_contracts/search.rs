//! Search reads over the copied public contracts: one set-based query per
//! page (spec §5.1), valued by the newest `average_price`.

use std::collections::HashMap;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use iskworks_core::contracts::ContractType;
use iskworks_core::public_contract::{
    BlueprintFilter, BlueprintKind, ContractSearch, ItemBlueprint, ItemsState, PublicContract,
    PublicContractItem, PublicContractSearchRepository, SearchHit, SearchSort,
    StoredPublicContract, TypeMatch,
};
use iskworks_core::StoreError;
use rust_decimal::Decimal;
use sqlx::postgres::PgRow;
use sqlx::{Postgres, QueryBuilder, Row};

use super::{persistence, PgPublicContractRepository};

/// The newest average price of every type: one batch is about 16k rows,
/// read once per query.
const PRICES_CTE: &str = "prices AS MATERIALIZED ( \
     SELECT DISTINCT ON (type_id) type_id, average_price \
     FROM industry_adjusted_price_observations \
     ORDER BY type_id, observed_at DESC)";

/// A contract's estimate over the grouped `i` items joined to `p` prices:
/// null when a blueprint copy is offered or nothing is priced.
const VALUE_EXPR: &str =
    "CASE WHEN NOT coalesce(bool_or(i.is_included AND i.is_blueprint_copy), false) \
     AND count(p.average_price) > 0 \
     THEN sum(CASE WHEN i.is_included THEN i.quantity ELSE -i.quantity END * p.average_price) END";

const CONTRACT_COLUMNS: &str = "c.contract_id, c.region_id, c.contract_type, c.issuer_id, \
     c.issuer_corporation_id, c.for_corporation, c.title, c.date_issued, c.date_expired, \
     c.days_to_complete, c.start_location_id, c.end_location_id, c.price, c.buyout, c.reward, \
     c.collateral, c.volume, c.start_system_id";

/// The sort key over `c` (and `cv.value` for `VsMarket`): every sort
/// ascending, so "highest first" is a negated key.
fn sort_key(sort: SearchSort, contract_type: ContractType) -> &'static str {
    match (sort, contract_type) {
        (SearchSort::Price, ContractType::Courier) => "(-c.reward)",
        (SearchSort::Price, _) => "c.price",
        (SearchSort::PricePerUnit, _) => "(c.price / c.offered_quantity)",
        (SearchSort::VsMarket, _) => "(CASE WHEN cv.value > 0 THEN c.price / cv.value - 1 END)",
        (SearchSort::Issued, _) => "(-extract(epoch FROM c.date_issued)::numeric)",
        (SearchSort::Expires, _) => "extract(epoch FROM c.date_expired)::numeric",
    }
}

fn push_blueprint(query: &mut QueryBuilder<'_, Postgres>, filter: &BlueprintFilter) {
    query.push(match filter.kind {
        BlueprintKind::Any => " AND i.is_blueprint_copy IS NOT NULL",
        BlueprintKind::Copy => " AND i.is_blueprint_copy",
        BlueprintKind::Original => " AND i.is_blueprint_copy = false",
    });
    if let Some(me) = filter.min_material_efficiency {
        query.push(" AND i.material_efficiency >= ").push_bind(me);
    }
    if let Some(te) = filter.min_time_efficiency {
        query.push(" AND i.time_efficiency >= ").push_bind(te);
    }
    if let Some(runs) = filter.min_runs {
        query
            .push(" AND (i.runs IS NULL OR i.runs >= ")
            .push_bind(runs)
            .push(")");
    }
}

/// `WHERE` over `c` for everything but the cursor.
fn push_filters<'a>(
    query: &mut QueryBuilder<'a, Postgres>,
    search: &'a ContractSearch,
    now: DateTime<Utc>,
) {
    query
        .push(" WHERE c.region_id = ANY(")
        .push_bind(&search.region_ids)
        .push(") AND c.gone_at IS NULL AND c.date_expired > ")
        .push_bind(now)
        .push(" AND c.contract_type = ")
        .push_bind(search.contract_type.as_db_str());
    if search.contract_type != ContractType::Courier {
        query.push(" AND c.items_state = 'fetched'");
    }
    match (&search.type_ids, search.type_match) {
        (Some(type_ids), TypeMatch::Exact) => {
            query
                .push(" AND c.single_type_id = ANY(")
                .push_bind(type_ids)
                .push(")");
            if let Some(blueprint) = &search.blueprint {
                query.push(
                    " AND EXISTS (SELECT 1 FROM public_contract_items i \
                     WHERE i.contract_id = c.contract_id AND i.is_included",
                );
                push_blueprint(query, blueprint);
                query.push(")");
            }
        }
        (Some(type_ids), TypeMatch::Contains) => {
            query
                .push(
                    " AND EXISTS (SELECT 1 FROM public_contract_items i \
                     WHERE i.contract_id = c.contract_id AND i.is_included AND i.type_id = ANY(",
                )
                .push_bind(type_ids)
                .push(")");
            if let Some(blueprint) = &search.blueprint {
                push_blueprint(query, blueprint);
            }
            query.push(")");
        }
        (None, _) => {
            if let Some(blueprint) = &search.blueprint {
                query.push(
                    " AND EXISTS (SELECT 1 FROM public_contract_items i \
                     WHERE i.contract_id = c.contract_id AND i.is_included",
                );
                push_blueprint(query, blueprint);
                query.push(")");
            }
        }
    }
    let price = if search.contract_type == ContractType::Courier {
        "c.reward"
    } else {
        "c.price"
    };
    if let Some(min) = search.min_price {
        query.push(format!(" AND {price} >= ")).push_bind(min);
    }
    if let Some(max) = search.max_price {
        query.push(format!(" AND {price} <= ")).push_bind(max);
    }
    if search.exclude_wanted {
        query.push(
            " AND NOT EXISTS (SELECT 1 FROM public_contract_items w \
             WHERE w.contract_id = c.contract_id AND NOT w.is_included)",
        );
    }
    if let Some(location_id) = search.location_id {
        query
            .push(" AND c.start_location_id = ")
            .push_bind(location_id);
    }
    if let Some(system_ids) = &search.system_ids {
        query
            .push(" AND c.start_system_id = ANY(")
            .push_bind(system_ids)
            .push(")");
    }
}

fn contract_from_row(row: &PgRow) -> Result<PublicContract, sqlx::Error> {
    Ok(PublicContract {
        contract_id: row.try_get("contract_id")?,
        region_id: row.try_get("region_id")?,
        contract_type: ContractType::from_esi(row.try_get("contract_type")?),
        issuer_id: row.try_get("issuer_id")?,
        issuer_corporation_id: row.try_get("issuer_corporation_id")?,
        for_corporation: row.try_get("for_corporation")?,
        title: row.try_get("title")?,
        date_issued: row.try_get("date_issued")?,
        date_expired: row.try_get("date_expired")?,
        days_to_complete: row.try_get("days_to_complete")?,
        start_location_id: row.try_get("start_location_id")?,
        end_location_id: row.try_get("end_location_id")?,
        price: row.try_get("price")?,
        buyout: row.try_get("buyout")?,
        reward: row.try_get("reward")?,
        collateral: row.try_get("collateral")?,
        volume: row.try_get("volume")?,
    })
}

fn blueprint_from_row(
    copy: Option<bool>,
    material_efficiency: Option<i32>,
    time_efficiency: Option<i32>,
    runs: Option<i32>,
) -> Option<ItemBlueprint> {
    copy.map(|copy| ItemBlueprint {
        copy,
        material_efficiency: material_efficiency.unwrap_or(0),
        time_efficiency: time_efficiency.unwrap_or(0),
        runs,
    })
}

fn hit_from_row(row: &PgRow) -> Result<SearchHit, sqlx::Error> {
    Ok(SearchHit {
        contract: contract_from_row(row)?,
        start_system_id: row.try_get("start_system_id")?,
        single_type_id: row.try_get("single_type_id")?,
        offered_quantity: row.try_get("offered_quantity")?,
        first_offered_type_id: row.try_get("first_type_id")?,
        first_offered_blueprint: blueprint_from_row(
            row.try_get("first_copy")?,
            row.try_get("first_me")?,
            row.try_get("first_te")?,
            row.try_get("first_runs")?,
        ),
        offered_lines: row.try_get::<Option<i64>, _>("offered_lines")?.unwrap_or(0),
        wanted_lines: row.try_get::<Option<i64>, _>("wanted_lines")?.unwrap_or(0),
        estimated_value: row.try_get("value")?,
        offers_blueprint_copy: row
            .try_get::<Option<bool>, _>("offers_bpc")?
            .unwrap_or(false),
        unpriced_type_ids: row
            .try_get::<Option<Vec<i64>>, _>("unpriced")?
            .unwrap_or_default(),
        sort_key: row.try_get("sort_key")?,
    })
}

#[async_trait]
impl PublicContractSearchRepository for PgPublicContractRepository {
    async fn search(
        &self,
        search: &ContractSearch,
        now: DateTime<Utc>,
    ) -> Result<Vec<SearchHit>, StoreError> {
        let key = sort_key(search.sort, search.contract_type);
        let mut query = QueryBuilder::<Postgres>::new("WITH ");
        query.push(PRICES_CTE);
        // vs market needs every candidate's value before the page is cut;
        // other sorts cut the page first and value only its rows.
        let by_value = search.sort == SearchSort::VsMarket;
        if by_value {
            query.push(", candidates AS (SELECT c.contract_id FROM public_contracts c");
            push_filters(&mut query, search, now);
            query.push(format!(
                "), candidate_values AS ( \
                 SELECT i.contract_id, {VALUE_EXPR} AS value \
                 FROM public_contract_items i JOIN candidates USING (contract_id) \
                 LEFT JOIN prices p ON p.type_id = i.type_id GROUP BY i.contract_id)"
            ));
        }
        query.push(format!(
            ", page AS (SELECT c.*, {key} AS sort_key FROM public_contracts c"
        ));
        if by_value {
            query.push(
                " JOIN candidates USING (contract_id) \
                 LEFT JOIN candidate_values cv USING (contract_id) WHERE true",
            );
        } else {
            push_filters(&mut query, search, now);
        }
        if let Some(after) = search.after {
            query
                .push(format!(
                    " AND ({key} IS NULL, coalesce({key}, 0), c.contract_id) > ("
                ))
                .push_bind(after.key.is_none())
                .push(", ")
                .push_bind(after.key.unwrap_or_default())
                .push(", ")
                .push_bind(after.contract_id)
                .push(")");
        }
        query
            .push(format!(
                " ORDER BY {key} IS NULL, {key}, c.contract_id LIMIT "
            ))
            .push_bind(search.limit);
        query.push(format!(
            "), page_values AS ( \
               SELECT i.contract_id, {VALUE_EXPR} AS value, \
                 coalesce(bool_or(i.is_included AND i.is_blueprint_copy), false) AS offers_bpc, \
                 array_agg(DISTINCT i.type_id) FILTER (WHERE p.average_price IS NULL) AS unpriced, \
                 count(*) FILTER (WHERE i.is_included) AS offered_lines, \
                 count(*) FILTER (WHERE NOT i.is_included) AS wanted_lines \
               FROM public_contract_items i JOIN page USING (contract_id) \
               LEFT JOIN prices p ON p.type_id = i.type_id GROUP BY i.contract_id), \
             first_offered AS ( \
               SELECT DISTINCT ON (i.contract_id) i.contract_id, i.type_id AS first_type_id, \
                 i.is_blueprint_copy AS first_copy, i.material_efficiency AS first_me, \
                 i.time_efficiency AS first_te, i.runs AS first_runs \
               FROM public_contract_items i JOIN page USING (contract_id) \
               WHERE i.is_included ORDER BY i.contract_id, i.record_id) \
             SELECT {CONTRACT_COLUMNS}, c.single_type_id, c.offered_quantity, c.sort_key, \
               v.value, v.offers_bpc, v.unpriced, v.offered_lines, v.wanted_lines, \
               f.first_type_id, f.first_copy, f.first_me, f.first_te, f.first_runs \
             FROM page c \
             LEFT JOIN page_values v USING (contract_id) \
             LEFT JOIN first_offered f USING (contract_id) \
             ORDER BY c.sort_key IS NULL, c.sort_key, c.contract_id"
        ));
        let rows = query
            .build()
            .fetch_all(&self.pool)
            .await
            .map_err(persistence)?;
        rows.iter()
            .map(hit_from_row)
            .collect::<Result<_, _>>()
            .map_err(persistence)
    }

    async fn contract(&self, contract_id: i64) -> Result<Option<StoredPublicContract>, StoreError> {
        let row = sqlx::query(&format!(
            "SELECT {CONTRACT_COLUMNS}, c.items_state, c.gone_at \
             FROM public_contracts c WHERE c.contract_id = $1"
        ))
        .bind(contract_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(persistence)?;
        row.map(|row| -> Result<_, sqlx::Error> {
            let state: String = row.try_get("items_state")?;
            Ok(StoredPublicContract {
                contract: contract_from_row(&row)?,
                start_system_id: row.try_get("start_system_id")?,
                items_state: ItemsState::from_db_str(&state)
                    .ok_or_else(|| sqlx::Error::Decode(format!("items_state {state}").into()))?,
                gone_at: row.try_get("gone_at")?,
            })
        })
        .transpose()
        .map_err(persistence)
    }

    async fn contract_items(
        &self,
        contract_id: i64,
    ) -> Result<Vec<PublicContractItem>, StoreError> {
        let rows: Vec<(
            i64,
            i64,
            i64,
            bool,
            Option<bool>,
            Option<i32>,
            Option<i32>,
            Option<i32>,
        )> = sqlx::query_as(
            "SELECT record_id, type_id, quantity, is_included, is_blueprint_copy, \
             material_efficiency, time_efficiency, runs \
             FROM public_contract_items WHERE contract_id = $1 ORDER BY record_id",
        )
        .bind(contract_id)
        .fetch_all(&self.pool)
        .await
        .map_err(persistence)?;
        Ok(rows
            .into_iter()
            .map(
                |(record_id, type_id, quantity, is_included, copy, me, te, runs)| {
                    PublicContractItem {
                        record_id,
                        type_id,
                        quantity,
                        is_included,
                        blueprint: blueprint_from_row(copy, me, te, runs),
                    }
                },
            )
            .collect())
    }

    async fn average_prices(&self, type_ids: &[i64]) -> Result<HashMap<i64, Decimal>, StoreError> {
        if type_ids.is_empty() {
            return Ok(HashMap::new());
        }
        let rows: Vec<(i64, Decimal)> = sqlx::query_as(
            "SELECT type_id, average_price FROM ( \
               SELECT DISTINCT ON (type_id) type_id, average_price \
               FROM industry_adjusted_price_observations WHERE type_id = ANY($1) \
               ORDER BY type_id, observed_at DESC) latest \
             WHERE average_price IS NOT NULL",
        )
        .bind(type_ids)
        .fetch_all(&self.pool)
        .await
        .map_err(persistence)?;
        Ok(rows.into_iter().collect())
    }
}
