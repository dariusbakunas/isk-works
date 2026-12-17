use chrono::Duration;
use iskworks_core::public_contract::{ItemsState, StoredPublicContract};
use uuid::Uuid;

use super::*;
use crate::public_contracts::search::tests::{
    contract, d, harness, harness_with, now, BidsTransport, FakeContracts, FakeMarket, FORGE,
    ISHTAR, ISHTAR_BLUEPRINT, JITA_4_4,
};

const PLEX: i64 = 44_992;
const TRITANIUM: i64 = 34;
const SCOPE: MarketScope = MarketScope {
    region_id: FORGE,
    location_id: Some(JITA_4_4),
};

fn workspace() -> WorkspaceId {
    WorkspaceId(Uuid::from_u128(1))
}

fn stored(contract_type: ContractType) -> StoredPublicContract {
    StoredPublicContract {
        contract: iskworks_core::public_contract::PublicContract {
            contract_type,
            ..contract(1)
        },
        start_system_id: None,
        items_state: ItemsState::Fetched,
        gone_at: None,
    }
}

fn item(record_id: i64, type_id: i64, quantity: i64, is_included: bool) -> PublicContractItem {
    PublicContractItem {
        record_id,
        type_id,
        quantity,
        is_included,
        blueprint: None,
    }
}

fn bid(bid_id: i64, amount: &str) -> PublicContractBidObservation {
    PublicContractBidObservation {
        bid_id,
        amount: d(amount),
        date_bid: now() - Duration::minutes(bid_id),
    }
}

#[tokio::test]
async fn offered_and_wanted_lines_are_split_and_priced_both_ways() {
    let copy = PublicContractItem {
        blueprint: Some(ItemBlueprint {
            copy: true,
            material_efficiency: 10,
            time_efficiency: 20,
            runs: Some(5),
        }),
        ..item(3, ISHTAR_BLUEPRINT, 1, true)
    };
    let harness = harness_with(
        FakeContracts {
            stored: HashMap::from([(1, stored(ContractType::ItemExchange))]),
            items: HashMap::from([(
                1,
                vec![
                    item(1, ISHTAR, 2, true),
                    item(2, PLEX, 100, false),
                    copy,
                    item(4, TRITANIUM, 1000, true),
                ],
            )]),
            averages: HashMap::from([(ISHTAR, d("250000000")), (PLEX, d("4000000"))]),
            ..FakeContracts::default()
        },
        FakeMarket {
            sells: HashMap::from([(ISHTAR, d("278000000")), (TRITANIUM, d("4.5"))]),
            ..FakeMarket::default()
        },
        BidsTransport::default(),
    );

    let detail = harness
        .service
        .detail(workspace(), SCOPE, 1, now())
        .await
        .unwrap();

    assert_eq!(
        detail
            .offered_items
            .iter()
            .map(|l| l.record_id)
            .collect::<Vec<_>>(),
        [1, 3, 4]
    );
    assert_eq!(
        detail
            .wanted_items
            .iter()
            .map(|l| l.record_id)
            .collect::<Vec<_>>(),
        [2]
    );
    let ishtar = &detail.offered_items[0];
    assert_eq!(ishtar.line_average, Some(d("500000000")));
    assert_eq!(ishtar.line_lowest_sell, Some(d("556000000")));
    assert_eq!(detail.offered_items[2].lowest_sell, Some(d("4.5")));
    assert_eq!(detail.offered_items[2].average_price, None);
    assert_eq!(detail.offered_items[1].lowest_sell, None);
    // A BPC is offered: no estimate, as in search.
    assert_eq!(detail.row.estimated_value, None);
    assert!(detail.row.asks_for_items);
    assert_eq!(detail.row.unpriced_type_ids, [TRITANIUM, ISHTAR_BLUEPRINT]);
    // Demand only for the contract's market types, never the blueprint.
    assert_eq!(
        *harness.market.public_demand.lock().unwrap(),
        [vec![TRITANIUM, ISHTAR, PLEX]]
    );
    assert_eq!(detail.bids, None);
    assert!(harness.transport.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn detail_json_keeps_the_summary_apart_from_the_item_lists() {
    let harness = harness_with(
        FakeContracts {
            stored: HashMap::from([(1, stored(ContractType::ItemExchange))]),
            items: HashMap::from([(1, vec![item(1, ISHTAR, 1, true)])]),
            ..FakeContracts::default()
        },
        FakeMarket::default(),
        BidsTransport::default(),
    );

    let detail = harness
        .service
        .detail(workspace(), SCOPE, 1, now())
        .await
        .unwrap();
    let json = serde_json::to_string(&detail).unwrap();

    assert_eq!(json.matches("\"offered\":").count(), 1, "{json}");
    let value: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(value["offered"]["typeId"], ISHTAR);
    assert_eq!(value["offeredItems"][0]["recordId"], 1);
    assert_eq!(value["wantedItems"], serde_json::json!([]));
}

#[tokio::test]
async fn the_value_matches_the_search_rules() {
    let harness = harness(FakeContracts {
        stored: HashMap::from([(1, stored(ContractType::ItemExchange))]),
        items: HashMap::from([(1, vec![item(1, ISHTAR, 1, true), item(2, PLEX, 10, false)])]),
        averages: HashMap::from([(ISHTAR, d("250000000")), (PLEX, d("5000000"))]),
        ..FakeContracts::default()
    });

    let detail = harness
        .service
        .detail(workspace(), SCOPE, 1, now())
        .await
        .unwrap();

    // 250M − 10 × 5M.
    assert_eq!(detail.row.estimated_value, Some(d("200000000")));
    assert_eq!(detail.row.vs_market, Some(d("0.5")));
}

#[tokio::test]
async fn auction_bids_are_read_live_then_cached_for_five_minutes() {
    let harness = harness_with(
        FakeContracts {
            stored: HashMap::from([(1, stored(ContractType::Auction))]),
            items: HashMap::from([(1, vec![item(1, ISHTAR, 1, true)])]),
            ..FakeContracts::default()
        },
        FakeMarket::default(),
        BidsTransport {
            bids: vec![bid(1, "100"), bid(2, "300"), bid(3, "200")],
            ..BidsTransport::default()
        },
    );
    let detail = |at| harness.service.detail(workspace(), SCOPE, 1, at);

    let first = detail(now()).await.unwrap();
    detail(now() + Duration::seconds(299)).await.unwrap();
    assert_eq!(*harness.transport.calls.lock().unwrap(), [1]);
    detail(now() + Duration::seconds(301)).await.unwrap();
    assert_eq!(*harness.transport.calls.lock().unwrap(), [1, 1]);

    let amounts: Vec<Decimal> = first.bids.unwrap().iter().map(|bid| bid.amount).collect();
    assert_eq!(amounts, [d("300"), d("200"), d("100")]);
}

#[tokio::test]
async fn an_unknown_or_pruned_contract_is_not_found_but_a_gone_one_reads() {
    let gone = StoredPublicContract {
        gone_at: Some(now() - Duration::hours(1)),
        ..stored(ContractType::ItemExchange)
    };
    let harness = harness(FakeContracts {
        stored: HashMap::from([(1, gone)]),
        ..FakeContracts::default()
    });

    assert!(matches!(
        harness.service.detail(workspace(), SCOPE, 2, now()).await,
        Err(PublicContractsError::NotFound(2))
    ));
    let detail = harness
        .service
        .detail(workspace(), SCOPE, 1, now())
        .await
        .unwrap();
    assert_eq!(detail.gone_at, Some(now() - Duration::hours(1)));
}
