use chrono::TimeZone;

use super::*;
use crate::{FulfillmentScope, MarketOrderSide, RunwayEpic, RunwayRequirement, RunwayStockPool};

const OWNER: OwnerId = OwnerId(Uuid::from_u128(1));
const OTHER_OWNER: OwnerId = OwnerId(Uuid::from_u128(2));
const MORPHITE: i64 = 11399;
const TRITANIUM: i64 = 34;

fn epic(id: u128, owner_id: OwnerId, day: u32) -> RunwayEpic {
    RunwayEpic {
        order_id: OrderId(Uuid::from_u128(id)),
        owner_id,
        display_name: format!("Epic {id}"),
        created_at: Utc.with_ymd_and_hms(2026, 12, day, 0, 0, 0).unwrap(),
    }
}

fn requirement(epic: u128, type_id: i64, required: u64, reserved: u64) -> RunwayRequirement {
    RunwayRequirement {
        order_id: OrderId(Uuid::from_u128(epic)),
        type_id,
        required,
        reserved,
        consumed: 0,
        unit_cost: None,
    }
}

fn stock(owner_id: OwnerId, type_id: i64, on_hand: u64, active_reserved: u64) -> RunwayStockPool {
    RunwayStockPool {
        owner_id,
        type_id,
        on_hand,
        active_reserved,
    }
}

fn entry(id: u128, quantity: u64, lines: &[(i64, u64)]) -> ShoppingEntry {
    ShoppingEntry {
        id: ShoppingEntryId(Uuid::from_u128(id)),
        kind: ShoppingEntryKind::Fit,
        build_id: None,
        fit_id: None,
        label: format!("Entry {id}"),
        quantity,
        added_at: Utc.with_ymd_and_hms(2026, 12, 20, 0, 0, 0).unwrap(),
        lines: lines
            .iter()
            .map(|&(type_id, quantity)| ShoppingLine { type_id, quantity })
            .collect(),
    }
}

fn demand(type_id: i64, needed: u64, from_stock: u64) -> ShoppingDemand {
    ShoppingDemand {
        type_id,
        needed,
        from_stock,
        no_build_yet: false,
    }
}

fn source(id: u128, demands: Vec<ShoppingDemand>) -> ShoppingSource {
    ShoppingSource {
        id: ShoppingSourceId::Entry(ShoppingEntryId(Uuid::from_u128(id))),
        label: format!("Entry {id}"),
        demands,
    }
}

#[test]
fn two_entries_never_share_the_same_stock() {
    let mut pool = PlanningInventory::seed([(MORPHITE, 100)]);
    let first = line_demands(&entry(1, 2, &[(MORPHITE, 50)]), &mut pool);
    let second = line_demands(&entry(2, 1, &[(MORPHITE, 100)]), &mut pool);

    assert_eq!(first, [demand(MORPHITE, 100, 100)]);
    assert_eq!(second, [demand(MORPHITE, 100, 0)]);
}

#[test]
fn open_epics_draw_stock_before_entries_and_oldest_first() {
    let facts = RunwayFacts {
        epics: vec![epic(8, OWNER, 9), epic(9, OWNER, 2)],
        requirements: vec![
            requirement(8, MORPHITE, 80, 0),
            requirement(9, MORPHITE, 50, 20),
        ],
        // 20 of the 100 are reserved by Epic 9.
        pools: vec![stock(OWNER, MORPHITE, 100, 20)],
        ..RunwayFacts::default()
    };
    let mut pool = shopping_pool(&facts, OWNER);
    assert_eq!(pool.remaining(MORPHITE), 80);

    let epics = epic_sources(&facts, OWNER, &mut pool);

    // Epic 9 is older: its reservation and 30 free units cover it.
    assert_eq!(
        epics[0].id,
        ShoppingSourceId::Epic(OrderId(Uuid::from_u128(9)))
    );
    assert_eq!(epics[0].label, "Epic 9");
    assert_eq!(epics[0].demands, [demand(MORPHITE, 50, 50)]);
    assert_eq!(epics[0].short_items(), 0);
    assert_eq!(epics[1].demands, [demand(MORPHITE, 80, 50)]);
    assert_eq!(epics[1].short_items(), 1);
    assert_eq!(pool.remaining(MORPHITE), 0);
}

#[test]
fn what_epics_leave_goes_to_entries() {
    let facts = RunwayFacts {
        epics: vec![epic(9, OWNER, 2)],
        requirements: vec![requirement(9, MORPHITE, 60, 0)],
        pools: vec![stock(OWNER, MORPHITE, 100, 0)],
        ..RunwayFacts::default()
    };
    let mut pool = shopping_pool(&facts, OWNER);
    let _ = epic_sources(&facts, OWNER, &mut pool);

    let demands = line_demands(&entry(1, 1, &[(MORPHITE, 50)]), &mut pool);

    assert_eq!(demands, [demand(MORPHITE, 50, 40)]);
}

#[test]
fn another_owners_stock_and_epics_are_left_out() {
    let facts = RunwayFacts {
        epics: vec![epic(8, OTHER_OWNER, 1)],
        requirements: vec![requirement(8, MORPHITE, 80, 0)],
        pools: vec![
            stock(OWNER, MORPHITE, 10, 0),
            stock(OTHER_OWNER, MORPHITE, 500, 0),
        ],
        ..RunwayFacts::default()
    };
    let mut pool = shopping_pool(&facts, OWNER);

    assert_eq!(epic_sources(&facts, OWNER, &mut pool), []);
    assert_eq!(pool.remaining(MORPHITE), 10);
}

fn leaf(type_id: i64, required: u64, allocated: u64, provisional: bool) -> MaterialSource {
    MaterialSource {
        build_id: BuildId(Uuid::from_u128(5)),
        graph_node_id: "root:5".into(),
        type_id,
        type_name: "Type".into(),
        required_quantity: required,
        allocated_quantity: allocated,
        shortage_quantity: required - allocated,
        scope: FulfillmentScope::Missing,
        provisional,
        tree_path: Vec::new(),
    }
}

#[test]
fn a_builds_leaves_add_up_by_type() {
    let demands = build_demands(&[
        leaf(MORPHITE, 40, 10, false),
        leaf(TRITANIUM, 5, 5, false),
        leaf(MORPHITE, 60, 0, true),
    ]);

    assert_eq!(
        demands,
        [
            demand(TRITANIUM, 5, 5),
            ShoppingDemand {
                no_build_yet: true,
                ..demand(MORPHITE, 100, 10)
            },
        ]
    );
}

#[test]
fn items_add_up_across_sources() {
    let items = shopping_items(&[
        source(1, vec![demand(MORPHITE, 1_800, 1_150)]),
        source(
            2,
            vec![demand(TRITANIUM, 10, 10), demand(MORPHITE, 2_400, 0)],
        ),
    ]);

    assert_eq!(items.len(), 2);
    assert_eq!((items[0].type_id, items[0].to_buy), (TRITANIUM, 0));
    let morphite = &items[1];
    assert_eq!(
        (morphite.needed, morphite.from_stock, morphite.to_buy),
        (4_200, 1_150, 3_050)
    );
    let labels: Vec<_> = morphite.sources.iter().map(|s| s.label.as_str()).collect();
    assert_eq!(labels, ["Entry 1", "Entry 2"]);
}

fn sell(price: &str, volume: u64) -> MarketOrderView {
    MarketOrderView {
        observation_id: None,
        import_batch_id: None,
        imported_file_id: None,
        order_id: 1,
        type_id: MORPHITE,
        type_name: "Morphite".into(),
        side: MarketOrderSide::Sell,
        price: Money::parse(price).unwrap(),
        remaining_volume: volume,
        entered_volume: volume,
        minimum_volume: 1,
        order_range: 32767,
        issued_at: Utc::now(),
        duration_days: 90,
        observed_at: Utc::now(),
        revalidated_at: None,
        location_id: 1,
        solar_system_id: 2,
        region_id: 3,
        jumps: 0,
    }
}

#[test]
fn an_estimate_walks_the_sell_orders() {
    let orders = [sell("10", 5), sell("20", 100)];

    let estimate = shopping_estimate(&orders, 8).unwrap().unwrap();

    // 5 at 10, then 3 at 20.
    assert_eq!(estimate.cost.0, "110".parse().unwrap());
    assert!(!estimate.partial);
}

#[test]
fn an_estimate_says_when_too_little_is_for_sale() {
    let estimate = shopping_estimate(&[sell("10", 5)], 8).unwrap().unwrap();

    assert_eq!(estimate.cost.0, "50".parse().unwrap());
    assert!(estimate.partial);
    assert_eq!(shopping_estimate(&[], 8).unwrap(), None);
    assert_eq!(shopping_estimate(&[sell("10", 5)], 0).unwrap(), None);
}

#[test]
fn a_new_entry_is_trimmed_and_checked() {
    let new = |label: &str, quantity, lines: &[(i64, u64)]| NewShoppingEntry {
        label: label.into(),
        quantity,
        lines: entry(1, 1, lines).lines,
    };

    let valid = new("  Harpy  ", 2, &[(35, 1), (34, 2), (35, 3)])
        .validated()
        .unwrap();
    assert_eq!(valid.label, "Harpy");
    assert_eq!(valid.lines, entry(1, 1, &[(34, 2), (35, 4)]).lines);

    let too_many = SHOPPING_QUANTITY_MAX + 1;
    for invalid in [
        new(" ", 1, &[(34, 1)]),
        new(&"x".repeat(SHOPPING_LABEL_MAX + 1), 1, &[(34, 1)]),
        new("Harpy", 0, &[(34, 1)]),
        new("Harpy", too_many, &[(34, 1)]),
        new("Harpy", 1, &[]),
        new("Harpy", 1, &[(34, 0)]),
        new("Harpy", 1, &[(0, 1)]),
        new("Harpy", 1, &[(34, SHOPPING_QUANTITY_MAX), (34, 1)]),
    ] {
        assert!(matches!(
            invalid.validated(),
            Err(StoreError::Validation(_))
        ));
    }
}
