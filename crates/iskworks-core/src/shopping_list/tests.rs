use std::collections::HashMap;

use chrono::TimeZone;

use super::*;
use crate::market_orders::{BookOrder, CharacterMarketOrder, OrderRange};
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
        created_at: self::day(day),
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

fn day(day: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, day, 0, 0, 0).unwrap()
}

fn entry(id: u128, quantity: u64, lines: &[(i64, u64)]) -> ShoppingEntry {
    ShoppingEntry {
        id: ShoppingEntryId(Uuid::from_u128(id)),
        kind: ShoppingEntryKind::Fit,
        build_id: None,
        fit_id: None,
        label: format!("Entry {id}"),
        quantity,
        added_at: day(20),
        lines: lines
            .iter()
            .map(|&(type_id, quantity)| ShoppingEntryLine {
                type_id,
                quantity,
                added_at: day(20),
            })
            .collect(),
    }
}

fn demand(type_id: i64, needed: u64, from_stock: u64) -> ShoppingDemand {
    ShoppingDemand {
        type_id,
        needed,
        from_stock,
        no_build_yet: false,
        since: day(20),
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
    let first = line_demands(&entry(1, 2, &[(MORPHITE, 50)]), &[], &mut pool);
    let second = line_demands(&entry(2, 1, &[(MORPHITE, 100)]), &[], &mut pool);

    assert_eq!(first, [demand(MORPHITE, 100, 100)]);
    assert_eq!(second, [demand(MORPHITE, 100, 0)]);
}

#[test]
fn loose_items_come_on_top_of_stock_except_what_was_bought_for_them() {
    let bought = |quantity, on| ShoppingPurchase {
        observation_id: Uuid::nil(),
        type_id: MORPHITE,
        character_name: "Aura".into(),
        quantity,
        unit_price: Money::zero(),
        transacted_at: day(on),
    };
    let items = ShoppingEntry {
        kind: ShoppingEntryKind::Items,
        ..entry(1, 1, &[(MORPHITE, 100)])
    };
    let from_stock = |held, recorded: &[ShoppingPurchase]| {
        let mut pool = PlanningInventory::seed([(MORPHITE, held)]);
        let demands = line_demands(&items, recorded, &mut pool);
        (demands[0].from_stock, pool.remaining(MORPHITE))
    };

    assert_eq!(from_stock(500, &[]), (0, 500));
    // The items were added on day 20.
    assert_eq!(from_stock(500, &[bought(70, 19)]), (0, 500));
    assert_eq!(
        from_stock(500, &[bought(40, 20), bought(30, 21)]),
        (70, 430)
    );
    assert_eq!(from_stock(500, &[bought(300, 21)]), (100, 400));
    // Already used up by something else.
    assert_eq!(from_stock(10, &[bought(300, 21)]), (10, 0));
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
    let from = |demand, since| ShoppingDemand { since, ..demand };
    assert_eq!(epics[0].demands, [from(demand(MORPHITE, 50, 50), day(2))]);
    assert_eq!(epics[0].short_items(), 0);
    assert_eq!(epics[1].demands, [from(demand(MORPHITE, 80, 50), day(9))]);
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

    let demands = line_demands(&entry(1, 1, &[(MORPHITE, 50)]), &[], &mut pool);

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
    let demands = build_demands(
        &[
            leaf(MORPHITE, 40, 10, false),
            leaf(TRITANIUM, 5, 5, false),
            leaf(MORPHITE, 60, 0, true),
        ],
        day(20),
    );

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
        lines: lines
            .iter()
            .map(|&(type_id, quantity)| ShoppingLine { type_id, quantity })
            .collect(),
    };

    let valid = new("  Harpy  ", 2, &[(35, 1), (34, 2), (35, 3)])
        .validated()
        .unwrap();
    assert_eq!(valid.label, "Harpy");
    assert_eq!(valid.lines, new("", 1, &[(34, 2), (35, 4)]).lines);

    let too_many = SHOPPING_QUANTITY_MAX + 1;
    for invalid in [
        new(" ", 1, &[(34, 1)]),
        new(&"x".repeat(SHOPPING_LABEL_MAX + 1), 1, &[(34, 1)]),
        new("Harpy", 0, &[(34, 1)]),
        new("Harpy", too_many, &[(34, 1)]),
        new("Harpy", 1, &[]),
        new("Harpy", 1, &[(34, 0)]),
        new("Harpy", 1, &[(0, 1)]),
        new("Harpy", 1, &[(34, SHOPPING_LINE_MAX), (34, 1)]),
    ] {
        assert!(matches!(
            invalid.validated(),
            Err(StoreError::Validation(_))
        ));
    }
}

#[test]
fn what_is_bought_and_on_order_covers_no_more_than_is_missing() {
    let covered = |bought, on_order| {
        let mut item = shopping_items(&[source(1, vec![demand(MORPHITE, 100, 40)])]).remove(0);
        item.cover(bought, on_order);
        assert_eq!(
            item.needed,
            item.from_stock + item.bought + item.on_order + item.to_buy
        );
        (item.bought, item.on_order, item.to_buy)
    };

    assert_eq!(covered(0, 0), (0, 0, 60));
    assert_eq!(covered(10, 20), (10, 20, 30));
    assert_eq!(covered(10, 500), (10, 50, 0));
    assert_eq!(covered(500, 500), (60, 0, 0));
}

#[test]
fn a_purchase_counts_from_when_the_first_source_needed_it() {
    let since = |demand, since| ShoppingDemand { since, ..demand };
    let item = shopping_items(&[
        source(1, vec![since(demand(MORPHITE, 1, 0), day(12))]),
        source(2, vec![since(demand(MORPHITE, 1, 0), day(10))]),
    ])
    .remove(0);
    let bought = |type_id, transacted_at| ShoppingPurchase {
        observation_id: Uuid::nil(),
        type_id,
        character_name: "Aura".into(),
        quantity: 1,
        unit_price: Money::zero(),
        transacted_at,
    };

    assert!(item.counts(&bought(MORPHITE, day(10))));
    assert!(!item.counts(&bought(MORPHITE, day(9))));
    assert!(!item.counts(&bought(TRITANIUM, day(11))));
}

const JITA_4_4: i64 = 60_003_760;
const JITA: i64 = 30_000_142;
const PERIMETER: i64 = 30_000_144;

fn buy(order_id: i64, price: &str, issued: u32) -> BookOrder {
    BookOrder {
        order_id,
        side: MarketOrderSide::Buy,
        price: price.parse().unwrap(),
        volume_remain: 10,
        range: OrderRange::Station,
        location_id: JITA_4_4,
        solar_system_id: JITA,
        issued_at: day(issued),
    }
}

fn own(order_id: i64, price: &str, issued: u32) -> CharacterMarketOrder {
    CharacterMarketOrder {
        order_id,
        type_id: MORPHITE,
        region_id: 10_000_002,
        location_id: JITA_4_4,
        side: MarketOrderSide::Buy,
        is_corporation: false,
        price: price.parse().unwrap(),
        volume_total: 10,
        volume_remain: 10,
        min_volume: 1,
        range: OrderRange::Station,
        issued_at: day(issued),
        duration_days: 90,
        escrow: None,
    }
}

/// The suggested price and whether an own order leads, at Jita 4-4.
fn price_at_jita(book: &[BookOrder], own: &[CharacterMarketOrder]) -> (Option<String>, bool) {
    let at = BuyLocation {
        location_id: JITA_4_4,
        solar_system_id: Some(JITA),
        jump_distances: Some(HashMap::from([(JITA, 0), (PERIMETER, 1)])),
    };
    let price = shopping_buy_price(book, &own.iter().collect::<Vec<_>>(), &at);
    (
        price.suggested.map(|money| money.0.normalize().to_string()),
        price.own_order_leads,
    )
}

#[test]
fn the_suggested_price_is_one_step_above_the_best_buy_order_that_reaches() {
    let perimeter = |range| BookOrder {
        range,
        location_id: 1,
        solar_system_id: PERIMETER,
        ..buy(2, "48900", 1)
    };
    let sell = BookOrder {
        side: MarketOrderSide::Sell,
        ..buy(3, "50000", 1)
    };

    let short = [buy(1, "48500", 1), perimeter(OrderRange::Station), sell];
    assert_eq!(price_at_jita(&short, &[]), (Some("48510".into()), false));
    let far = [buy(1, "48500", 1), perimeter(OrderRange::Jumps(1))];
    assert_eq!(price_at_jita(&far, &[]), (Some("48910".into()), false));
    assert_eq!(price_at_jita(&[], &[]), (None, false));
}

#[test]
fn own_orders_never_compete_and_can_already_lead() {
    let rival = buy(1, "48500", 5);
    // Repriced in game since the last character sync.
    let book = [rival.clone(), buy(2, "48600", 6)];
    assert_eq!(price_at_jita(&book, &[own(2, "48000", 1)]), (None, true));
    // Not in the book yet.
    let book = std::slice::from_ref(&rival);
    assert_eq!(price_at_jita(book, &[own(2, "48600", 6)]), (None, true));
    assert_eq!(
        price_at_jita(book, &[own(2, "48000", 6)]),
        (Some("48510".into()), false)
    );
    // At the same price the older order is served first.
    assert_eq!(price_at_jita(book, &[own(2, "48500", 4)]), (None, true));
    assert_eq!(
        price_at_jita(book, &[own(2, "48500", 6)]),
        (Some("48510".into()), false)
    );
    assert_eq!(price_at_jita(&[], &[own(2, "1", 1)]), (None, true));
}
