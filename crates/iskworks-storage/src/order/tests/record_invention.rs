use super::*;
use iskworks_core::invention::InventedCopy;
use iskworks_core::order::{
    plan_copy_cost_attribution, BlueprintCopyCostRepository, RecordInventionInput,
    RecordInventionInputLine,
};

// ─── Explicit inventory recording -- invention ────────────────────────────
//
// One `record_ticket_invention` call = one immutable recording row + N
// Consumption events and no output, plus one pending `blueprint_copy_costs`
// row per successful attempt carrying an equal share of the batch cost.

const BLUEPRINT: i64 = 2186;
const DATACORE: i64 = 20419;
const DECRYPTOR: i64 = 34203;

/// Five attempts, two successes, with a decryptor: 10 datacores and 5
/// decryptors consumed, 90,000 of fees and 10,000 of other cost.
fn outcome(successes: u64) -> RecordInventionInput {
    RecordInventionInput {
        idempotency_key: Uuid::new_v4(),
        attempts: 5,
        successful_attempts: successes,
        decryptor_type_id: Some(DECRYPTOR),
        copy: InventedCopy {
            material_efficiency: 3,
            time_efficiency: 2,
            runs: 13,
        },
        inputs: vec![
            RecordInventionInputLine {
                type_id: DATACORE,
                type_name: "Datacore - Electronic Engineering".to_string(),
                quantity: 10,
            },
            RecordInventionInputLine {
                type_id: DECRYPTOR,
                type_name: "Parity Decryptor".to_string(),
                quantity: 5,
            },
        ],
        job_fees: Money::parse("90000").unwrap(),
        other_cost: Money::parse("10000").unwrap(),
        note: "batch one".to_string(),
    }
}

/// An Invention ticket for ten attempts, with 100 datacores at 1,000 and
/// 10 decryptors at 100,000 in stock.
async fn fixture(pool: &PgPool) -> (WorkspaceId, OwnerId, PgOrderRepository, Ticket) {
    let (workspace_id, owner_id, import_id) = fixture_workspace(pool).await;
    // Posting an inventory event checks the type against the active SDE.
    seed_sde_type(
        pool,
        import_id,
        DATACORE,
        "Datacore - Electronic Engineering",
    )
    .await;
    seed_sde_type(pool, import_id, DECRYPTOR, "Parity Decryptor").await;
    seed_inventory_balance_with_cost(
        pool,
        workspace_id,
        owner_id,
        DATACORE,
        "Datacore - Electronic Engineering",
        100,
        "100000.0000",
    )
    .await;
    seed_inventory_balance_with_cost(
        pool,
        workspace_id,
        owner_id,
        DECRYPTOR,
        "Parity Decryptor",
        10,
        "1000000.0000",
    )
    .await;
    let repository = PgOrderRepository::new(pool.clone());
    let (ticket, _) = repository
        .create_ticket(invention_ticket(
            workspace_id,
            owner_id,
            BLUEPRINT,
            "Hammerhead II Blueprint",
            10,
        ))
        .await
        .unwrap();
    (workspace_id, owner_id, repository, ticket)
}

/// `(eve_item_id, cost)` of every cost row, pending ones with item `None`.
async fn copy_costs(pool: &PgPool) -> Vec<(Option<i64>, Decimal)> {
    sqlx::query_as("SELECT eve_item_id, cost FROM blueprint_copy_costs ORDER BY eve_item_id, id")
        .fetch_all(pool)
        .await
        .unwrap()
}

/// A synced blueprint copy of `BLUEPRINT` at ME 3 / TE 2.
async fn seed_copy(
    pool: &PgPool,
    workspace_id: WorkspaceId,
    owner_id: OwnerId,
    eve_item_id: i64,
    licensed_runs: i64,
) {
    sqlx::query(
        "INSERT INTO blueprint_observations \
           (id, workspace_id, owner_id, eve_item_id, blueprint_type_id, captured_blueprint_name, \
            blueprint_kind, material_efficiency, time_efficiency, licensed_runs, location_id, \
            location_flag, observed_at, imported_at, source_checksum) \
         VALUES ($1, $2, $3, $4, $5, 'Hammerhead II Blueprint', 'copy', 3, 2, $6, 60003760, \
                 'Hangar', now(), now(), 'x')",
    )
    .bind(Uuid::new_v4())
    .bind(workspace_id.0)
    .bind(owner_id.0)
    .bind(eve_item_id)
    .bind(BLUEPRINT)
    .bind(licensed_runs)
    .execute(pool)
    .await
    .unwrap();
}

/// Plans and applies the attribution, as the app service does.
async fn attach(repository: &PgOrderRepository, workspace_id: WorkspaceId) -> u64 {
    let pending = repository.pending_copy_costs(workspace_id).await.unwrap();
    let copies = repository
        .uncosted_copies(workspace_id, &[BLUEPRINT])
        .await
        .unwrap();
    let matches = plan_copy_cost_attribution(&pending, &copies);
    repository
        .attach_copy_costs(workspace_id, &matches, crate::db_now())
        .await
        .unwrap()
}

#[ignore = "requires DATABASE_URL and a PostgreSQL test database"]
#[sqlx::test(migrations = "../../migrations")]
async fn recording_consumes_the_inputs_and_costs_each_copy(pool: PgPool) {
    let (workspace_id, owner_id, repository, ticket) = fixture(&pool).await;
    let input = outcome(2);

    // A preview shows the movement and leaves nothing behind.
    let preview = repository
        .preview_ticket_invention(workspace_id, ticket.id, input.clone())
        .await
        .unwrap();
    assert_eq!(preview.lines.len(), 2);
    assert_eq!(preview.lines[0].type_id, DATACORE);
    assert_eq!(preview.lines[0].current.quantity, 100);
    assert_eq!(preview.lines[0].resulting.quantity, 90);
    assert_eq!(inventory_event_count(&pool).await, 0);
    assert_eq!(recording_count(&pool).await, 0);
    assert!(copy_costs(&pool).await.is_empty());

    let recorded = repository
        .record_ticket_invention(workspace_id, ticket.id, input.clone())
        .await
        .unwrap();
    assert!(recorded.created);
    assert_eq!(
        recorded.recording.kind,
        TicketInventoryRecordingKind::Invention
    );
    assert_eq!(recorded.recording.runs_completed, Some(5));
    assert_eq!(recorded.recording.output_quantity, None);
    // 10 x 1,000 + 5 x 100,000 + 90,000 + 10,000.
    let detail = recorded.recording.invention.clone().unwrap();
    assert_eq!(detail.successful_attempts, 2);
    assert_eq!(detail.decryptor_type_id, Some(DECRYPTOR));
    assert_eq!(detail.total_cost, Money::parse("610000").unwrap());
    assert_eq!(detail.written_off_cost, Money::zero());
    // Five of the ticket's ten attempts.
    assert_eq!(recorded.summary.state, RecordingState::PartiallyRecorded);
    assert_eq!(recorded.summary.requested_quantity, 10);
    assert_eq!(recorded.summary.recorded_quantity, 5);

    // Inputs left inventory at their average; nothing came in.
    let (datacores, datacore_cost, _) = inventory_balance(&pool, workspace_id, owner_id, DATACORE)
        .await
        .unwrap();
    assert_eq!(
        (datacores, datacore_cost.to_string()),
        (90, "90000.0000".to_string())
    );
    let (decryptors, _, _) = inventory_balance(&pool, workspace_id, owner_id, DECRYPTOR)
        .await
        .unwrap();
    assert_eq!(decryptors, 5);
    assert!(inventory_balance(&pool, workspace_id, owner_id, BLUEPRINT)
        .await
        .is_none());
    let kinds: Vec<String> = sqlx::query_scalar("SELECT DISTINCT event_kind FROM inventory_events")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(kinds, vec!["consumption".to_string()]);

    // Two pending costs, half the batch each.
    assert_eq!(
        copy_costs(&pool).await,
        vec![
            (None, "305000.0000".parse().unwrap()),
            (None, "305000.0000".parse().unwrap()),
        ]
    );

    // The same key again posts nothing.
    let replay = repository
        .record_ticket_invention(workspace_id, ticket.id, input)
        .await
        .unwrap();
    assert!(!replay.created);
    assert_eq!(replay.recording.id, recorded.recording.id);
    assert_eq!(inventory_event_count(&pool).await, 2);
    assert_eq!(copy_costs(&pool).await.len(), 2);

    // Recording never moves the ticket.
    let stored = repository
        .get_ticket(workspace_id, ticket.id)
        .await
        .unwrap();
    assert_eq!(stored.status, TicketStatus::Todo);
}

#[ignore = "requires DATABASE_URL and a PostgreSQL test database"]
#[sqlx::test(migrations = "../../migrations")]
async fn a_batch_with_no_copy_is_written_off(pool: PgPool) {
    let (workspace_id, owner_id, repository, ticket) = fixture(&pool).await;

    let recorded = repository
        .record_ticket_invention(workspace_id, ticket.id, outcome(0))
        .await
        .unwrap();

    let detail = recorded.recording.invention.unwrap();
    assert_eq!(detail.total_cost, Money::parse("610000").unwrap());
    assert_eq!(detail.written_off_cost, Money::parse("610000").unwrap());
    assert!(copy_costs(&pool).await.is_empty());
    // The inputs are gone all the same.
    let (datacores, _, _) = inventory_balance(&pool, workspace_id, owner_id, DATACORE)
        .await
        .unwrap();
    assert_eq!(datacores, 90);
}

#[ignore = "requires DATABASE_URL and a PostgreSQL test database"]
#[sqlx::test(migrations = "../../migrations")]
async fn costs_attach_to_synced_copies_and_a_reversal_removes_them(pool: PgPool) {
    let (workspace_id, owner_id, repository, ticket) = fixture(&pool).await;
    let recorded = repository
        .record_ticket_invention(workspace_id, ticket.id, outcome(2))
        .await
        .unwrap();

    // Nothing synced yet: both costs stay pending.
    assert_eq!(attach(&repository, workspace_id).await, 0);

    // One copy shows up; a copy with more runs than invented is not ours.
    seed_copy(&pool, workspace_id, owner_id, 9001, 13).await;
    seed_copy(&pool, workspace_id, owner_id, 9002, 20).await;
    assert_eq!(attach(&repository, workspace_id).await, 1);
    assert_eq!(
        copy_costs(&pool).await,
        vec![
            (Some(9001), "305000.0000".parse().unwrap()),
            (None, "305000.0000".parse().unwrap()),
        ]
    );
    let listed = repository
        .list_ticket_inventory_recordings(ticket.id)
        .await
        .unwrap();
    assert_eq!(listed[0].invention.as_ref().unwrap().copies_attached, 1);
    assert_eq!(listed[0].effects.len(), 2);

    // A costed copy is no longer a candidate; the second arrives later,
    // already used.
    seed_copy(&pool, workspace_id, owner_id, 9003, 8).await;
    assert_eq!(attach(&repository, workspace_id).await, 1);
    assert_eq!(attach(&repository, workspace_id).await, 0);
    let attached: Vec<Option<i64>> = copy_costs(&pool)
        .await
        .into_iter()
        .map(|(item, _)| item)
        .collect();
    assert_eq!(attached, vec![Some(9001), Some(9003)]);

    // Reverting gives the inputs back and removes the costs.
    let reverted = repository
        .revert_ticket_inventory_recording(workspace_id, ticket.id, recorded.recording.id)
        .await
        .unwrap();
    assert_eq!(reverted.summary.state, RecordingState::NotRecorded);
    assert_eq!(reverted.summary.requested_quantity, 10);
    assert!(copy_costs(&pool).await.is_empty());
    let (datacores, datacore_cost, _) = inventory_balance(&pool, workspace_id, owner_id, DATACORE)
        .await
        .unwrap();
    assert_eq!(
        (datacores, datacore_cost.to_string()),
        (100, "100000.0000".to_string())
    );
    // The copies are free for another recording's costs.
    assert_eq!(
        repository
            .uncosted_copies(workspace_id, &[BLUEPRINT])
            .await
            .unwrap()
            .len(),
        3
    );
}

#[ignore = "requires DATABASE_URL and a PostgreSQL test database"]
#[sqlx::test(migrations = "../../migrations")]
async fn an_impossible_outcome_or_short_stock_records_nothing(pool: PgPool) {
    let (workspace_id, owner_id, repository, ticket) = fixture(&pool).await;

    let more_successes_than_attempts = outcome(6);
    assert!(matches!(
        repository
            .record_ticket_invention(workspace_id, ticket.id, more_successes_than_attempts)
            .await,
        Err(OrderError::InvalidInventionOutcome)
    ));
    let mut no_attempts = outcome(0);
    no_attempts.attempts = 0;
    assert!(matches!(
        repository
            .record_ticket_invention(workspace_id, ticket.id, no_attempts)
            .await,
        Err(OrderError::InvalidInventionOutcome)
    ));
    let mut repeated_input = outcome(1);
    repeated_input.inputs[1].type_id = DATACORE;
    assert!(matches!(
        repository
            .record_ticket_invention(workspace_id, ticket.id, repeated_input)
            .await,
        Err(OrderError::InvalidInventionOutcome)
    ));

    // More decryptors than are in stock.
    let mut short = outcome(1);
    short.inputs[1].quantity = 11;
    assert!(matches!(
        repository
            .record_ticket_invention(workspace_id, ticket.id, short)
            .await,
        Err(OrderError::InsufficientInventory)
    ));

    // Only an Invention ticket records an invention outcome.
    let (generic, _) = repository
        .create_ticket(generic_ticket(workspace_id, owner_id, "Move blueprints"))
        .await
        .unwrap();
    assert!(matches!(
        repository
            .record_ticket_invention(workspace_id, generic.id, outcome(1))
            .await,
        Err(OrderError::RecordingRequiresInventionTicket)
    ));

    assert_eq!(recording_count(&pool).await, 0);
    assert_eq!(inventory_event_count(&pool).await, 0);
    assert!(copy_costs(&pool).await.is_empty());
}
