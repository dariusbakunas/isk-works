//! `get_inventory`: what the user owns, or what active Epics still lack.

use std::cmp::Reverse;
use std::collections::HashMap;

use chrono::{DateTime, Utc};
use iskworks_core::order::OrderId;
use iskworks_core::{InventoryRunway, MaterialCategory, RunwayFilter, RunwayMaterial};
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::mcp::response::{
    is_old_price, isk, limit, matches, shortened, Answer, Page, ToolFailure,
};
use crate::mcp::McpServer;
use crate::routes::inventory::{load_runway, tracked_stock, InventoryItemResponse};
use crate::workspace_context;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) enum View {
    Stock,
    Shortages,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Category {
    MoonMaterials,
    Minerals,
    IceProducts,
    ReactionIntermediates,
    Planetary,
    FuelBlocks,
    Components,
    ShipsAndModules,
    Other,
}

impl From<Category> for MaterialCategory {
    fn from(category: Category) -> Self {
        match category {
            Category::MoonMaterials => Self::MoonMaterials,
            Category::Minerals => Self::Minerals,
            Category::IceProducts => Self::IceProducts,
            Category::ReactionIntermediates => Self::ReactionIntermediates,
            Category::Planetary => Self::Planetary,
            Category::FuelBlocks => Self::FuelBlocks,
            Category::Components => Self::Components,
            Category::ShipsAndModules => Self::ShipsAndModules,
            Category::Other => Self::Other,
        }
    }
}

impl From<MaterialCategory> for Category {
    fn from(category: MaterialCategory) -> Self {
        match category {
            MaterialCategory::MoonMaterials => Self::MoonMaterials,
            MaterialCategory::Minerals => Self::Minerals,
            MaterialCategory::IceProducts => Self::IceProducts,
            MaterialCategory::ReactionIntermediates => Self::ReactionIntermediates,
            MaterialCategory::Planetary => Self::Planetary,
            MaterialCategory::FuelBlocks => Self::FuelBlocks,
            MaterialCategory::Components => Self::Components,
            MaterialCategory::ShipsAndModules => Self::ShipsAndModules,
            MaterialCategory::Other => Self::Other,
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct GetInventoryArgs {
    /// `stock`: what the user owns. `shortages`: what active Epics
    /// (production projects) still need and stock doesn't cover.
    pub(crate) view: View,
    /// Only items whose name contains this, in any case.
    pub(crate) search: Option<String>,
    /// Only materials of this kind. For `shortages` only.
    pub(crate) category: Option<Category>,
    /// How many items to return, 1 to 50. Default 20.
    pub(crate) limit: Option<u32>,
}

#[derive(Debug, Default, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Inventory {
    /// Most valuable first. Null unless `view` is `stock`.
    stock: Option<Page<StockItem>>,
    /// Most expensive shortfall first. Null unless `view` is `shortages`.
    shortages: Option<Page<Shortage>>,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StockItem {
    item: String,
    group: Option<String>,
    quantity: u64,
    /// Held for Epics.
    reserved: u64,
    /// `quantity` minus `reserved`. Negative when more is held than exists.
    available: i64,
    /// What one unit cost the user, on average.
    average_cost: Option<String>,
    /// ISK per unit from the best buy order: what it would sell for right
    /// now.
    current_price: Option<String>,
    /// All units at `currentPrice`.
    current_value: Option<String>,
    price_observed_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Shortage {
    item: String,
    category: Category,
    /// What the Epics still have to use.
    needed: u64,
    on_hand: u64,
    /// Held for these Epics.
    reserved: u64,
    /// Still to buy or make.
    short: u64,
    /// ISK for the missing units, at the prices the Epics were planned with.
    shortfall_cost: Option<String>,
    /// The Epics waiting for it.
    epics: Vec<WaitingEpic>,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct WaitingEpic {
    name: String,
    short: u64,
}

#[tool_router(router = inventory_router, vis = "pub(crate)")]
impl McpServer {
    #[tool(
        name = "get_inventory",
        description = "The user's stock with its cost and value, or the materials their active \
                       Epics (production projects) are still short of.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn get_inventory(
        &self,
        Parameters(args): Parameters<GetInventoryArgs>,
    ) -> Result<Json<Answer<Inventory>>, ToolFailure> {
        let now = Utc::now();
        let (workspace_id, owner_id) = workspace_context(&self.state).await?;
        Ok(Json(match args.view {
            View::Stock => {
                if args.category.is_some() {
                    return Err(ToolFailure::invalid(
                        "category only works with shortages. Use search to narrow the stock.",
                    ));
                }
                let items = tracked_stock(&self.state, workspace_id, owner_id).await?;
                stock_answer(items, &args, now)?
            }
            View::Shortages => {
                let filter = RunwayFilter {
                    category: args.category.map(Into::into),
                };
                let runway = load_runway(&self.state, workspace_id, &filter).await?;
                shortages_answer(runway, &args, now)?
            }
        }))
    }
}

fn stock_answer(
    items: Vec<InventoryItemResponse>,
    args: &GetInventoryArgs,
    now: DateTime<Utc>,
) -> Result<Answer<Inventory>, ToolFailure> {
    let limit = limit(args.limit)?;
    let mut items: Vec<InventoryItemResponse> = items
        .into_iter()
        .filter(|item| item.balance.quantity > 0 || item.reserved_quantity > 0)
        .filter(|item| matches(&item.balance.type_name, args.search.as_deref()))
        .collect();
    // `None` sorts below any value, so unpriced items end up last.
    items.sort_by(|a, b| {
        let value = |item: &InventoryItemResponse| item.current_value.map(|value| value.0);
        value(b)
            .cmp(&value(a))
            .then_with(|| a.balance.type_name.cmp(&b.balance.type_name))
    });

    let mut notes = vec![
        "This is the stock tracked in ISK Works, not everything in the user's hangars.".to_string(),
    ];
    let unpriced = items.iter().filter(|i| i.current_price.is_none()).count();
    if unpriced > 0 {
        notes.push(format!(
            "{unpriced} of {} items have no price in the default market.",
            items.len()
        ));
    }
    // Sorted by value, so the names that matter most come first.
    let old: Vec<&str> = items
        .iter()
        .filter(|item| item.current_price.is_some())
        .filter(|item| {
            item.price_source_updated_at
                .is_some_and(|observed_at| is_old_price(observed_at, now))
        })
        .map(|item| item.balance.type_name.as_str())
        .collect();
    if !old.is_empty() {
        notes.push(format!(
            "The prices of {} items are over a day old, so their values may be off: {}.",
            old.len(),
            shortened(old)
        ));
    }
    let uncosted = items
        .iter()
        .filter(|item| item.balance.quantity > 0 && item.balance.average_unit_cost.is_none())
        .count();
    if uncosted > 0 {
        notes.push(format!(
            "{uncosted} of {} items have no known cost.",
            items.len()
        ));
    }
    let items = items.into_iter().map(stock_item).collect();
    Ok(Answer {
        as_of: now,
        data: Inventory {
            stock: Some(Page::first(items, limit)),
            shortages: None,
        },
        notes,
    })
}

fn stock_item(item: InventoryItemResponse) -> StockItem {
    StockItem {
        quantity: item.balance.quantity,
        average_cost: item.balance.average_unit_cost.map(|cost| isk(cost.0)),
        item: item.balance.type_name,
        group: item.group_name,
        reserved: item.reserved_quantity,
        available: item.available_quantity,
        current_price: item.current_price.map(|price| isk(price.0)),
        current_value: item.current_value.map(|value| isk(value.0)),
        price_observed_at: item.price_source_updated_at,
    }
}

fn shortages_answer(
    runway: InventoryRunway,
    args: &GetInventoryArgs,
    now: DateTime<Utc>,
) -> Result<Answer<Inventory>, ToolFailure> {
    let limit = limit(args.limit)?;
    let epics: HashMap<OrderId, String> = runway
        .epics
        .into_iter()
        .map(|epic| (epic.order_id, epic.display_name))
        .collect();
    let mut short: Vec<RunwayMaterial> = runway
        .materials
        .into_iter()
        .filter(|material| material.short > 0 && matches(&material.name, args.search.as_deref()))
        .collect();
    short.sort_by_key(|material| Reverse(material.short_value.map(|value| value.0)));

    let mut notes = Vec::new();
    let uncosted = short.iter().filter(|m| m.short_value.is_none()).count();
    if uncosted > 0 {
        notes.push(format!(
            "{uncosted} of {} materials have no known price, so their shortfall cost is missing.",
            short.len()
        ));
    }
    let items = short
        .into_iter()
        .map(|material| shortage(material, &epics))
        .collect();
    Ok(Answer {
        as_of: now,
        data: Inventory {
            stock: None,
            shortages: Some(Page::first(items, limit)),
        },
        notes,
    })
}

fn shortage(material: RunwayMaterial, epics: &HashMap<OrderId, String>) -> Shortage {
    Shortage {
        item: material.name,
        category: material.category.into(),
        needed: material.needed,
        on_hand: material.on_hand,
        reserved: material.reserved,
        short: material.short,
        shortfall_cost: material.short_value.map(|value| isk(value.0)),
        epics: material
            .epics
            .into_iter()
            .filter(|epic| epic.short > 0)
            .filter_map(|epic| {
                Some(WaitingEpic {
                    name: epics.get(&epic.order_id)?.clone(),
                    short: epic.short,
                })
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use iskworks_core::{
        build_runway, CostInputQuality, InventoryBalance, InventoryItemKey, Money, OwnerId,
        RunwayEpic, RunwayFacts, RunwayRequirement, RunwayStockPool, RunwayTypeFact, WorkspaceId,
    };
    use serde_json::{json, Value};

    use super::*;

    fn now() -> DateTime<Utc> {
        "2026-12-31T12:00:00Z".parse().unwrap()
    }

    fn args(value: Value) -> GetInventoryArgs {
        serde_json::from_value(value).unwrap()
    }

    fn money(value: &str) -> Money {
        Money::parse(value).unwrap()
    }

    fn item(
        name: &str,
        quantity: u64,
        reserved: u64,
        price: Option<&str>,
    ) -> InventoryItemResponse {
        let mut balance = InventoryBalance::empty(
            InventoryItemKey {
                workspace_id: WorkspaceId::new(),
                owner_id: OwnerId::new(),
                type_id: 34,
            },
            name.to_string(),
        );
        balance.quantity = quantity;
        balance.average_unit_cost = price.map(|_| money("4.5"));
        InventoryItemResponse {
            balance,
            group_name: Some("Mineral".into()),
            packaged_volume_m3: None,
            total_volume_m3: None,
            reserved_quantity: reserved,
            available_quantity: quantity as i64 - reserved as i64,
            cost_quality: CostInputQuality::Known,
            current_price: price.map(money),
            current_value: price.map(|price| money(price).checked_mul_quantity(quantity).unwrap()),
            historical_difference: None,
            historical_comparison_complete: true,
            price_source_id: None,
            price_source_name: None,
            market_region_id: None,
            market_location_id: None,
            price_source_updated_at: price.map(|_| now()),
            esi_observed_quantity: None,
            ignored_esi_quantity: None,
            included_esi_quantity: None,
            esi_observed_at: None,
            in_jobs_quantity: 0,
            reconciliation_difference: None,
            warnings: Vec::new(),
        }
    }

    fn stock(value: Value) -> Value {
        let items = vec![
            item("Unpriced", 5, 0, None),
            item("Tritanium", 100, 120, Some("5")),
            item("Used up", 0, 0, Some("9")),
            item("Megacyte", 10, 0, Some("1000")),
            item("Promised", 0, 3, Some("7")),
        ];
        serde_json::to_value(stock_answer(items, &args(value), now()).unwrap()).unwrap()
    }

    fn names(page: &Value) -> Vec<&str> {
        let items = page["items"].as_array().unwrap().iter();
        items.map(|item| item["item"].as_str().unwrap()).collect()
    }

    #[test]
    fn stock_is_sorted_by_value_with_unpriced_last_and_empty_rows_gone() {
        let shown = stock(json!({"view": "stock"}));
        let page = &shown["data"]["stock"];
        assert_eq!(
            names(page),
            ["Megacyte", "Tritanium", "Promised", "Unpriced"]
        );
        assert!(shown["data"]["shortages"].is_null());
        assert_eq!(
            page["items"][1],
            json!({
                "item": "Tritanium", "group": "Mineral", "quantity": 100, "reserved": 120,
                "available": -20, "averageCost": "4.50", "currentPrice": "5.00",
                "currentValue": "500.00", "priceObservedAt": "2026-12-31T12:00:00Z",
            })
        );
        assert!(page["items"][3]["currentValue"].is_null());
        assert_eq!(
            shown["notes"][1],
            "1 of 4 items have no price in the default market."
        );
        assert_eq!(shown["notes"][2], "1 of 4 items have no known cost.");
    }

    #[test]
    fn search_ignores_case_and_the_total_counts_all_matches() {
        let shown = stock(json!({"view": "stock", "search": " TRIT"}));
        assert_eq!(names(&shown["data"]["stock"]), ["Tritanium"]);
        let shown = stock(json!({"view": "stock", "limit": 1}));
        assert_eq!(shown["data"]["stock"]["total"], 4);
        assert_eq!(shown["data"]["stock"]["returned"], 1);
    }

    #[test]
    fn prices_over_a_day_old_are_named_most_valuable_first() {
        let aged = |name: &str, price: &str, hours| {
            let mut item = item(name, 1, 0, Some(price));
            item.price_source_updated_at = Some(now() - chrono::Duration::hours(hours));
            item
        };
        let notes = |items| {
            stock_answer(items, &args(json!({"view": "stock"})), now())
                .unwrap()
                .notes
        };
        let old = notes(vec![
            aged("Tritanium", "5", 25),
            aged("Megacyte", "9", 23),
            aged("Guardian", "100", 500),
            item("Unpriced", 5, 0, None),
        ]);
        assert!(
            old.contains(
                &"The prices of 2 items are over a day old, so their values may be off: \
                  Guardian, Tritanium."
                    .to_string()
            ),
            "{old:?}"
        );
        assert_eq!(notes(vec![aged("Megacyte", "9", 23)]).len(), 1);
    }

    fn runway(short: bool) -> InventoryRunway {
        let owner_id = OwnerId::new();
        let (first, second) = (OrderId::new(), OrderId::new());
        // Free stock goes to the older Epic first.
        let epic = |order_id, name: &str, age| RunwayEpic {
            order_id,
            owner_id,
            display_name: name.into(),
            created_at: now() - chrono::Duration::days(age),
        };
        let needs = |order_id, type_id, required, cost: Option<&str>| RunwayRequirement {
            order_id,
            type_id,
            required,
            reserved: 0,
            consumed: 0,
            unit_cost: cost.map(money),
        };
        let fact = |type_id, name: &str, category| RunwayTypeFact {
            type_id,
            name: name.into(),
            category,
        };
        let facts = RunwayFacts {
            epics: vec![epic(first, "Ishtar run", 2), epic(second, "Rifters", 1)],
            requirements: vec![
                needs(first, 1, 10, Some("5")),
                needs(first, 2, 10, Some("900")),
                needs(second, 2, 5, Some("900")),
                needs(second, 3, 5, None),
                needs(second, 4, 5, Some("1")),
            ],
            event_consumption: Vec::new(),
            pools: [(1, 0), (2, 10), (3, 0), (4, 50)]
                .map(|(type_id, on_hand)| RunwayStockPool {
                    owner_id,
                    type_id,
                    on_hand: if short { on_hand } else { 100 },
                    active_reserved: 0,
                })
                .into(),
            types: vec![
                fact(1, "Hydrocarbons", MaterialCategory::MoonMaterials),
                fact(2, "Megacyte", MaterialCategory::Minerals),
                fact(3, "Oddity", MaterialCategory::Other),
                fact(4, "Tritanium", MaterialCategory::Minerals),
            ],
        };
        build_runway(&facts, &RunwayFilter::default())
    }

    #[test]
    fn shortages_list_only_what_is_short_and_who_waits_for_it() {
        let args = args(json!({"view": "shortages"}));
        let shown =
            serde_json::to_value(shortages_answer(runway(true), &args, now()).unwrap()).unwrap();
        let page = &shown["data"]["shortages"];
        assert_eq!(names(page), ["Megacyte", "Hydrocarbons", "Oddity"]);
        assert_eq!(
            page["items"][0],
            json!({
                "item": "Megacyte", "category": "minerals", "needed": 15, "onHand": 10,
                "reserved": 0, "short": 5, "shortfallCost": "4500.00",
                "epics": [{"name": "Rifters", "short": 5}],
            })
        );
        assert!(page["items"][2]["shortfallCost"].is_null());
        assert_eq!(shown["notes"].as_array().unwrap().len(), 1);

        let none = shortages_answer(runway(false), &args, now()).unwrap();
        assert_eq!(none.data.shortages.unwrap().total, 0);
        assert!(none.notes.is_empty());
    }

    #[test]
    fn every_category_of_the_app_has_its_own() {
        for category in MaterialCategory::ALL {
            assert_eq!(MaterialCategory::from(Category::from(category)), category);
        }
    }
}
