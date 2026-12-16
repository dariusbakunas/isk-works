//! Fixtures follow the Contracts prototype's mock rows (spec §6 notes).

use super::*;
use crate::contracts::{ContractAvailability, ContractRow};
use crate::ConnectedCharacterId;

const M: i64 = 1_000_000;

fn isk(millions: &str) -> Decimal {
    millions.parse::<Decimal>().unwrap() * Decimal::from(M)
}

fn at(text: &str) -> DateTime<Utc> {
    text.parse().unwrap()
}

const ISHTAR: i64 = 12_005;
const HAMMERHEAD_BPC: i64 = 2_184;
const AGENCY_DOSE: i64 = 46_000;
const VEXOR_NAVY: i64 = 17_843;
const DRONE_NAV: i64 = 23_000;
const VEXOR: i64 = 626;
const ISHTAR_BLUEPRINT: i64 = 12_006;

/// The twelve fitting lines: `(type, quantity, value M, cost M)`.
const FITTING: [(i64, i64, i64, i64); 12] = [
    (101, 2, 18, 15),
    (102, 1, 12, 10),
    (103, 4, 10, 8),
    (104, 2, 8, 7),
    (105, 2, 7, 6),
    (106, 1, 6, 5),
    (107, 2, 5, 4),
    (108, 5, 4, 3),
    (109, 5, 4, 3),
    (110, 5, 3, 3),
    (111, 5, 3, 2),
    (112, 150, 3, 3),
];

fn line(record_id: i64, type_id: i64, quantity: i64) -> ContractItem {
    ContractItem {
        record_id,
        type_id,
        quantity,
        raw_quantity: None,
        is_singleton: false,
        is_included: true,
    }
}

fn asked(record_id: i64, type_id: i64, quantity: i64) -> ContractItem {
    ContractItem {
        is_included: false,
        ..line(record_id, type_id, quantity)
    }
}

fn bpc(record_id: i64, type_id: i64) -> ContractItem {
    ContractItem {
        raw_quantity: Some(-2),
        is_singleton: true,
        ..line(record_id, type_id, 1)
    }
}

/// Unit prices and costs for every fixture type that has one.
fn market() -> (HashMap<i64, Decimal>, HashMap<i64, Decimal>) {
    let mut prices = HashMap::from([
        (ISHTAR, isk("278")),
        (VEXOR_NAVY, isk("47.9")),
        (VEXOR, isk("12")),
    ]);
    let mut costs = HashMap::from([(ISHTAR, isk("231")), (VEXOR_NAVY, isk("37.1"))]);
    for (type_id, quantity, value, cost) in FITTING {
        prices.insert(type_id, Decimal::from(value * M) / Decimal::from(quantity));
        costs.insert(type_id, Decimal::from(cost * M) / Decimal::from(quantity));
    }
    (prices, costs)
}

fn fitted_ishtar(with_dose: bool) -> Vec<ContractItem> {
    let mut items = vec![line(1, ISHTAR, 1)];
    for (index, (type_id, quantity, _, _)) in (2..).zip(FITTING) {
        items.push(line(index, type_id, quantity));
    }
    items.push(bpc(20, HAMMERHEAD_BPC));
    if with_dose {
        items.push(line(21, AGENCY_DOSE, 1));
    }
    items
}

fn contract(contract_type: ContractType) -> CharacterContract {
    CharacterContract {
        contract_id: 803_065_142,
        contract_type,
        status: ContractStatus::Outstanding,
        availability: ContractAvailability::Public,
        for_corporation: false,
        title: None,
        issuer_id: 1,
        issuer_corporation_id: 2,
        assignee_id: None,
        acceptor_id: None,
        date_issued: at("2026-12-14T00:00:00Z"),
        date_expired: at("2026-12-28T00:00:00Z"),
        date_accepted: None,
        date_completed: None,
        days_to_complete: None,
        start_location_id: None,
        end_location_id: None,
        price: None,
        buyout: None,
        reward: None,
        collateral: None,
        volume: None,
    }
}

fn exchange(price: &str) -> CharacterContract {
    CharacterContract {
        price: Some(isk(price)),
        ..contract(ContractType::ItemExchange)
    }
}

#[test]
fn the_fitted_ishtar_is_worth_361m_against_a_300m_basis() {
    let (prices, costs) = market();
    let no_blueprints = HashSet::new();
    let items = fitted_ishtar(true);
    assert_eq!(items.len(), 15, "Ishtar + 14 more");

    let value = contract_value(&items, &prices, &no_blueprints).unwrap();
    assert_eq!(value.value, isk("361"));
    assert_eq!(value.unpriced_types, 1);
    assert_eq!(value.unvalued_blueprints, 1);
    assert!(value.is_partial());
    // The dose has no cost basis, so neither has the contract.
    assert_eq!(cost_basis(&items, &costs, &no_blueprints), None);

    let items = fitted_ishtar(false);
    let basis = cost_basis(&items, &costs, &no_blueprints);
    assert_eq!(basis, Some(isk("300")));
    let value = contract_value(&items, &prices, &no_blueprints).unwrap();
    let figures = sale_figures(&exchange("342"), Some(&value), basis, None).unwrap();
    assert_eq!(figures.margin, Some(isk("42")));
    assert!(!figures.swap);
    assert_eq!(
        figures.vs_value.unwrap().round_dp(4),
        "-0.0526".parse::<Decimal>().unwrap()
    );
}

#[test]
fn the_cruiser_swap_has_value_but_no_margin() {
    let (prices, costs) = market();
    let no_blueprints = HashSet::new();
    let items = vec![
        line(1, VEXOR_NAVY, 1),
        line(2, DRONE_NAV, 1),
        asked(3, VEXOR, 1),
    ];
    let value = contract_value(&items, &prices, &no_blueprints).unwrap();
    assert_eq!(value.offered, isk("47.9"));
    assert_eq!(value.asked, isk("12"));
    assert_eq!(value.value, isk("35.9"));
    assert!(value.asks_for_items);
    let figures = sale_figures(
        &exchange("35"),
        Some(&value),
        cost_basis(&items[..1], &costs, &no_blueprints),
        None,
    )
    .unwrap();
    assert!(figures.swap);
    assert_eq!(figures.margin, None);
    assert!(figures.vs_value.is_some());
}

#[test]
fn a_blueprint_copy_is_not_valued_and_makes_the_row_partial() {
    let (mut prices, costs) = market();
    // Even a blueprint type with a market price stays unvalued.
    prices.insert(ISHTAR_BLUEPRINT, isk("500"));
    let items = vec![bpc(1, ISHTAR_BLUEPRINT)];
    let value = contract_value(&items, &prices, &HashSet::new()).unwrap();
    assert_eq!(value.value, Decimal::ZERO);
    assert_eq!(value.unvalued_blueprints, 1);
    assert!(value.is_partial());
    assert_eq!(cost_basis(&items, &costs, &HashSet::new()), None);
    // A blueprint original, known by its type.
    let original = vec![line(1, ISHTAR_BLUEPRINT, 1)];
    let blueprints = HashSet::from([ISHTAR_BLUEPRINT]);
    let value = contract_value(&original, &prices, &blueprints).unwrap();
    assert_eq!(value.unvalued_blueprints, 1);
    assert_eq!(value.value, Decimal::ZERO);
}

#[test]
fn an_auction_without_bids_sells_at_its_starting_price() {
    let (prices, costs) = market();
    let items = vec![line(1, VEXOR_NAVY, 1)];
    let auction = CharacterContract {
        price: Some(isk("39")),
        buyout: Some(isk("55")),
        ..contract(ContractType::Auction)
    };
    let value = contract_value(&items, &prices, &HashSet::new());
    let basis = cost_basis(&items, &costs, &HashSet::new());
    let figures = sale_figures(&auction, value.as_ref(), basis, None).unwrap();
    assert_eq!(figures.margin, Some(isk("1.9")));
    assert_eq!(figures.margin_at_buyout, Some(isk("17.9")));
    let with_bid = sale_figures(&auction, value.as_ref(), basis, Some(isk("44"))).unwrap();
    assert_eq!(with_bid.margin, Some(isk("6.9")));
    assert_eq!(listing_price(&auction, None), Some(isk("55")));
    let no_buyout = CharacterContract {
        buyout: None,
        ..auction
    };
    assert_eq!(listing_price(&no_buyout, Some(isk("44"))), Some(isk("44")));
    assert_eq!(listing_price(&no_buyout, None), Some(isk("39")));
}

#[test]
fn the_overdue_haul_pays_0_72m_a_jump_via_low_sec() {
    let haul = CharacterContract {
        status: ContractStatus::InProgress,
        reward: Some(isk("6.5")),
        collateral: Some(isk("450")),
        volume: Some(Decimal::from(8_900)),
        date_accepted: Some(at("2026-12-14T11:09:00Z")),
        days_to_complete: Some(2),
        ..contract(ContractType::Courier)
    };
    let systems: Vec<i64> = (1..=10).collect();
    let route = Route {
        jumps: 9,
        systems: systems.clone(),
    };
    let security: HashMap<i64, Decimal> = systems
        .iter()
        .map(|system| {
            let sec = if *system == 5 { "0.4" } else { "0.9" };
            (*system, sec.parse().unwrap())
        })
        .collect();
    let figures = courier_figures(&haul, Some(&route), &security).unwrap();
    assert_eq!(figures.jumps, Some(9));
    assert_eq!(
        figures.reward_per_jump.unwrap().round_dp(0),
        Decimal::from(722_222)
    );
    assert_eq!(figures.via_low_sec, Some(true));
    assert_eq!(figures.collateral, Some(isk("450")));
    assert_eq!(figures.deadline, Some(at("2026-12-16T11:09:00Z")));
    assert!(courier_figures(&exchange("1"), Some(&route), &security).is_none());
    let same_station = Route {
        jumps: 0,
        systems: vec![1],
    };
    assert_eq!(
        courier_figures(&haul, Some(&same_station), &security)
            .unwrap()
            .reward_per_jump,
        None
    );
}

fn row(section: ContractSection, contract: CharacterContract) -> ContractRow {
    let issuer = crate::contracts::WorkspaceRole {
        connection_id: ConnectedCharacterId(uuid::Uuid::from_u128(1)),
        eve_character_id: 1,
        role: ContractRole::Issuer,
    };
    ContractRow {
        roles: match section {
            ContractSection::Issued | ContractSection::BetweenMyCharacters => vec![issuer],
            _ => Vec::new(),
        },
        seen_by: Vec::new(),
        status_changed_at: None,
        items_fetched: true,
        section,
        contract,
    }
}

#[test]
fn issued_totals_skip_couriers_and_bracket_expired_listings() {
    let listed = row(ContractSection::Issued, exchange("1070"));
    let expired = row(ContractSection::Issued, exchange("1840"));
    let courier = row(
        ContractSection::Issued,
        CharacterContract {
            reward: Some(isk("18")),
            collateral: Some(isk("512")),
            ..contract(ContractType::Courier)
        },
    );
    let assigned = row(ContractSection::AssignedToMe, exchange("410"));
    let hauling = row(
        ContractSection::Hauling,
        CharacterContract {
            status: ContractStatus::InProgress,
            collateral: Some(isk("300")),
            date_accepted: Some(at("2026-12-15T00:00:00Z")),
            days_to_complete: Some(3),
            ..contract(ContractType::Courier)
        },
    );
    let entries = [
        TotalsRow {
            row: &listed,
            derived: None,
            top_bid: None,
            item_value: Some(isk("1100")),
        },
        TotalsRow {
            row: &expired,
            derived: Some(DerivedState::Expired),
            top_bid: None,
            item_value: Some(isk("1790")),
        },
        TotalsRow {
            row: &courier,
            derived: None,
            top_bid: None,
            item_value: None,
        },
        TotalsRow {
            row: &assigned,
            derived: None,
            top_bid: None,
            item_value: None,
        },
        TotalsRow {
            row: &hauling,
            derived: None,
            top_bid: None,
            item_value: None,
        },
    ];

    let totals = section_totals(&entries);
    let issued = &totals[0];
    assert_eq!(issued.section, ContractSection::Issued);
    assert_eq!(issued.count, 3);
    assert_eq!(issued.total, isk("2910"));
    assert_eq!(issued.expired, isk("1840"));
    assert_eq!(totals[1].total, isk("410"));
    assert_eq!(totals[2].total, isk("300"));

    let summary = contracts_summary(&entries);
    assert_eq!(summary.listed_count, 1);
    assert_eq!(summary.listed_value, isk("1070"));
    assert_eq!(summary.expired_count, 1);
    assert_eq!(summary.expired_item_value, isk("1790"));
    assert_eq!(summary.assigned_to_me, 1);
    assert_eq!(summary.hauling_count, 1);
    assert_eq!(summary.collateral_at_risk, isk("300"));
    assert_eq!(summary.next_deadline, Some(at("2026-12-18T00:00:00Z")));
}

#[test]
fn a_history_month_sums_finished_contracts_only() {
    let finished = row(
        ContractSection::History,
        CharacterContract {
            status: ContractStatus::Finished,
            date_completed: Some(at("2026-12-03T10:00:00Z")),
            ..exchange("265")
        },
    );
    let cancelled = ContractRow {
        status_changed_at: Some(at("2026-12-05T10:00:00Z")),
        ..row(
            ContractSection::History,
            CharacterContract {
                status: ContractStatus::Deleted,
                ..exchange("29")
            },
        )
    };
    let november = row(
        ContractSection::History,
        CharacterContract {
            status: ContractStatus::Finished,
            date_completed: Some(at("2026-11-28T10:00:00Z")),
            ..exchange("12")
        },
    );
    let entry = |row| TotalsRow {
        row,
        derived: None,
        top_bid: None,
        item_value: None,
    };
    let months = history_months(&[entry(&finished), entry(&cancelled), entry(&november)]);
    assert_eq!(months.len(), 2);
    assert_eq!((months[0].year, months[0].month), (2026, 12));
    assert_eq!(months[0].count, 2);
    assert_eq!(months[0].finished_total, isk("265"));
    assert_eq!(months[1].finished_total, isk("12"));
    assert_eq!(ended_at(&cancelled), Some(at("2026-12-05T10:00:00Z")));
}
