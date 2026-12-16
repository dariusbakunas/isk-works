use chrono::{DateTime, Utc};
use iskworks_core::contracts::CharacterContractRepository;
use iskworks_core::contracts::{
    CharacterContract, ContractAvailability, ContractBid, ContractItem, ContractStatus,
    ContractType, MAX_CONTRACT_ITEM_ATTEMPTS,
};
use iskworks_core::CharacterSyncRepository;

use super::*;

fn at(text: &str) -> DateTime<Utc> {
    text.parse().unwrap()
}

fn contract(contract_id: i64, contract_type: ContractType, issued: &str) -> CharacterContract {
    CharacterContract {
        contract_id,
        contract_type,
        status: ContractStatus::Outstanding,
        availability: ContractAvailability::Public,
        for_corporation: false,
        title: Some("Rorqual".to_string()),
        issuer_id: 2_119_000_001,
        issuer_corporation_id: 98_000_001,
        assignee_id: None,
        acceptor_id: None,
        date_issued: at(issued),
        date_expired: at("2027-01-15T00:00:00Z"),
        date_accepted: None,
        date_completed: None,
        days_to_complete: None,
        start_location_id: Some(60_003_760),
        end_location_id: Some(60_003_760),
        price: Some("2500000000.00".parse().unwrap()),
        buyout: None,
        reward: None,
        collateral: None,
        volume: Some("1300000".parse().unwrap()),
    }
}

fn item(record_id: i64) -> ContractItem {
    ContractItem {
        record_id,
        type_id: 28_352,
        quantity: 1,
        raw_quantity: Some(-1),
        is_singleton: true,
        is_included: true,
    }
}

async fn status_changed_at(pool: &PgPool, contract_id: i64) -> Option<DateTime<Utc>> {
    sqlx::query_scalar(
        "SELECT status_changed_at FROM character_contracts WHERE contract_id = $1 LIMIT 1",
    )
    .bind(contract_id)
    .fetch_one(pool)
    .await
    .unwrap()
}

#[sqlx::test(migrations = "../../migrations")]
#[ignore = "requires DATABASE_URL and a PostgreSQL test database"]
async fn storing_contracts_keeps_missing_ones_and_stamps_status_changes(pool: PgPool) {
    let (workspace_id, owner_id) = fixture_workspace(&pool).await;
    let alpha = fixture_connection(&pool, workspace_id, owner_id, "Alpha").await;
    let repository = PgEsiRepository::new(pool.clone());
    let first = contract(1, ContractType::ItemExchange, "2026-12-10T10:00:00Z");
    let finished_on_arrival = CharacterContract {
        status: ContractStatus::FinishedIssuer,
        ..contract(2, ContractType::Auction, "2026-12-09T10:00:00Z")
    };

    repository
        .store_contracts(
            alpha.id,
            &[first.clone(), finished_on_arrival],
            at("2026-12-16T10:00:00Z"),
        )
        .await
        .unwrap();
    assert_eq!(status_changed_at(&pool, 1).await, None);
    assert_eq!(
        status_changed_at(&pool, 2).await,
        Some(at("2026-12-16T10:00:00Z"))
    );

    // Contract 2 drops out of ESI's response; contract 1 is accepted.
    let accepted = CharacterContract {
        status: ContractStatus::Finished,
        ..first.clone()
    };
    repository
        .store_contracts(alpha.id, &[accepted], at("2026-12-16T10:15:00Z"))
        .await
        .unwrap();
    assert_eq!(
        status_changed_at(&pool, 1).await,
        Some(at("2026-12-16T10:15:00Z"))
    );
    // An unchanged status keeps its stamp.
    repository
        .store_contracts(
            alpha.id,
            &[CharacterContract {
                status: ContractStatus::Finished,
                ..first
            }],
            at("2026-12-16T10:30:00Z"),
        )
        .await
        .unwrap();
    assert_eq!(
        status_changed_at(&pool, 1).await,
        Some(at("2026-12-16T10:15:00Z"))
    );
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM character_contracts")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(rows, 2);
}

#[sqlx::test(migrations = "../../migrations")]
#[ignore = "requires DATABASE_URL and a PostgreSQL test database"]
async fn items_are_fetched_once_per_workspace_newest_first(pool: PgPool) {
    let (workspace_id, owner_id) = fixture_workspace(&pool).await;
    let alpha = fixture_connection(&pool, workspace_id, owner_id, "Alpha").await;
    let beta = fixture_connection(&pool, workspace_id, owner_id, "Beta").await;
    let repository = PgEsiRepository::new(pool.clone());
    let now = at("2026-12-16T10:00:00Z");
    let contracts = [
        contract(1, ContractType::ItemExchange, "2026-12-10T10:00:00Z"),
        contract(2, ContractType::Auction, "2026-12-12T10:00:00Z"),
        contract(3, ContractType::Courier, "2026-12-14T10:00:00Z"),
    ];
    repository
        .store_contracts(alpha.id, &contracts, now)
        .await
        .unwrap();
    // Beta sees contract 1 too (an alt-to-alt contract).
    repository
        .store_contracts(beta.id, &contracts[..1], now)
        .await
        .unwrap();

    assert_eq!(
        repository
            .contracts_needing_items(alpha.id, now, 100)
            .await
            .unwrap(),
        vec![2, 1]
    );
    assert_eq!(
        repository
            .contracts_needing_items(alpha.id, now, 1)
            .await
            .unwrap(),
        vec![2]
    );

    repository
        .store_contract_items(alpha.id, 1, &[item(10), item(11)], now)
        .await
        .unwrap();
    // Stored twice: items never change, so the second write is a no-op.
    repository
        .store_contract_items(beta.id, 1, &[item(10)], now)
        .await
        .unwrap();
    assert!(repository
        .contracts_needing_items(beta.id, now, 100)
        .await
        .unwrap()
        .is_empty());
    assert_eq!(
        repository
            .contracts_needing_items(alpha.id, now, 100)
            .await
            .unwrap(),
        vec![2]
    );
    // A character that first sees the contract after its items were stored
    // gets its row marked fetched too.
    let gamma = fixture_connection(&pool, workspace_id, owner_id, "Gamma").await;
    repository
        .store_contracts(gamma.id, &contracts[..1], now)
        .await
        .unwrap();
    let unfetched: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM character_contracts WHERE contract_id = 1 AND items_fetched_at IS NULL",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(unfetched, 0);
    let items: i64 =
        sqlx::query_scalar("SELECT count(*) FROM character_contract_items WHERE contract_id = 1")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(items, 2);
}

#[sqlx::test(migrations = "../../migrations")]
#[ignore = "requires DATABASE_URL and a PostgreSQL test database"]
async fn failed_item_fetches_back_off_and_give_up(pool: PgPool) {
    let (workspace_id, owner_id) = fixture_workspace(&pool).await;
    let alpha = fixture_connection(&pool, workspace_id, owner_id, "Alpha").await;
    let repository = PgEsiRepository::new(pool.clone());
    let now = at("2026-12-16T10:00:00Z");
    let finished = CharacterContract {
        status: ContractStatus::Finished,
        ..contract(2, ContractType::ItemExchange, "2026-12-11T10:00:00Z")
    };
    repository
        .store_contracts(
            alpha.id,
            &[
                contract(1, ContractType::ItemExchange, "2026-12-10T10:00:00Z"),
                finished,
            ],
            now,
        )
        .await
        .unwrap();

    repository
        .record_contract_items_failure(alpha.id, 1, now)
        .await
        .unwrap();
    repository
        .record_contract_items_failure(alpha.id, 2, now)
        .await
        .unwrap();
    // Backing off for 5 minutes; a finished contract gets one try only.
    assert_eq!(
        repository
            .contracts_needing_items(alpha.id, now, 100)
            .await
            .unwrap(),
        Vec::<i64>::new()
    );
    let later = at("2026-12-16T10:05:00Z");
    assert_eq!(
        repository
            .contracts_needing_items(alpha.id, later, 100)
            .await
            .unwrap(),
        vec![1]
    );

    for _ in 1..MAX_CONTRACT_ITEM_ATTEMPTS {
        repository
            .record_contract_items_failure(alpha.id, 1, later)
            .await
            .unwrap();
    }
    assert!(repository
        .contracts_needing_items(alpha.id, at("2026-12-17T10:00:00Z"), 100)
        .await
        .unwrap()
        .is_empty());
}

#[sqlx::test(migrations = "../../migrations")]
#[ignore = "requires DATABASE_URL and a PostgreSQL test database"]
async fn bids_are_added_not_replaced(pool: PgPool) {
    let (workspace_id, owner_id) = fixture_workspace(&pool).await;
    let alpha = fixture_connection(&pool, workspace_id, owner_id, "Alpha").await;
    let repository = PgEsiRepository::new(pool.clone());
    let bid = |bid_id: i64, amount: &str| ContractBid {
        bid_id,
        bidder_id: 2_119_000_009,
        amount: amount.parse().unwrap(),
        date_bid: at("2026-12-15T10:00:00Z"),
    };
    repository
        .store_contract_bids(alpha.id, 7, &[bid(1, "100000000")])
        .await
        .unwrap();
    repository
        .store_contract_bids(alpha.id, 7, &[bid(1, "100000000"), bid(2, "120000000")])
        .await
        .unwrap();
    let bids: i64 =
        sqlx::query_scalar("SELECT count(*) FROM character_contract_bids WHERE contract_id = 7")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(bids, 2);
}

#[sqlx::test(migrations = "../../migrations")]
#[ignore = "requires DATABASE_URL and a PostgreSQL test database"]
async fn workspace_reads_return_each_copy_with_items_bids_and_characters(pool: PgPool) {
    let (workspace_id, owner_id) = fixture_workspace(&pool).await;
    let alpha = fixture_connection(&pool, workspace_id, owner_id, "Alpha").await;
    let beta = fixture_connection(&pool, workspace_id, owner_id, "Beta").await;
    let (other_workspace, other_owner) = fixture_workspace(&pool).await;
    let stranger = fixture_connection(&pool, other_workspace, other_owner, "Stranger").await;
    let repository = PgEsiRepository::new(pool.clone());
    let now = at("2026-12-16T10:00:00Z");
    let shared = contract(1, ContractType::Auction, "2026-12-10T10:00:00Z");
    repository
        .store_contracts(alpha.id, std::slice::from_ref(&shared), now)
        .await
        .unwrap();
    repository
        .store_contracts(beta.id, std::slice::from_ref(&shared), now)
        .await
        .unwrap();
    repository
        .store_contracts(
            stranger.id,
            &[contract(
                9,
                ContractType::ItemExchange,
                "2026-12-10T10:00:00Z",
            )],
            now,
        )
        .await
        .unwrap();
    repository
        .store_contract_items(alpha.id, 1, &[item(10)], now)
        .await
        .unwrap();
    let bid = |bid_id: i64, amount: &str| ContractBid {
        bid_id,
        bidder_id: 2_119_000_009,
        amount: amount.parse().unwrap(),
        date_bid: now,
    };
    repository
        .store_contract_bids(alpha.id, 1, &[bid(1, "100"), bid(2, "150")])
        .await
        .unwrap();

    let stored = repository.workspace_contracts(workspace_id).await.unwrap();
    assert_eq!(stored.len(), 2);
    assert!(stored.iter().all(|copy| copy.contract == shared));
    assert!(stored.iter().all(|copy| copy.items_fetched));
    let items = repository
        .contract_items(workspace_id, &[1, 9])
        .await
        .unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[&1], vec![item(10)]);
    let bids = repository.contract_bids(workspace_id, &[1]).await.unwrap();
    assert_eq!(
        bids[&1].iter().map(|bid| bid.bid_id).collect::<Vec<_>>(),
        vec![2, 1]
    );
    let characters = repository.contract_characters(workspace_id).await.unwrap();
    assert_eq!(
        characters
            .iter()
            .map(|character| character.character_name.as_str())
            .collect::<Vec<_>>(),
        vec!["Alpha", "Beta"]
    );
}
