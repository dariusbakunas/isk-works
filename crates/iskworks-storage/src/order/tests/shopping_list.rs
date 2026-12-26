use chrono::Duration;
use iskworks_core::fitting::FitId;
use iskworks_core::shopping_list::{
    NewShoppingEntry, ShoppingEntry, ShoppingEntryId, ShoppingEntryKind, ShoppingLine,
    ShoppingListRepository, ShoppingListSettings, SHOPPING_BUILDS_MAX, SHOPPING_LINE_MAX,
    SHOPPING_QUANTITY_MAX,
};
use iskworks_core::{MarketScope, StoreError};

use super::*;
use crate::PgShoppingListRepository;

// --- The shopping list (next to Epics: they replace its Builds) ---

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

fn new_entry(label: &str, quantity: u64, of: &[(i64, u64)]) -> NewShoppingEntry {
    NewShoppingEntry {
        label: label.to_string(),
        quantity,
        lines: lines(of),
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
async fn an_epic_replaces_its_build_until_it_is_canceled(pool: PgPool) {
    let (workspace_id, owner_id, import_id) = fixture_workspace(&pool).await;
    let build_id = fixture_build(&pool, workspace_id, owner_id, import_id).await;
    let list = PgShoppingListRepository::new(pool.clone());
    let now = crate::db_now();
    // An Epic from before the Build was added doesn't replace it.
    epic_from(
        &pool,
        workspace_id,
        owner_id,
        build_id,
        now - Duration::hours(1),
    )
    .await;
    let id = list
        .add_shopping_build(workspace_id, build_id)
        .await
        .unwrap();

    let entries = list.shopping_entries(workspace_id).await.unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].id, id);
    assert_eq!(entries[0].kind, ShoppingEntryKind::Build);
    assert_eq!(entries[0].build_id, Some(build_id));
    assert_eq!(entries[0].label, "Test Build");
    assert_eq!((entries[0].quantity, entries[0].lines.len()), (1, 0));

    let later = crate::db_now() + Duration::seconds(1);
    let epic = epic_from(&pool, workspace_id, owner_id, build_id, later).await;
    assert_eq!(list.shopping_entries(workspace_id).await.unwrap(), []);

    set_order_time(&pool, epic, "canceled_at = now()").await;
    assert_eq!(list.shopping_entries(workspace_id).await.unwrap().len(), 1);

    // Finished work stays off the list, until the Build is added again.
    let done = epic_from(&pool, workspace_id, owner_id, build_id, later).await;
    set_order_time(&pool, done, "started_at = now(), completed_at = now()").await;
    assert_eq!(list.shopping_entries(workspace_id).await.unwrap(), []);
    sqlx::query("UPDATE orders SET created_at = now() - interval '1 second' WHERE id = $1")
        .bind(done.0)
        .execute(&pool)
        .await
        .unwrap();
    let again = list
        .add_shopping_build(workspace_id, build_id)
        .await
        .unwrap();
    assert_eq!(again, id);
    assert_eq!(list.shopping_entries(workspace_id).await.unwrap().len(), 1);
}

#[ignore = "requires DATABASE_URL and a PostgreSQL test database"]
#[sqlx::test(migrations = "../../migrations")]
async fn only_a_workspaces_own_root_builds_up_to_the_limit(pool: PgPool) {
    let (workspace_id, owner_id, import_id) = fixture_workspace(&pool).await;
    let (other_workspace, _) = fixture_second_workspace(&pool).await;
    let root = fixture_build(&pool, workspace_id, owner_id, import_id).await;
    let producer = fixture_build(&pool, workspace_id, owner_id, import_id).await;
    sqlx::query("UPDATE builds SET plan_root_build_id = $2 WHERE id = $1")
        .bind(producer.0)
        .bind(root.0)
        .execute(&pool)
        .await
        .unwrap();
    let list = PgShoppingListRepository::new(pool.clone());

    assert_eq!(
        list.add_shopping_build(other_workspace, root).await,
        Err(StoreError::NotFound)
    );
    assert!(matches!(
        list.add_shopping_build(workspace_id, producer).await,
        Err(StoreError::Validation(_))
    ));

    list.add_shopping_build(workspace_id, root).await.unwrap();
    for _ in 1..SHOPPING_BUILDS_MAX {
        let build = fixture_build(&pool, workspace_id, owner_id, import_id).await;
        list.add_shopping_build(workspace_id, build).await.unwrap();
    }
    let extra = fixture_build(&pool, workspace_id, owner_id, import_id).await;
    assert!(matches!(
        list.add_shopping_build(workspace_id, extra).await,
        Err(StoreError::Validation(_))
    ));
    // One already on the list can still be added again.
    list.add_shopping_build(workspace_id, root).await.unwrap();

    sqlx::query("DELETE FROM shopping_list_entries WHERE build_id <> $1")
        .bind(root.0)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM builds WHERE id = $1")
        .bind(producer.0)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM builds WHERE id = $1")
        .bind(root.0)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(list.shopping_entries(workspace_id).await.unwrap(), []);
}

#[ignore = "requires DATABASE_URL and a PostgreSQL test database"]
#[sqlx::test(migrations = "../../migrations")]
async fn adding_a_fit_again_replaces_its_lines_and_adds_ships(pool: PgPool) {
    let (workspace_id, _, _) = fixture_workspace(&pool).await;
    let (other_workspace, _) = fixture_second_workspace(&pool).await;
    let fit = fixture_fit(&pool, workspace_id).await;
    let list = PgShoppingListRepository::new(pool.clone());

    assert_eq!(
        list.add_shopping_fit(other_workspace, fit, new_entry("Harpy", 1, &[(34, 1)]))
            .await,
        Err(StoreError::NotFound)
    );
    let id = list
        .add_shopping_fit(
            workspace_id,
            fit,
            new_entry("Harpy", 2, &[(34, 1), (35, 1)]),
        )
        .await
        .unwrap();
    let again = list
        .add_shopping_fit(workspace_id, fit, new_entry("Harpy v2", 3, &[(34, 4)]))
        .await
        .unwrap();
    assert_eq!(again, id);
    let too_many = new_entry("Harpy v2", SHOPPING_QUANTITY_MAX, &[(36, 1)]);
    assert!(matches!(
        list.add_shopping_fit(workspace_id, fit, too_many).await,
        Err(StoreError::Validation(_))
    ));

    // A deleted fit keeps its entry.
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
    assert_eq!(held(&entries[0]), [(34, 4)]);
    // Its lines are as old as the entry, not as the last change.
    assert_eq!(entries[0].lines[0].added_at, entries[0].added_at);
}

#[ignore = "requires DATABASE_URL and a PostgreSQL test database"]
#[sqlx::test(migrations = "../../migrations")]
async fn loose_items_share_one_entry(pool: PgPool) {
    let (workspace_id, _, _) = fixture_workspace(&pool).await;
    let list = PgShoppingListRepository::new(pool.clone());

    list.set_shopping_item(workspace_id, 34, 0).await.unwrap();
    assert_eq!(list.shopping_entries(workspace_id).await.unwrap(), []);

    list.add_shopping_items(workspace_id, lines(&[(34, 10), (35, 5)]))
        .await
        .unwrap();
    let now = crate::db_now();
    sqlx::query("UPDATE shopping_list_lines SET added_at = $1 WHERE type_id = 34")
        .bind(now - Duration::hours(2))
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE shopping_list_lines SET added_at = $1 WHERE type_id = 35")
        .bind(now)
        .execute(&pool)
        .await
        .unwrap();
    list.add_shopping_items(workspace_id, lines(&[(34, 7)]))
        .await
        .unwrap();
    list.set_shopping_item(workspace_id, 35, 2).await.unwrap();
    let too_many = lines(&[(35, 1), (34, SHOPPING_LINE_MAX)]);
    assert!(matches!(
        list.add_shopping_items(workspace_id, too_many).await,
        Err(StoreError::Validation(_))
    ));

    let entries = list.shopping_entries(workspace_id).await.unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].kind, ShoppingEntryKind::Items);
    assert_eq!(held(&entries[0]), [(34, 17), (35, 2)]);
    assert!(entries[0].lines[0].added_at < now - Duration::hours(1));
    assert!(entries[0].lines[1].added_at >= now);
    assert!(matches!(
        list.set_shopping_quantity(workspace_id, entries[0].id, 2)
            .await,
        Err(StoreError::Validation(_))
    ));

    list.set_shopping_item(workspace_id, 34, 0).await.unwrap();
    list.set_shopping_item(workspace_id, 35, 0).await.unwrap();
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
        include_epics: false,
    };
    list.save_shopping_settings(workspace_id, settings)
        .await
        .unwrap();
    let mut ids: Vec<ShoppingEntryId> = Vec::new();
    for _ in 0..2 {
        let entry = new_entry("Harpy Blueprint", 10, &[(20410, 2)]);
        ids.push(
            list.add_shopping_invention(workspace_id, entry)
                .await
                .unwrap(),
        );
    }

    assert_eq!(
        list.set_shopping_quantity(other_workspace, ids[0], 1).await,
        Err(StoreError::NotFound)
    );
    assert_eq!(
        list.remove_shopping_entry(other_workspace, ids[0]).await,
        Err(StoreError::NotFound)
    );
    list.clear_shopping_list(other_workspace).await.unwrap();
    list.set_shopping_quantity(workspace_id, ids[0], 4)
        .await
        .unwrap();
    list.remove_shopping_entry(workspace_id, ids[1])
        .await
        .unwrap();

    let entries = list.shopping_entries(workspace_id).await.unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!((entries[0].id, entries[0].quantity), (ids[0], 4));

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
