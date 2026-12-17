use chrono::{DateTime, Duration, Utc};
use iskworks_core::contracts::ContractType;
use iskworks_core::public_contract::{
    ItemBlueprint, PublicContract, PublicContractItem, PublicContractRepository, RegionClaim,
};
use rust_decimal::Decimal;

use super::*;
use crate::PgPublicContractRepository;

const FORGE: i64 = 10_000_002;
const DOMAIN: i64 = 10_000_043;

fn contract(contract_id: i64, contract_type: ContractType, now: DateTime<Utc>) -> PublicContract {
    PublicContract {
        contract_id,
        region_id: FORGE,
        contract_type,
        issuer_id: 2_119_000_001,
        issuer_corporation_id: 98_000_001,
        for_corporation: false,
        title: None,
        date_issued: now - Duration::hours(contract_id % 100),
        date_expired: now + Duration::days(14),
        days_to_complete: None,
        start_location_id: Some(60_003_760),
        end_location_id: Some(60_003_760),
        price: Some(Decimal::from(1_000_000)),
        buyout: None,
        reward: None,
        collateral: None,
        volume: Some(Decimal::from(10)),
    }
}

fn exchange(contract_id: i64, now: DateTime<Utc>) -> PublicContract {
    contract(contract_id, ContractType::ItemExchange, now)
}

fn item(record_id: i64, type_id: i64, quantity: i64) -> PublicContractItem {
    PublicContractItem {
        record_id,
        type_id,
        quantity,
        is_included: true,
        blueprint: None,
    }
}

async fn claim(repository: &PgPublicContractRepository, now: DateTime<Utc>) -> RegionClaim {
    let claims = repository
        .claim_due_regions(now, now + Duration::minutes(10), 10)
        .await
        .unwrap();
    assert_eq!(claims.len(), 1, "expected one due region, got {claims:?}");
    claims[0]
}

/// Reads every page `pages` and completes the run, the way the ingest does.
async fn complete_run(
    repository: &PgPublicContractRepository,
    pages: &[PublicContract],
    now: DateTime<Utc>,
) -> iskworks_core::public_contract::ListRunOutcome {
    let claim = claim(repository, now).await;
    repository.store_list_page(pages, now).await.unwrap();
    let seen: Vec<i64> = pages.iter().map(|contract| contract.contract_id).collect();
    repository
        .complete_list_run(claim, &seen, 1, now, now)
        .await
        .unwrap()
        .expect("claim held")
}

async fn gone_at(pool: &PgPool, contract_id: i64) -> Option<DateTime<Utc>> {
    sqlx::query_scalar("SELECT gone_at FROM public_contracts WHERE contract_id = $1")
        .bind(contract_id)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn items_state(pool: &PgPool, contract_id: i64) -> (String, i32) {
    sqlx::query_as(
        "SELECT items_state, items_attempts FROM public_contracts WHERE contract_id = $1",
    )
    .bind(contract_id)
    .fetch_one(pool)
    .await
    .unwrap()
}

#[sqlx::test(migrations = "../../migrations")]
#[ignore = "requires DATABASE_URL and a PostgreSQL test database"]
async fn one_missed_read_is_not_gone_but_two_are(pool: PgPool) {
    let repository = PgPublicContractRepository::new(pool.clone());
    let start = crate::db_now();
    repository
        .register_region_demand(FORGE, start)
        .await
        .unwrap();
    complete_run(
        &repository,
        &[exchange(1, start), exchange(2, start)],
        start,
    )
    .await;

    let first = complete_run(
        &repository,
        &[exchange(1, start)],
        start + Duration::minutes(30),
    )
    .await;
    assert_eq!(first.gone, 0);
    assert_eq!(gone_at(&pool, 2).await, None);

    let second = start + Duration::hours(1);
    let outcome = complete_run(&repository, &[exchange(1, start)], second).await;
    assert_eq!(outcome.gone, 1);
    assert_eq!(gone_at(&pool, 2).await, Some(second));
    assert_eq!(outcome.contracts, 1);
}

#[sqlx::test(migrations = "../../migrations")]
#[ignore = "requires DATABASE_URL and a PostgreSQL test database"]
async fn a_contract_seen_again_loses_its_miss(pool: PgPool) {
    let repository = PgPublicContractRepository::new(pool.clone());
    let start = crate::db_now();
    repository
        .register_region_demand(FORGE, start)
        .await
        .unwrap();
    complete_run(
        &repository,
        &[exchange(1, start), exchange(2, start)],
        start,
    )
    .await;
    complete_run(
        &repository,
        &[exchange(1, start)],
        start + Duration::minutes(30),
    )
    .await;
    // Shifted pages: back in the next read, so the earlier miss doesn't count.
    complete_run(
        &repository,
        &[exchange(1, start), exchange(2, start)],
        start + Duration::hours(1),
    )
    .await;
    complete_run(
        &repository,
        &[exchange(1, start)],
        start + Duration::minutes(90),
    )
    .await;

    assert_eq!(gone_at(&pool, 2).await, None);
}

#[sqlx::test(migrations = "../../migrations")]
#[ignore = "requires DATABASE_URL and a PostgreSQL test database"]
async fn an_expired_contract_is_gone_at_its_first_miss(pool: PgPool) {
    let repository = PgPublicContractRepository::new(pool.clone());
    let start = crate::db_now();
    repository
        .register_region_demand(FORGE, start)
        .await
        .unwrap();
    let expiring = PublicContract {
        date_expired: start + Duration::minutes(10),
        ..exchange(3, start)
    };
    complete_run(&repository, &[exchange(1, start), expiring], start).await;

    let later = start + Duration::minutes(30);
    let outcome = complete_run(&repository, &[exchange(1, start)], later).await;

    assert_eq!(outcome.gone, 1);
    assert_eq!(gone_at(&pool, 3).await, Some(later));
}

#[sqlx::test(migrations = "../../migrations")]
#[ignore = "requires DATABASE_URL and a PostgreSQL test database"]
async fn a_failed_run_keeps_its_pages_marks_nothing_gone_and_backs_off(pool: PgPool) {
    let repository = PgPublicContractRepository::new(pool.clone());
    let start = crate::db_now();
    repository
        .register_region_demand(FORGE, start)
        .await
        .unwrap();
    complete_run(
        &repository,
        &[exchange(1, start), exchange(2, start)],
        start,
    )
    .await;
    complete_run(
        &repository,
        &[exchange(1, start)],
        start + Duration::minutes(30),
    )
    .await;

    let now = start + Duration::hours(1);
    let failing = claim(&repository, now).await;
    repository
        .store_list_page(&[exchange(5, now)], now)
        .await
        .unwrap();
    assert!(repository
        .fail_list_run(failing, "page 3: EVE is temporarily unavailable", now, now)
        .await
        .unwrap());

    // Contract 2 already had one miss; an incomplete run doesn't add one.
    assert_eq!(gone_at(&pool, 2).await, None);
    assert_eq!(items_state(&pool, 5).await.0, "pending");
    let (state, next_refresh_at): (String, DateTime<Utc>) = sqlx::query_as(
        "SELECT refresh_state, next_refresh_at FROM public_contract_regions WHERE region_id = $1",
    )
    .bind(FORGE)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(state, "failed");
    assert_eq!(next_refresh_at, now + Duration::minutes(1));
    assert!(repository
        .claim_due_regions(now, now + Duration::minutes(10), 10)
        .await
        .unwrap()
        .is_empty());
}

#[sqlx::test(migrations = "../../migrations")]
#[ignore = "requires DATABASE_URL and a PostgreSQL test database"]
async fn a_claim_is_exclusive_and_a_lost_claim_changes_nothing(pool: PgPool) {
    let repository = PgPublicContractRepository::new(pool.clone());
    let now = crate::db_now();
    repository.register_region_demand(FORGE, now).await.unwrap();
    let first = claim(&repository, now).await;
    assert!(repository
        .claim_due_regions(now, now + Duration::minutes(10), 10)
        .await
        .unwrap()
        .is_empty());

    // The lease lapses and another pass takes the region.
    let later = now + Duration::minutes(11);
    let second = claim(&repository, later).await;
    assert_eq!(
        repository
            .complete_list_run(first, &[], 0, later, later)
            .await
            .unwrap(),
        None
    );
    assert!(!repository
        .fail_list_run(first, "late", later, later)
        .await
        .unwrap());
    assert!(repository
        .complete_list_run(second, &[], 0, later, later)
        .await
        .unwrap()
        .is_some());
}

#[sqlx::test(migrations = "../../migrations")]
#[ignore = "requires DATABASE_URL and a PostgreSQL test database"]
async fn a_dormant_region_is_not_claimed(pool: PgPool) {
    let repository = PgPublicContractRepository::new(pool.clone());
    let now = crate::db_now();
    repository
        .register_region_demand(DOMAIN, now - Duration::days(8))
        .await
        .unwrap();
    assert!(repository
        .claim_due_regions(now, now + Duration::minutes(10), 10)
        .await
        .unwrap()
        .is_empty());

    repository
        .register_region_demand(DOMAIN, now)
        .await
        .unwrap();
    assert_eq!(claim(&repository, now).await.region_id, DOMAIN);
}

#[sqlx::test(migrations = "../../migrations")]
#[ignore = "requires DATABASE_URL and a PostgreSQL test database"]
async fn couriers_and_loans_are_never_queued_for_items(pool: PgPool) {
    let repository = PgPublicContractRepository::new(pool.clone());
    let now = crate::db_now();
    repository.register_region_demand(FORGE, now).await.unwrap();
    let outcome = complete_run(
        &repository,
        &[
            exchange(10, now),
            contract(11, ContractType::Auction, now),
            contract(12, ContractType::Courier, now),
            contract(13, ContractType::Loan, now),
        ],
        now,
    )
    .await;

    assert_eq!(outcome.contracts, 3);
    assert_eq!(outcome.items_pending, 2);
    let mut due = repository.due_items(FORGE, now, 10).await.unwrap();
    due.sort_unstable();
    assert_eq!(due, [10, 11]);
    assert_eq!(items_state(&pool, 12).await.0, "not_applicable");
}

#[sqlx::test(migrations = "../../migrations")]
#[ignore = "requires DATABASE_URL and a PostgreSQL test database"]
async fn the_items_queue_takes_the_newest_contracts_first(pool: PgPool) {
    let repository = PgPublicContractRepository::new(pool.clone());
    let now = crate::db_now();
    repository.register_region_demand(FORGE, now).await.unwrap();
    // date_issued is `now - contract_id % 100` hours: 1 is the newest.
    complete_run(
        &repository,
        &[exchange(3, now), exchange(1, now), exchange(2, now)],
        now,
    )
    .await;

    assert_eq!(repository.due_items(FORGE, now, 2).await.unwrap(), [1, 2]);
}

#[sqlx::test(migrations = "../../migrations")]
#[ignore = "requires DATABASE_URL and a PostgreSQL test database"]
async fn items_failures_back_off_then_give_up(pool: PgPool) {
    let repository = PgPublicContractRepository::new(pool.clone());
    let now = crate::db_now();
    repository.register_region_demand(FORGE, now).await.unwrap();
    complete_run(&repository, &[exchange(1, now)], now).await;

    repository.record_items_failure(1, now).await.unwrap();
    assert!(repository
        .due_items(FORGE, now, 10)
        .await
        .unwrap()
        .is_empty());
    assert_eq!(
        repository
            .due_items(FORGE, now + Duration::minutes(5), 10)
            .await
            .unwrap(),
        [1]
    );
    let next: DateTime<Utc> = {
        repository.record_items_failure(1, now).await.unwrap();
        sqlx::query_scalar(
            "SELECT items_next_attempt_at FROM public_contracts WHERE contract_id = 1",
        )
        .fetch_one(&pool)
        .await
        .unwrap()
    };
    assert_eq!(next, now + Duration::minutes(10));

    for _ in 0..3 {
        repository.record_items_failure(1, now).await.unwrap();
    }
    assert_eq!(items_state(&pool, 1).await, ("failed".to_string(), 5));
    assert!(repository
        .due_items(FORGE, now + Duration::days(1), 10)
        .await
        .unwrap()
        .is_empty());
}

#[sqlx::test(migrations = "../../migrations")]
#[ignore = "requires DATABASE_URL and a PostgreSQL test database"]
async fn stored_items_replace_earlier_ones_and_set_the_single_type(pool: PgPool) {
    let repository = PgPublicContractRepository::new(pool.clone());
    let now = crate::db_now();
    repository.register_region_demand(FORGE, now).await.unwrap();
    complete_run(&repository, &[exchange(1, now), exchange(2, now)], now).await;
    let bpc = PublicContractItem {
        blueprint: Some(ItemBlueprint {
            copy: true,
            material_efficiency: 10,
            time_efficiency: 20,
            runs: Some(5),
        }),
        ..item(1, 12_006, 1)
    };

    for _ in 0..2 {
        repository
            .store_items(1, std::slice::from_ref(&bpc), now)
            .await
            .unwrap();
    }
    repository
        .store_items(
            2,
            &[
                item(1, 34, 1_000),
                PublicContractItem {
                    is_included: false,
                    ..item(2, 35, 10)
                },
            ],
            now,
        )
        .await
        .unwrap();

    let rows: Vec<(i64, i64, Option<bool>, Option<i32>)> = sqlx::query_as(
        "SELECT contract_id, type_id, is_blueprint_copy, runs FROM public_contract_items ORDER BY contract_id, record_id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        rows,
        [
            (1, 12_006, Some(true), Some(5)),
            (2, 34, None, None),
            (2, 35, None, None)
        ]
    );
    let singles: Vec<(i64, Option<i64>, Option<i64>, String)> = sqlx::query_as(
        "SELECT contract_id, single_type_id, offered_quantity, items_state FROM public_contracts ORDER BY contract_id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        singles,
        [
            (1, Some(12_006), Some(1), "fetched".to_string()),
            (2, None, None, "fetched".to_string())
        ]
    );
    assert!(repository
        .due_items(FORGE, now, 10)
        .await
        .unwrap()
        .is_empty());
}

#[sqlx::test(migrations = "../../migrations")]
#[ignore = "requires DATABASE_URL and a PostgreSQL test database"]
async fn a_204_marks_the_contract_gone_even_when_it_is_listed_again(pool: PgPool) {
    let repository = PgPublicContractRepository::new(pool.clone());
    let now = crate::db_now();
    repository.register_region_demand(FORGE, now).await.unwrap();
    complete_run(&repository, &[exchange(1, now)], now).await;

    repository.mark_items_gone(1, now).await.unwrap();
    // ESI's list cache can still show it for a while.
    complete_run(
        &repository,
        &[exchange(1, now)],
        now + Duration::minutes(30),
    )
    .await;

    assert_eq!(gone_at(&pool, 1).await, Some(now));
    assert_eq!(items_state(&pool, 1).await.0, "gone");
}

#[sqlx::test(migrations = "../../migrations")]
#[ignore = "requires DATABASE_URL and a PostgreSQL test database"]
async fn pruning_removes_old_gone_contracts_and_dormant_regions(pool: PgPool) {
    let repository = PgPublicContractRepository::new(pool.clone());
    let now = crate::db_now();
    let long_ago = now - Duration::days(31);
    repository.register_region_demand(FORGE, now).await.unwrap();
    complete_run(&repository, &[exchange(1, now), exchange(2, now)], now).await;
    repository
        .store_items(1, &[item(1, 34, 1)], now)
        .await
        .unwrap();
    repository
        .mark_items_gone(1, now - Duration::days(8))
        .await
        .unwrap();
    repository
        .mark_items_gone(2, now - Duration::days(6))
        .await
        .unwrap();

    repository
        .register_region_demand(DOMAIN, long_ago)
        .await
        .unwrap();
    sqlx::query("UPDATE public_contract_regions SET last_needed_at = $1 WHERE region_id = $2")
        .bind(long_ago)
        .bind(DOMAIN)
        .execute(&pool)
        .await
        .unwrap();
    let dormant = PublicContract {
        region_id: DOMAIN,
        ..exchange(3, now)
    };
    repository
        .store_list_page(&[dormant], long_ago)
        .await
        .unwrap();

    let outcome = repository.prune(now).await.unwrap();

    assert_eq!(outcome.gone_contracts, 1);
    assert_eq!(outcome.dormant_contracts, 1);
    let left: Vec<i64> = sqlx::query_scalar("SELECT contract_id FROM public_contracts")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(left, [2]);
    let items: i64 = sqlx::query_scalar("SELECT count(*) FROM public_contract_items")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(items, 0);
}

#[sqlx::test(migrations = "../../migrations")]
#[ignore = "requires DATABASE_URL and a PostgreSQL test database"]
async fn covered_regions_count_live_contracts_and_skip_dormant_ones(pool: PgPool) {
    let repository = PgPublicContractRepository::new(pool.clone());
    let now = crate::db_now();
    repository.register_region_demand(FORGE, now).await.unwrap();
    repository
        .register_region_demand(DOMAIN, now - Duration::days(8))
        .await
        .unwrap();
    complete_run(
        &repository,
        &[
            exchange(1, now),
            exchange(2, now),
            contract(3, ContractType::Courier, now),
        ],
        now,
    )
    .await;
    repository
        .store_items(1, &[item(1, 34, 1)], now)
        .await
        .unwrap();
    repository.mark_items_gone(2, now).await.unwrap();

    assert_eq!(
        repository.covered_regions(now).await.unwrap(),
        [iskworks_core::public_contract::CoveredRegion {
            region_id: FORGE,
            listed_at: Some(now),
            contracts: 2,
            items_pending: 0,
        }]
    );
}
