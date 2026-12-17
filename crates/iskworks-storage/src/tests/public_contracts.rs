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

// ---- search --------------------------------------------------------------

mod search {
    use iskworks_core::public_contract::{
        BlueprintFilter, BlueprintKind, ContractSearch, PublicContractSearchRepository,
        SearchCursor, SearchSort, TypeMatch,
    };

    use super::*;

    const ISHTAR: i64 = 12_005;
    const ISHTAR_BLUEPRINT: i64 = 12_006;
    const TRITANIUM: i64 = 34;
    const PLEX: i64 = 44_992;

    fn query(region_ids: &[i64]) -> ContractSearch {
        ContractSearch {
            region_ids: region_ids.to_vec(),
            contract_type: ContractType::ItemExchange,
            type_ids: None,
            type_match: TypeMatch::Exact,
            blueprint: None,
            min_price: None,
            max_price: None,
            exclude_wanted: true,
            location_id: None,
            system_ids: None,
            sort: SearchSort::Price,
            after: None,
            limit: 50,
        }
    }

    fn priced(contract_id: i64, price: i64, now: DateTime<Utc>) -> PublicContract {
        PublicContract {
            price: Some(Decimal::from(price)),
            ..exchange(contract_id, now)
        }
    }

    fn wanted(record_id: i64, type_id: i64, quantity: i64) -> PublicContractItem {
        PublicContractItem {
            is_included: false,
            ..item(record_id, type_id, quantity)
        }
    }

    fn blueprint(
        record_id: i64,
        copy: bool,
        me: i32,
        te: i32,
        runs: Option<i32>,
    ) -> PublicContractItem {
        PublicContractItem {
            blueprint: Some(ItemBlueprint {
                copy,
                material_efficiency: me,
                time_efficiency: te,
                runs,
            }),
            ..item(record_id, ISHTAR_BLUEPRINT, 1)
        }
    }

    /// Lists `contracts` in a complete run and stores each one's items.
    async fn seed(
        repository: &PgPublicContractRepository,
        contracts: Vec<(PublicContract, Vec<PublicContractItem>)>,
        now: DateTime<Utc>,
    ) {
        repository.register_region_demand(FORGE, now).await.unwrap();
        let listed: Vec<PublicContract> = contracts.iter().map(|(c, _)| c.clone()).collect();
        complete_run(repository, &listed, now).await;
        for (contract, items) in contracts {
            if contract.has_items() {
                repository
                    .store_items(contract.contract_id, &items, now)
                    .await
                    .unwrap();
            }
        }
    }

    async fn prices(pool: &PgPool, prices: &[(i64, Option<i64>)], now: DateTime<Utc>) {
        for (type_id, average) in prices {
            sqlx::query(
                "INSERT INTO industry_adjusted_price_observations \
                 (id, type_id, adjusted_price, average_price, observed_at, source_checksum, source_url) \
                 VALUES (gen_random_uuid(), $1, 1, $2, $3, 'test', 'test')",
            )
            .bind(type_id)
            .bind(average.map(Decimal::from))
            .bind(now)
            .execute(pool)
            .await
            .unwrap();
        }
    }

    fn ids(hits: &[iskworks_core::public_contract::SearchHit]) -> Vec<i64> {
        hits.iter().map(|hit| hit.contract.contract_id).collect()
    }

    #[ignore = "requires DATABASE_URL and a PostgreSQL test database"]
    #[sqlx::test(migrations = "../../migrations")]
    async fn exact_matches_single_type_contracts_and_contains_any_offering(pool: PgPool) {
        let repository = PgPublicContractRepository::new(pool.clone());
        let now = Utc::now();
        seed(
            &repository,
            vec![
                (priced(1, 300, now), vec![item(1, ISHTAR, 1)]),
                (
                    priced(2, 200, now),
                    vec![item(1, ISHTAR, 1), item(2, TRITANIUM, 100)],
                ),
                (priced(3, 100, now), vec![item(1, TRITANIUM, 100)]),
                // A swap: offers an Ishtar, wants PLEX.
                (
                    priced(4, 0, now),
                    vec![item(1, ISHTAR, 1), wanted(2, PLEX, 500)],
                ),
            ],
            now,
        )
        .await;

        let exact = ContractSearch {
            type_ids: Some(vec![ISHTAR]),
            ..query(&[FORGE])
        };
        assert_eq!(ids(&repository.search(&exact, now).await.unwrap()), [1]);
        let contains = ContractSearch {
            type_match: TypeMatch::Contains,
            ..exact.clone()
        };
        assert_eq!(
            ids(&repository.search(&contains, now).await.unwrap()),
            [2, 1]
        );
        let with_swaps = ContractSearch {
            exclude_wanted: false,
            ..contains
        };
        assert_eq!(
            ids(&repository.search(&with_swaps, now).await.unwrap()),
            [4, 2, 1]
        );
        // Another region sees nothing.
        assert!(repository
            .search(&query(&[DOMAIN]), now)
            .await
            .unwrap()
            .is_empty());
    }

    #[ignore = "requires DATABASE_URL and a PostgreSQL test database"]
    #[sqlx::test(migrations = "../../migrations")]
    async fn blueprint_filters_apply_to_the_matching_item(pool: PgPool) {
        let repository = PgPublicContractRepository::new(pool.clone());
        let now = Utc::now();
        seed(
            &repository,
            vec![
                (
                    priced(1, 100, now),
                    vec![blueprint(1, true, 10, 20, Some(5))],
                ),
                (
                    priced(2, 200, now),
                    vec![blueprint(1, true, 8, 16, Some(10))],
                ),
                (priced(3, 300, now), vec![blueprint(1, false, 10, 20, None)]),
                (
                    priced(4, 400, now),
                    vec![blueprint(1, true, 10, 20, Some(1))],
                ),
            ],
            now,
        )
        .await;
        let search = |blueprint| ContractSearch {
            type_ids: Some(vec![ISHTAR_BLUEPRINT]),
            blueprint: Some(blueprint),
            ..query(&[FORGE])
        };

        let copies_me10_runs5 = search(BlueprintFilter {
            kind: BlueprintKind::Copy,
            min_material_efficiency: Some(10),
            min_runs: Some(5),
            ..BlueprintFilter::default()
        });
        assert_eq!(
            ids(&repository.search(&copies_me10_runs5, now).await.unwrap()),
            [1]
        );
        let originals = search(BlueprintFilter {
            kind: BlueprintKind::Original,
            ..BlueprintFilter::default()
        });
        assert_eq!(ids(&repository.search(&originals, now).await.unwrap()), [3]);
        // Originals pass a runs minimum: their runs are unlimited.
        let any_te20_runs5 = search(BlueprintFilter {
            min_time_efficiency: Some(20),
            min_runs: Some(5),
            ..BlueprintFilter::default()
        });
        assert_eq!(
            ids(&repository.search(&any_te20_runs5, now).await.unwrap()),
            [1, 3]
        );
        // No type: any offered blueprint.
        let any_copy = ContractSearch {
            type_ids: None,
            ..search(BlueprintFilter {
                kind: BlueprintKind::Copy,
                ..BlueprintFilter::default()
            })
        };
        assert_eq!(
            ids(&repository.search(&any_copy, now).await.unwrap()),
            [1, 2, 4]
        );
    }

    #[ignore = "requires DATABASE_URL and a PostgreSQL test database"]
    #[sqlx::test(migrations = "../../migrations")]
    async fn pending_gone_and_expired_contracts_are_not_found(pool: PgPool) {
        let repository = PgPublicContractRepository::new(pool.clone());
        let now = Utc::now();
        seed(
            &repository,
            vec![
                (priced(1, 100, now), vec![item(1, ISHTAR, 1)]),
                (priced(2, 100, now), vec![item(1, ISHTAR, 1)]),
                (
                    PublicContract {
                        date_expired: now - Duration::minutes(1),
                        ..priced(3, 100, now)
                    },
                    vec![item(1, ISHTAR, 1)],
                ),
            ],
            now,
        )
        .await;
        repository.mark_items_gone(2, now).await.unwrap();
        // Listed, items not fetched yet.
        repository
            .store_list_page(&[priced(5, 100, now)], now)
            .await
            .unwrap();

        assert_eq!(
            ids(&repository.search(&query(&[FORGE]), now).await.unwrap()),
            [1]
        );
    }

    #[ignore = "requires DATABASE_URL and a PostgreSQL test database"]
    #[sqlx::test(migrations = "../../migrations")]
    async fn values_by_average_price_and_sorts_by_the_deal(pool: PgPool) {
        let repository = PgPublicContractRepository::new(pool.clone());
        let now = Utc::now();
        prices(
            &pool,
            &[
                (ISHTAR, Some(200)),
                (TRITANIUM, Some(5)),
                (PLEX, Some(3)),
                (99, None),
            ],
            now,
        )
        .await;
        seed(
            &repository,
            vec![
                // 200 → +50%.
                (priced(1, 300, now), vec![item(1, ISHTAR, 1)]),
                // 200 + 100×5 = 700 → -50%.
                (
                    priced(2, 350, now),
                    vec![item(1, ISHTAR, 1), item(2, TRITANIUM, 100)],
                ),
                // A BPC: unvalued, last.
                (
                    priced(3, 10, now),
                    vec![blueprint(1, true, 10, 20, Some(5))],
                ),
                // 200 - 10×3 = 170 → 0%; type 99 unpriced but counted.
                (
                    priced(4, 170, now),
                    vec![item(1, ISHTAR, 1), item(2, 99, 1), wanted(3, PLEX, 10)],
                ),
            ],
            now,
        )
        .await;
        let search = ContractSearch {
            exclude_wanted: false,
            sort: SearchSort::VsMarket,
            ..query(&[FORGE])
        };

        let hits = repository.search(&search, now).await.unwrap();
        assert_eq!(ids(&hits), [2, 4, 1, 3]);
        let by_id = |id: i64| {
            hits.iter()
                .find(|hit| hit.contract.contract_id == id)
                .unwrap()
        };
        assert_eq!(by_id(2).estimated_value, Some(Decimal::from(700)));
        assert_eq!(by_id(2).offered_lines, 2);
        assert_eq!(by_id(2).first_offered_type_id, Some(ISHTAR));
        assert_eq!(by_id(4).estimated_value, Some(Decimal::from(170)));
        assert_eq!(by_id(4).unpriced_type_ids, [99]);
        assert_eq!(by_id(4).wanted_lines, 1);
        assert_eq!(by_id(3).estimated_value, None);
        assert!(by_id(3).offers_blueprint_copy);
        assert_eq!(
            by_id(3).first_offered_blueprint.map(|b| b.runs),
            Some(Some(5))
        );
        assert_eq!(by_id(1).sort_key, Some(Decimal::new(5, 1)));
    }

    #[ignore = "requires DATABASE_URL and a PostgreSQL test database"]
    #[sqlx::test(migrations = "../../migrations")]
    async fn keyset_pages_neither_repeat_nor_skip(pool: PgPool) {
        let repository = PgPublicContractRepository::new(pool.clone());
        let now = Utc::now();
        // Ties on price and some single-type, some not, so both the tie
        // breaker and the missing per-unit keys are paged across.
        let contracts: Vec<_> = (1..=23)
            .map(|id| {
                let items = if id % 3 == 0 {
                    vec![item(1, ISHTAR, id), item(2, TRITANIUM, 1)]
                } else {
                    vec![item(1, ISHTAR, id)]
                };
                (priced(id, 100 * (id % 4), now), items)
            })
            .collect();
        seed(&repository, contracts, now).await;

        for sort in [
            SearchSort::Price,
            SearchSort::PricePerUnit,
            SearchSort::VsMarket,
            SearchSort::Issued,
            SearchSort::Expires,
        ] {
            let mut seen = Vec::new();
            let mut after = None;
            loop {
                let search = ContractSearch {
                    type_ids: Some(vec![ISHTAR]),
                    type_match: TypeMatch::Contains,
                    sort,
                    after,
                    limit: 5,
                    ..query(&[FORGE])
                };
                let hits = repository.search(&search, now).await.unwrap();
                let Some(last) = hits.last() else { break };
                after = Some(SearchCursor {
                    sort,
                    key: last.sort_key,
                    contract_id: last.contract.contract_id,
                });
                seen.extend(ids(&hits));
            }
            let mut sorted = seen.clone();
            sorted.sort_unstable();
            assert_eq!(sorted, (1..=23).collect::<Vec<_>>(), "{sort:?}: {seen:?}");
        }
    }

    #[ignore = "requires DATABASE_URL and a PostgreSQL test database"]
    #[sqlx::test(migrations = "../../migrations")]
    async fn couriers_filter_and_sort_by_reward(pool: PgPool) {
        let repository = PgPublicContractRepository::new(pool.clone());
        let now = Utc::now();
        let courier = |id: i64, reward: i64| PublicContract {
            reward: Some(Decimal::from(reward)),
            price: None,
            ..contract(id, ContractType::Courier, now)
        };
        seed(
            &repository,
            vec![
                (courier(1, 5_000_000), vec![]),
                (courier(2, 20_000_000), vec![]),
                (courier(3, 1_000_000), vec![]),
            ],
            now,
        )
        .await;
        let search = ContractSearch {
            contract_type: ContractType::Courier,
            min_price: Some(Decimal::from(2_000_000)),
            ..query(&[FORGE])
        };

        assert_eq!(ids(&repository.search(&search, now).await.unwrap()), [2, 1]);
    }

    #[ignore = "requires DATABASE_URL and a PostgreSQL test database"]
    #[sqlx::test(migrations = "../../migrations")]
    async fn a_complete_run_fills_start_systems_and_search_filters_by_them(pool: PgPool) {
        let sde = crate::PgSdeRepository::new(pool.clone());
        let dataset = crate::tests::fixture_sde("checksum", "1");
        let import_id = sde
            .begin_import(iskworks_sde::NewImport {
                source_version: "1".into(),
                source_label: "test".into(),
                source_checksum: "checksum".into(),
                started_at: Utc::now(),
            })
            .await
            .unwrap();
        sde.write_dataset(import_id, &dataset, &iskworks_sde::NoopProgressReporter)
            .await
            .unwrap();
        sde.activate_import(import_id, dataset.counts(), Utc::now())
            .await
            .unwrap();
        let repository = PgPublicContractRepository::new(pool.clone());
        let now = Utc::now();
        let at = |id: i64, location: i64| PublicContract {
            start_location_id: Some(location),
            ..priced(id, 100, now)
        };
        // The fixture's station is in system 30_000_772; the structure is
        // unknown everywhere.
        seed(
            &repository,
            vec![
                (at(1, 60_000_001), vec![item(1, ISHTAR, 1)]),
                (at(2, 1_035_466_617_946), vec![item(1, ISHTAR, 1)]),
            ],
            now,
        )
        .await;

        let near = ContractSearch {
            system_ids: Some(vec![30_000_772]),
            ..query(&[FORGE])
        };
        let hits = repository.search(&near, now).await.unwrap();
        assert_eq!(ids(&hits), [1]);
        assert_eq!(hits[0].start_system_id, Some(30_000_772));
        let at_structure = ContractSearch {
            location_id: Some(1_035_466_617_946),
            ..query(&[FORGE])
        };
        let hits = repository.search(&at_structure, now).await.unwrap();
        assert_eq!(ids(&hits), [2]);
        assert_eq!(hits[0].start_system_id, None);
    }

    #[ignore = "requires DATABASE_URL and a PostgreSQL test database"]
    #[sqlx::test(migrations = "../../migrations")]
    async fn a_contract_and_its_items_read_back_until_pruned(pool: PgPool) {
        let repository = PgPublicContractRepository::new(pool.clone());
        let now = Utc::now();
        seed(
            &repository,
            vec![(
                priced(1, 100, now),
                vec![wanted(2, PLEX, 5), item(1, ISHTAR, 1)],
            )],
            now,
        )
        .await;
        prices(&pool, &[(ISHTAR, Some(200)), (PLEX, None)], now).await;

        let stored = repository.contract(1).await.unwrap().unwrap();
        assert_eq!(
            (stored.contract.contract_type, stored.contract.price),
            (ContractType::ItemExchange, Some(Decimal::from(100)))
        );
        assert_eq!(
            stored.items_state,
            iskworks_core::public_contract::ItemsState::Fetched
        );
        assert_eq!(stored.gone_at, None);
        let items = repository.contract_items(1).await.unwrap();
        assert_eq!(
            items.iter().map(|i| i.record_id).collect::<Vec<_>>(),
            [1, 2]
        );
        let averages = repository.average_prices(&[ISHTAR, PLEX]).await.unwrap();
        assert_eq!(averages.len(), 1);
        assert_eq!(averages[&ISHTAR], Decimal::from(200));
        assert!(repository.contract(2).await.unwrap().is_none());
    }
}
