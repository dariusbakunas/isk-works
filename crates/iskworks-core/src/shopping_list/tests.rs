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

fn entry(id: u128, lines: &[(i64, u64, u64)]) -> ShoppingEntry {
    ShoppingEntry {
        id: ShoppingEntryId(Uuid::from_u128(id)),
        kind: ShoppingEntryKind::Fit,
        build_id: None,
        fit_id: None,
        order_id: None,
        label: format!("Entry {id}"),
        quantity: 1,
        added_at: day(20),
        lines: lines
            .iter()
            .map(|&(type_id, quantity, bought)| ShoppingEntryLine {
                type_id,
                quantity,
                bought,
                added_at: day(20),
            })
            .collect(),
    }
}

fn line(type_id: i64, quantity: u64) -> ShoppingLine {
    ShoppingLine { type_id, quantity }
}

fn missing(type_id: i64, quantity: u64, from_stock: u64) -> MissingLine {
    MissingLine {
        type_id,
        quantity,
        from_stock,
    }
}

#[test]
fn what_is_missing_is_the_need_less_stock_and_uses_that_stock_up() {
    let mut pool = PlanningInventory::seed([(MORPHITE, 40)]);

    let first = missing_lines(&[line(MORPHITE, 50), line(TRITANIUM, 1)], 2, &mut pool);
    let second = missing_lines(&[line(MORPHITE, 50)], 2, &mut pool);

    assert_eq!(first, [missing(MORPHITE, 60, 40), missing(TRITANIUM, 2, 0)]);
    assert_eq!(second, [missing(MORPHITE, 100, 0)]);
}

#[test]
fn stock_the_list_or_an_epic_counts_on_is_spoken_for() {
    let facts = RunwayFacts {
        epics: vec![epic(9, OWNER, 2), epic(8, OTHER_OWNER, 1)],
        requirements: vec![
            // 20 are reserved, and it gets 30 of the free ones.
            requirement(9, MORPHITE, 50, 20),
            requirement(8, MORPHITE, 500, 0),
        ],
        pools: vec![
            stock(OWNER, MORPHITE, 100, 20),
            stock(OTHER_OWNER, MORPHITE, 500, 0),
        ],
        ..RunwayFacts::default()
    };
    let left = |claims: &[ShoppingLine], adding| {
        shopping_pool(&facts, OWNER, claims, adding).remaining(MORPHITE)
    };

    assert_eq!(left(&[], None), 50);
    assert_eq!(left(&[line(MORPHITE, 15)], None), 35);
    assert_eq!(left(&[line(MORPHITE, 900)], None), 0);
    assert_eq!(left(&[], Some(OrderId(Uuid::from_u128(9)))), 80);
}

fn leaf(type_id: i64, required: u64, allocated: u64) -> MaterialSource {
    MaterialSource {
        build_id: BuildId(Uuid::from_u128(5)),
        graph_node_id: "root:5".into(),
        type_id,
        type_name: "Type".into(),
        required_quantity: required,
        allocated_quantity: allocated,
        shortage_quantity: required - allocated,
        scope: FulfillmentScope::Missing,
        provisional: false,
        tree_path: Vec::new(),
    }
}

#[test]
fn a_build_remembers_all_the_stock_it_used_also_of_components_it_makes() {
    const COMPONENT: i64 = 11_399_000;
    let before = PlanningInventory::seed([(MORPHITE, 10), (COMPONENT, 3), (TRITANIUM, 9)]);
    let mut after = before.clone();
    after.take(MORPHITE, 10);
    after.take(COMPONENT, 2);

    let lines = build_missing(
        &[leaf(MORPHITE, 40, 10), leaf(MORPHITE, 60, 0)],
        &before,
        &after,
    );

    assert_eq!(lines, [missing(MORPHITE, 90, 10), missing(COMPONENT, 0, 2)]);
}

#[test]
fn an_epic_added_again_adds_only_what_is_new() {
    let facts = RunwayFacts {
        epics: vec![epic(9, OWNER, 2)],
        requirements: vec![requirement(9, MORPHITE, 100, 20)],
        pools: vec![stock(OWNER, MORPHITE, 50, 20)],
        ..RunwayFacts::default()
    };
    let id = OrderId(Uuid::from_u128(9));
    let add = |listed: &[(i64, u64, u64)]| {
        let mut pool = shopping_pool(&facts, OWNER, &[], Some(id));
        epic_missing(&facts, id, &entry(1, listed).lines, &mut pool)
    };

    // 100 less 20 reserved and 30 free.
    assert_eq!(add(&[]), [missing(MORPHITE, 50, 0)]);
    assert_eq!(add(&[(MORPHITE, 35, 35)]), [missing(MORPHITE, 15, 0)]);
    assert_eq!(add(&[(MORPHITE, 50, 0)]), []);
}

#[test]
fn items_add_up_across_entries() {
    let items = shopping_items(&[
        entry(1, &[(MORPHITE, 1_800, 1_800)]),
        // Stock covers the Tritanium.
        entry(2, &[(TRITANIUM, 0, 0), (MORPHITE, 2_400, 0)]),
    ]);

    assert_eq!(items.len(), 1);
    let morphite = &items[0];
    assert_eq!(
        (morphite.type_id, morphite.quantity, morphite.bought),
        (MORPHITE, 4_200, 1_800)
    );
    assert_eq!(morphite.to_buy(), 2_400);
    let sources: Vec<_> = morphite
        .sources
        .iter()
        .map(|source| (source.label.as_str(), source.quantity))
        .collect();
    assert_eq!(sources, [("Entry 1", 1_800), ("Entry 2", 2_400)]);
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
fn a_purchase_counts_from_when_the_item_was_first_added() {
    let mut later = entry(1, &[(MORPHITE, 1, 0)]);
    later.lines[0].added_at = day(22);
    let item = shopping_items(&[later, entry(2, &[(MORPHITE, 1, 0)])]).remove(0);
    let bought = |type_id, transacted_at| ShoppingPurchase {
        observation_id: Uuid::nil(),
        type_id,
        character_name: "Aura".into(),
        quantity: 1,
        unit_price: Money::zero(),
        transacted_at,
    };

    assert!(item.counts(&bought(MORPHITE, day(20))));
    assert!(!item.counts(&bought(MORPHITE, day(19))));
    assert!(!item.counts(&bought(TRITANIUM, day(21))));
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
