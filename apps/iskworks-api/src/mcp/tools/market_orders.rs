//! `list_market_orders`: the user's open orders against today's books.

use std::collections::BTreeSet;

use chrono::{DateTime, Utc};
use iskworks_app::{
    compare_urgency, BookUnavailable, MarketOrderLocation, MarketOrderRow, MarketOrdersOverview,
    TraderCharacter,
};
use iskworks_core::market_orders::StandingStatus;
use iskworks_core::MarketOrderSide;
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::mcp::response::{isk, limit, percent, pick_character, Answer, Page, ToolFailure};
use crate::mcp::McpServer;
use crate::workspace_context;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Side {
    Buy,
    Sell,
}

impl From<MarketOrderSide> for Side {
    fn from(side: MarketOrderSide) -> Self {
        match side {
            MarketOrderSide::Buy => Self::Buy,
            MarketOrderSide::Sell => Self::Sell,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Status {
    Best,
    Tied,
    Outbid,
    LikelyFilled,
    Unknown,
}

impl From<StandingStatus> for Status {
    fn from(status: StandingStatus) -> Self {
        match status {
            StandingStatus::Best => Self::Best,
            StandingStatus::Tied => Self::Tied,
            StandingStatus::Outbid => Self::Outbid,
            StandingStatus::LikelyFilled => Self::LikelyFilled,
            StandingStatus::Unknown => Self::Unknown,
        }
    }
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ListMarketOrdersArgs {
    /// Only buy or only sell orders.
    pub(crate) side: Option<Side>,
    /// Only orders with this standing. `outbid` finds the ones to reprice.
    pub(crate) status: Option<Status>,
    /// Only this character's orders. The name, in any case.
    pub(crate) character: Option<String>,
    /// How many orders to return, 1 to 50. Default 20.
    pub(crate) limit: Option<u32>,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Order {
    item: Option<String>,
    side: Side,
    character: String,
    location: String,
    /// ISK per unit.
    price: String,
    volume_remaining: i64,
    volume_total: i64,
    /// `best`: no competitor has a better price. `tied`: one has the same
    /// price. `outbid`: one has a better price. `likelyFilled`: gone from
    /// the market, so probably filled; the next orders sync confirms it.
    /// `unknown`: no competitors could be compared.
    status: Status,
    /// How far the best competitor beats this order, in percent of its
    /// price. Negative when this order leads.
    gap_percent: Option<f64>,
    /// ISK per unit, one step past the best competitor. It ignores cost:
    /// check `marginPercentAtSuggested` too.
    suggested_price: Option<String>,
    /// Since when it has been outbid. Often null even for an outbid order,
    /// because it can't always be known.
    outbid_since: Option<DateTime<Utc>>,
    /// Average cost per unit of the user's stock. Null without stock.
    unit_cost: Option<String>,
    /// Profit over cost after sales tax. Sell orders with a known cost only.
    margin_percent: Option<f64>,
    /// The same at `suggestedPrice`.
    margin_percent_at_suggested: Option<f64>,
    expires_at: DateTime<Utc>,
    /// How fresh the competitor prices are. Null when none could be read.
    book_observed_at: Option<DateTime<Utc>>,
}

#[tool_router(router = market_orders_router, vis = "pub(crate)")]
impl McpServer {
    #[tool(
        name = "list_market_orders",
        description = "The user's open personal market orders and how they stand against \
                       competitors: outbid ones first, with the widest price gap on top.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn list_market_orders(
        &self,
        Parameters(args): Parameters<ListMarketOrdersArgs>,
    ) -> Result<Json<Answer<Page<Order>>>, ToolFailure> {
        let now = Utc::now();
        let (workspace_id, owner_id) = workspace_context(&self.state).await?;
        let overview = self
            .state
            .market_orders_service()?
            .overview(workspace_id, owner_id, now)
            .await?;
        Ok(Json(orders_answer(overview, &args, now)?))
    }
}

fn orders_answer(
    overview: MarketOrdersOverview,
    args: &ListMarketOrdersArgs,
    now: DateTime<Utc>,
) -> Result<Answer<Page<Order>>, ToolFailure> {
    let limit = limit(args.limit)?;
    let wanted = match &args.character {
        Some(name) => Some(pick_character(
            name,
            overview
                .characters
                .iter()
                .map(|character| character.character_name.as_str())
                .collect(),
        )?),
        None => None,
    };
    let mut rows: Vec<(&MarketOrderLocation, &MarketOrderRow)> = overview
        .locations
        .iter()
        .flat_map(|location| location.orders.iter().map(move |row| (location, row)))
        .filter(|(_, row)| {
            wanted.is_none_or(|name| row.character_name == name)
                && args.side.is_none_or(|side| Side::from(row.side) == side)
                && args
                    .status
                    .is_none_or(|status| Status::from(row.standing.status) == status)
        })
        .collect();
    rows.sort_by(|(_, a), (_, b)| compare_urgency(a, b));

    let mut notes = character_notes(&overview.characters);
    let shown: BTreeSet<i64> = rows
        .iter()
        .take(limit)
        .map(|(location, _)| location.location_id)
        .collect();
    notes.extend(
        overview
            .locations
            .iter()
            .filter(|location| shown.contains(&location.location_id))
            .filter_map(unavailable_note),
    );
    if overview.stargates_missing && rows.iter().any(|(_, row)| row.side == MarketOrderSide::Buy) {
        notes.push(
            "Some buy orders can't be judged: the server has no stargate data for order ranges."
                .to_string(),
        );
    }
    if rows
        .iter()
        .take(limit)
        .any(|(_, row)| row.sales_tax_estimated && row.margin.is_some())
    {
        notes.push(
            "Some margins use the base sales tax, because the seller's Accounting skill is \
             unknown."
                .to_string(),
        );
    }

    let orders = rows
        .into_iter()
        .map(|(location, row)| order(location, row))
        .collect();
    Ok(Answer {
        as_of: now,
        data: Page::first(orders, limit),
        notes,
    })
}

fn location_name(location: &MarketOrderLocation) -> String {
    location
        .location_name
        .clone()
        .unwrap_or_else(|| format!("Unknown location {}", location.location_id))
}

fn order(location: &MarketOrderLocation, row: &MarketOrderRow) -> Order {
    let standing = &row.standing;
    let margin_percent = |margin: &Option<iskworks_core::market_orders::SellMargin>| {
        margin
            .as_ref()
            .and_then(|margin| margin.margin_percent)
            .and_then(percent)
    };
    Order {
        item: row.type_name.clone(),
        side: row.side.into(),
        character: row.character_name.clone(),
        location: location_name(location),
        price: isk(standing.price),
        volume_remaining: standing.volume_remain,
        volume_total: row.volume_total,
        status: standing.status.into(),
        gap_percent: standing.gap_percent.and_then(percent),
        suggested_price: standing.suggested_price.map(isk),
        outbid_since: standing.outbid_since,
        unit_cost: row.unit_cost.map(isk),
        margin_percent: margin_percent(&row.margin),
        margin_percent_at_suggested: margin_percent(&row.margin_at_suggested),
        expires_at: row.expires_at,
        book_observed_at: location.book_observed_at,
    }
}

pub(crate) fn character_notes(characters: &[TraderCharacter]) -> Vec<String> {
    characters
        .iter()
        .filter_map(|character| {
            let name = &character.character_name;
            if character.orders_scope_missing {
                Some(format!(
                    "{name}'s market orders are missing: ISK Works has no permission to read \
                     them. The user can grant it by reconnecting the character."
                ))
            } else if character.orders_sync_error.is_some() {
                Some(format!("The last sync of {name}'s market orders failed."))
            } else if character.orders_synced_at.is_none() {
                Some(format!("{name}'s market orders haven't been synced yet."))
            } else {
                None
            }
        })
        .collect()
}

fn unavailable_note(location: &MarketOrderLocation) -> Option<String> {
    let reason = match location.unavailable.as_ref()? {
        BookUnavailable::UnknownLocation => "ISK Works can't identify the location",
        BookUnavailable::RefreshFailed { .. } => {
            "the last refresh failed, usually because no character can access the market there"
        }
        BookUnavailable::NoDataYet => "they haven't been fetched yet; try again in a few minutes",
    };
    Some(format!(
        "Competitor prices at {} are missing: {reason}.",
        location_name(location)
    ))
}

#[cfg(test)]
pub(crate) mod tests {
    use iskworks_app::{MarketOrderLocationKind, MarketOrdersSummary, OrderDepth};
    use iskworks_core::market_orders::{
        BookVisibility, FreshSource, OrderRange, OrderStanding, SellMargin,
    };
    use iskworks_core::ConnectedCharacterId;
    use serde_json::json;
    use uuid::Uuid;

    use super::*;

    fn at(value: &str) -> DateTime<Utc> {
        value.parse().unwrap()
    }

    fn row(
        order_id: i64,
        side: MarketOrderSide,
        status: StandingStatus,
        gap: &str,
    ) -> MarketOrderRow {
        let margin = |percent: &str| {
            (side == MarketOrderSide::Sell).then(|| SellMargin {
                net_unit: "100".parse().unwrap(),
                margin_unit: "10".parse().unwrap(),
                margin_percent: Some(percent.parse().unwrap()),
                remaining_profit: "50".parse().unwrap(),
            })
        };
        MarketOrderRow {
            order_id,
            type_id: 12_005,
            type_name: Some(format!("Item {order_id}")),
            side,
            connection_id: ConnectedCharacterId(Uuid::from_u128(1)),
            eve_character_id: 1,
            character_name: if order_id == 4 { "Mox" } else { "Kael Varon" }.into(),
            range: OrderRange::Region,
            volume_total: 5,
            min_volume: 1,
            duration_days: 90,
            expires_at: at("2027-02-01T00:00:00Z"),
            escrow: None,
            first_seen_at: at("2026-12-01T00:00:00Z"),
            standing: OrderStanding {
                status,
                visibility: BookVisibility::Full,
                price: "312400000".parse().unwrap(),
                volume_remain: 3,
                issued_at: at("2026-12-01T00:00:00Z"),
                fresh_source: FreshSource::Book,
                best_competitor: None,
                gap: None,
                gap_percent: Some(gap.parse().unwrap()),
                competitors_ahead: 1,
                volume_ahead: 5,
                suggested_price: Some("311800000".parse().unwrap()),
                modifiable_at: at("2026-12-01T00:05:00Z"),
                outbid_since: None,
            },
            unit_cost: (side == MarketOrderSide::Sell).then(|| "250000000".parse().unwrap()),
            stock_quantity: 5,
            sales_tax_rate: "0.036".parse().unwrap(),
            sales_tax_estimated: false,
            margin: margin("20.456"),
            margin_at_suggested: margin("20.1"),
            depth: OrderDepth::default(),
        }
    }

    fn location(
        location_id: i64,
        unavailable: Option<BookUnavailable>,
        orders: Vec<MarketOrderRow>,
    ) -> MarketOrderLocation {
        MarketOrderLocation {
            location_id,
            location_name: (location_id == 1).then(|| "Jita 4-4".into()),
            region_id: 1,
            kind: MarketOrderLocationKind::Station,
            unavailable,
            book_observed_at: (location_id == 1).then(|| at("2026-12-31T11:57:00Z")),
            orders,
        }
    }

    fn trader(name: &str, orders_scope_missing: bool) -> TraderCharacter {
        TraderCharacter {
            connection_id: ConnectedCharacterId(Uuid::from_u128(1)),
            eve_character_id: 1,
            character_name: name.into(),
            orders_scope_missing,
            orders_synced_at: Some(at("2026-12-31T11:50:00Z")),
            orders_sync_error: None,
            accounting_level: Some(5),
        }
    }

    pub(crate) fn overview() -> MarketOrdersOverview {
        use MarketOrderSide::{Buy, Sell};
        use StandingStatus::{Best, Outbid, Unknown};
        MarketOrdersOverview {
            generated_at: at("2026-12-31T12:00:00Z"),
            characters: vec![trader("Kael Varon", false), trader("Mox", true)],
            stargates_missing: false,
            summary: MarketOrdersSummary {
                outbid: 2,
                active_sell_value: "937200000".parse().unwrap(),
                ..MarketOrdersSummary::default()
            },
            locations: vec![
                location(
                    1,
                    None,
                    vec![row(1, Sell, Outbid, "0.16"), row(2, Sell, Best, "-1")],
                ),
                location(
                    2,
                    Some(BookUnavailable::RefreshFailed {
                        detail: "forbidden".into(),
                    }),
                    vec![row(3, Buy, Outbid, "4.2"), row(4, Buy, Unknown, "0")],
                ),
            ],
        }
    }

    fn run(value: serde_json::Value) -> Result<Answer<Page<Order>>, ToolFailure> {
        orders_answer(
            overview(),
            &serde_json::from_value(value).unwrap(),
            at("2026-12-31T12:00:00Z"),
        )
    }

    fn items(answer: &Answer<Page<Order>>) -> Vec<&str> {
        let items = answer.data.items.iter();
        items.map(|order| order.item.as_deref().unwrap()).collect()
    }

    #[test]
    fn the_most_urgent_order_comes_first_whatever_its_location() {
        let answer = run(json!({})).unwrap();
        assert_eq!(items(&answer), ["Item 3", "Item 1", "Item 4", "Item 2"]);
        assert_eq!(answer.notes.len(), 2);
        assert!(answer.notes[0].starts_with("Mox's market orders are missing"));
        assert!(answer.notes[1].contains("Unknown location 2"));
        assert!(!answer.notes[1].contains("forbidden"));
    }

    #[test]
    fn a_sell_order_has_its_margins_and_a_buy_order_has_null() {
        let shown = serde_json::to_value(run(json!({})).unwrap()).unwrap();
        assert_eq!(
            shown["data"]["items"][1],
            json!({
                "item": "Item 1", "side": "sell", "character": "Kael Varon",
                "location": "Jita 4-4", "price": "312400000.00", "volumeRemaining": 3,
                "volumeTotal": 5, "status": "outbid", "gapPercent": 0.16,
                "suggestedPrice": "311800000.00", "outbidSince": null,
                "unitCost": "250000000.00", "marginPercent": 20.46,
                "marginPercentAtSuggested": 20.1, "expiresAt": "2027-02-01T00:00:00Z",
                "bookObservedAt": "2026-12-31T11:57:00Z",
            })
        );
        let buy = &shown["data"]["items"][0];
        for unknown in ["unitCost", "marginPercent", "bookObservedAt"] {
            assert!(buy[unknown].is_null(), "{unknown}");
        }
    }

    #[test]
    fn filters_combine() {
        let one = |value| items(&run(value).unwrap()).join(",");
        assert_eq!(one(json!({"side": "sell", "status": "outbid"})), "Item 1");
        assert_eq!(one(json!({"character": "mox"})), "Item 4");
        let page = run(json!({"limit": 1})).unwrap().data;
        assert_eq!((page.total, page.returned), (4, 1));
        assert!(run(json!({"character": "x"}))
            .unwrap_err()
            .message
            .contains("Mox"));
    }
}
