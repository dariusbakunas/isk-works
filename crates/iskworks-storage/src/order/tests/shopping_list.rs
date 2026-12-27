use chrono::Duration;
use iskworks_core::fitting::FitId;
use iskworks_core::shopping_list::{
    MissingLine, ShoppingAddition, ShoppingEntry, ShoppingEntryId, ShoppingEntryKind, ShoppingLine,
    ShoppingListRepository, ShoppingListSettings, ShoppingOrigin, SHOPPING_LINE_MAX,
    SHOPPING_QUANTITY_MAX,
};
use iskworks_core::{MarketScope, StoreError};

use super::*;
use crate::PgShoppingListRepository;

// --- The shopping list (next to Epics: they can be on it) ---

fn lines(lines: &[(i64, u64)]) -> Vec<ShoppingLine> {
    lines
        .iter()
        .map(|&(type_id, quantity)| ShoppingLine { type_id, quantity })
        .collect()
}

fn held(entry: &ShoppingEntry) -> Vec<(i64, u64)> {
    let lines = entry.lines.iter();
    lines.map(|line| (line.type_id, line.quantity)).collect()
}

/// `lines` are `(type, to buy, from stock)`.
fn addition(
    origin: ShoppingOrigin,
    label: &str,
    quantity: u64,
    lines: &[(i64, u64, u64)],
) -> ShoppingAddition {
    ShoppingAddition {
        origin,
        label: label.to_string(),
        quantity,
        lines: lines
            .iter()
            .map(|&(type_id, quantity, from_stock)| MissingLine {
                type_id,
                quantity,
                from_stock,
            })
            .collect(),
    }
}

async fn fixture_fit(pool: &PgPool, workspace_id: WorkspaceId) -> FitId {
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO fits (id, workspace_id, name, ship_type_id, created_at, updated_at) \
         VALUES ($1, $2, 'Harpy', 11381, now(), now())",
    )
    .bind(id)
    .bind(workspace_id.0)
    .execute(pool)
    .await
    .unwrap();
    FitId(id)
}

async fn epic_from(
    pool: &PgPool,
    workspace_id: WorkspaceId,
    owner_id: OwnerId,
    build_id: BuildId,
    created_at: chrono::DateTime<Utc>,
) -> OrderId {
    let snapshot = empty_price_snapshot();
    let mut order = draft_order(workspace_id, owner_id, build_id, snapshot.id);
    order.created_at = created_at;
    let (order, _) = PgOrderRepository::new(pool.clone())
        .create_order(NewOrder {
            order,
            price_snapshot: snapshot,
            requirements: vec![requirement(34, RequirementKind::Buy, 1)],
        })
        .await
        .unwrap();
    sqlx::query("UPDATE orders SET created_at = $2 WHERE id = $1")
        .bind(order.id.0)
        .bind(created_at)
        .execute(pool)
        .await
        .unwrap();
    order.id
}

async fn set_order_time(pool: &PgPool, order_id: OrderId, columns: &str) {
    sqlx::query(&format!("UPDATE orders SET {columns} WHERE id = $1"))
        .bind(order_id.0)
        .execute(pool)
        .await
        .unwrap();
}

#[ignore = "requires DATABASE_URL and a PostgreSQL test database"]
#[sqlx::test(migrations = "../../migrations")]
async fn a_build_added_again_adds_up_and_claims_its_stock(pool: PgPool) {
    let (workspace_id, owner_id, import_id) = fixture_workspace(&pool).await;
    let (other_workspace, _) = fixture_second_workspace(&pool).await;
    let build_id = fixture_build(&pool, workspace_id, owner_id, import_id).await;
    let list = PgShoppingListRepository::new(pool.clone());
    let build =
        |lines: &[(i64, u64, u64)]| addition(ShoppingOrigin::Build(build_id), "Old name", 1, lines);

    assert_eq!(
        list.add_shopping_entry(other_workspace, build(&[(34, 1, 0)]))
            .await,
        Err(StoreError::NotFound)
    );
    list.add_shopping_entry(workspace_id, build(&[(34, 60, 40), (35, 0, 9)]))
        .await
        .unwrap();
    list.set_shopping_bought(workspace_id, &[34], true)
        .await
        .unwrap();
    list.add_shopping_entry(workspace_id, build(&[(34, 100, 0), (36, 5, 0)]))
        .await
        .unwrap();

    let entries = list.shopping_entries(workspace_id).await.unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].kind, ShoppingEntryKind::Build);
    assert_eq!(entries[0].build_id, Some(build_id));
    // A Build goes by its current name.
    assert_eq!(entries[0].label, "Test Build");
    assert_eq!(entries[0].quantity, 2);
    assert_eq!(held(&entries[0]), [(34, 160), (35, 0), (36, 5)]);
    assert_eq!(entries[0].lines[0].bought, 60);
    assert_eq!(
        list.shopping_claims(workspace_id).await.unwrap(),
        lines(&[(34, 100), (35, 9), (36, 0)])
    );
    assert_eq!(list.shopping_claims(other_workspace).await.unwrap(), []);

    // What was added stays when the Build is deleted.
    sqlx::query("DELETE FROM builds WHERE id = $1")
        .bind(build_id.0)
        .execute(&pool)
        .await
        .unwrap();
    let entries = list.shopping_entries(workspace_id).await.unwrap();
    assert_eq!(entries[0].build_id, None);
    assert_eq!(entries[0].label, "Old name");
    assert_eq!(entries[0].lines.len(), 3);
}

#[ignore = "requires DATABASE_URL and a PostgreSQL test database"]
#[sqlx::test(migrations = "../../migrations")]
async fn a_build_and_the_epic_made_from_it_are_not_both_listed(pool: PgPool) {
    let (workspace_id, owner_id, import_id) = fixture_workspace(&pool).await;
    let build_id = fixture_build(&pool, workspace_id, owner_id, import_id).await;
    let list = PgShoppingListRepository::new(pool.clone());
    let now = crate::db_now();
    let made = |at| epic_from(&pool, workspace_id, owner_id, build_id, at);
    let earlier = made(now - Duration::hours(1)).await;
    let build = addition(ShoppingOrigin::Build(build_id), "Harpy", 1, &[(34, 60, 40)]);
    list.add_shopping_entry(workspace_id, build).await.unwrap();
    let later = made(crate::db_now() + Duration::seconds(1)).await;
    let epic = |id| addition(ShoppingOrigin::Epic(id), "Harpy x1", 1, &[(34, 60, 0)]);

    // Made from an earlier batch, it is its own work.
    list.add_shopping_entry(workspace_id, epic(earlier))
        .await
        .unwrap();
    list.add_shopping_entry(workspace_id, epic(earlier))
        .await
        .unwrap();
    assert!(matches!(
        list.add_shopping_entry(workspace_id, epic(later)).await,
        Err(StoreError::Validation(message)) if message.contains("Test Build") || message.contains("Harpy")
    ));
    let entries = list.shopping_entries(workspace_id).await.unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[1].kind, ShoppingEntryKind::Epic);
    assert_eq!(entries[1].order_id, Some(earlier));
    assert_eq!(
        (entries[1].quantity, held(&entries[1])),
        (1, vec![(34, 120)])
    );

    // The later Epic holds the stock the Build counted on.
    assert_eq!(list.shopping_claims(workspace_id).await.unwrap(), []);
    set_order_time(&pool, later, "canceled_at = now()").await;
    assert_eq!(
        list.shopping_claims(workspace_id).await.unwrap(),
        lines(&[(34, 40)])
    );
}

#[ignore = "requires DATABASE_URL and a PostgreSQL test database"]
#[sqlx::test(migrations = "../../migrations")]
async fn a_build_from_another_plan_is_refused(pool: PgPool) {
    let (workspace_id, owner_id, import_id) = fixture_workspace(&pool).await;
    let root = fixture_build(&pool, workspace_id, owner_id, import_id).await;
    let producer = fixture_build(&pool, workspace_id, owner_id, import_id).await;
    sqlx::query("UPDATE builds SET plan_root_build_id = $2 WHERE id = $1")
        .bind(producer.0)
        .bind(root.0)
        .execute(&pool)
        .await
        .unwrap();
    let list = PgShoppingListRepository::new(pool.clone());
    let build = addition(ShoppingOrigin::Build(producer), "Part", 1, &[(34, 1, 0)]);

    assert!(matches!(
        list.add_shopping_entry(workspace_id, build).await,
        Err(StoreError::Validation(_))
    ));
    assert_eq!(list.shopping_entries(workspace_id).await.unwrap(), []);
}

#[ignore = "requires DATABASE_URL and a PostgreSQL test database"]
#[sqlx::test(migrations = "../../migrations")]
async fn a_fit_added_again_adds_ships_and_outlives_the_fit(pool: PgPool) {
    let (workspace_id, _, _) = fixture_workspace(&pool).await;
    let fit = fixture_fit(&pool, workspace_id).await;
    let list = PgShoppingListRepository::new(pool.clone());
    let ships = |label, ships, lines: &[(i64, u64, u64)]| {
        addition(ShoppingOrigin::Fit(fit), label, ships, lines)
    };

    for entry in [
        ships("Harpy", 2, &[(34, 2, 0)]),
        ships("Harpy v2", 3, &[(34, 3, 0), (35, 3, 0)]),
    ] {
        list.add_shopping_entry(workspace_id, entry).await.unwrap();
    }
    for too_many in [
        ships("Harpy", SHOPPING_QUANTITY_MAX, &[(36, 1, 0)]),
        ships("Harpy", 1, &[(34, SHOPPING_LINE_MAX, 0)]),
    ] {
        assert!(matches!(
            list.add_shopping_entry(workspace_id, too_many).await,
            Err(StoreError::Validation(_))
        ));
    }

    sqlx::query("DELETE FROM fits WHERE id = $1")
        .bind(fit.0)
        .execute(&pool)
        .await
        .unwrap();
    let entries = list.shopping_entries(workspace_id).await.unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].fit_id, None);
    assert_eq!(entries[0].label, "Harpy v2");
    assert_eq!(entries[0].quantity, 5);
    assert_eq!(held(&entries[0]), [(34, 5), (35, 3)]);
}

#[ignore = "requires DATABASE_URL and a PostgreSQL test database"]
#[sqlx::test(migrations = "../../migrations")]
async fn loose_items_share_one_entry(pool: PgPool) {
    let (workspace_id, _, _) = fixture_workspace(&pool).await;
    let list = PgShoppingListRepository::new(pool.clone());

    list.add_shopping_items(workspace_id, lines(&[(34, 10), (35, 5)]))
        .await
        .unwrap();
    let now = crate::db_now();
    sqlx::query("UPDATE shopping_list_lines SET added_at = $1 WHERE type_id = 34")
        .bind(now - Duration::hours(2))
        .execute(&pool)
        .await
        .unwrap();
    list.add_shopping_items(workspace_id, lines(&[(34, 7)]))
        .await
        .unwrap();
    let too_many = lines(&[(35, 1), (34, SHOPPING_LINE_MAX)]);
    assert!(matches!(
        list.add_shopping_items(workspace_id, too_many).await,
        Err(StoreError::Validation(_))
    ));

    let entries = list.shopping_entries(workspace_id).await.unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].kind, ShoppingEntryKind::Items);
    assert_eq!(held(&entries[0]), [(34, 17), (35, 5)]);
    assert!(entries[0].lines[0].added_at < now - Duration::hours(1));

    // They are for stock, so they claim none of it, bought or not.
    list.set_shopping_bought(workspace_id, &[34, 35], true)
        .await
        .unwrap();
    assert_eq!(list.shopping_claims(workspace_id).await.unwrap(), []);
}

#[ignore = "requires DATABASE_URL and a PostgreSQL test database"]
#[sqlx::test(migrations = "../../migrations")]
async fn lines_can_be_changed_ticked_off_and_removed(pool: PgPool) {
    let (workspace_id, _, _) = fixture_workspace(&pool).await;
    let (other_workspace, _) = fixture_second_workspace(&pool).await;
    let list = PgShoppingListRepository::new(pool.clone());
    let new = addition(
        ShoppingOrigin::Invention,
        "Harpy",
        10,
        &[(34, 20, 0), (35, 4, 6)],
    );
    list.add_shopping_entry(workspace_id, new).await.unwrap();
    let id = list.shopping_entries(workspace_id).await.unwrap()[0].id;
    let now = || async {
        let entries = list.shopping_entries(workspace_id).await.unwrap();
        let lines = entries.first().map(|entry| entry.lines.clone());
        lines
            .unwrap_or_default()
            .iter()
            .map(|line| (line.type_id, line.quantity, line.bought))
            .collect::<Vec<_>>()
    };

    list.set_shopping_bought(other_workspace, &[34], true)
        .await
        .unwrap();
    assert_eq!(
        list.set_shopping_line(other_workspace, id, 34, 0).await,
        Err(StoreError::NotFound)
    );
    assert_eq!(
        list.set_shopping_line(workspace_id, id, 36, 1).await,
        Err(StoreError::NotFound)
    );
    assert_eq!(now().await, [(34, 20, 0), (35, 4, 0)]);

    list.set_shopping_bought(workspace_id, &[34], true)
        .await
        .unwrap();
    list.set_shopping_line(workspace_id, id, 34, 30)
        .await
        .unwrap();
    assert_eq!(now().await, [(34, 30, 20), (35, 4, 0)]);
    list.set_shopping_line(workspace_id, id, 34, 5)
        .await
        .unwrap();
    assert_eq!(now().await, [(34, 5, 5), (35, 4, 0)]);
    list.set_shopping_bought(workspace_id, &[34], false)
        .await
        .unwrap();
    assert_eq!(now().await, [(34, 5, 0), (35, 4, 0)]);

    // A line that uses stock stays to remember that.
    list.set_shopping_line(workspace_id, id, 35, 0)
        .await
        .unwrap();
    list.set_shopping_line(workspace_id, id, 34, 0)
        .await
        .unwrap();
    assert_eq!(now().await, [(35, 0, 0)]);
    assert_eq!(
        list.shopping_claims(workspace_id).await.unwrap(),
        lines(&[(35, 6)])
    );

    list.clear_shopping_list(workspace_id).await.unwrap();
    list.add_shopping_items(workspace_id, lines(&[(34, 1)]))
        .await
        .unwrap();
    let id = list.shopping_entries(workspace_id).await.unwrap()[0].id;
    list.set_shopping_line(workspace_id, id, 34, 0)
        .await
        .unwrap();
    assert_eq!(list.shopping_entries(workspace_id).await.unwrap(), []);
}

#[ignore = "requires DATABASE_URL and a PostgreSQL test database"]
#[sqlx::test(migrations = "../../migrations")]
async fn entries_and_settings_stay_in_their_workspace(pool: PgPool) {
    let (workspace_id, _, _) = fixture_workspace(&pool).await;
    let (other_workspace, _) = fixture_second_workspace(&pool).await;
    let list = PgShoppingListRepository::new(pool.clone());
    let settings = ShoppingListSettings {
        market: Some(MarketScope {
            region_id: 10_000_043,
            location_id: None,
        }),
    };
    list.save_shopping_settings(workspace_id, settings)
        .await
        .unwrap();
    // The same invention twice is two entries.
    for _ in 0..2 {
        let new = addition(
            ShoppingOrigin::Invention,
            "Harpy Blueprint",
            10,
            &[(20410, 2, 0)],
        );
        list.add_shopping_entry(workspace_id, new).await.unwrap();
    }
    let ids: Vec<ShoppingEntryId> = list
        .shopping_entries(workspace_id)
        .await
        .unwrap()
        .iter()
        .map(|entry| entry.id)
        .collect();
    assert_eq!(ids.len(), 2);

    assert_eq!(
        list.remove_shopping_entry(other_workspace, ids[0]).await,
        Err(StoreError::NotFound)
    );
    list.clear_shopping_list(other_workspace).await.unwrap();
    list.remove_shopping_entry(workspace_id, ids[1])
        .await
        .unwrap();
    let entries = list.shopping_entries(workspace_id).await.unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].id, ids[0]);

    list.clear_shopping_list(workspace_id).await.unwrap();
    assert_eq!(list.shopping_entries(workspace_id).await.unwrap(), []);
    assert_eq!(
        list.shopping_settings(workspace_id).await.unwrap(),
        settings
    );
    assert_eq!(
        list.shopping_settings(other_workspace).await.unwrap(),
        ShoppingListSettings::default()
    );
}
