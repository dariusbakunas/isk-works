//! `lookup_item`: what an item is, what it costs and how many the user has.

use std::collections::{BTreeSet, HashMap};

use chrono::{DateTime, Duration, Utc};
use iskworks_app::{register_price_demand, PilotChoice, TypeInfoView};
use iskworks_core::{
    summarize_scoped_orders, MarketError, MarketItemMarketData, MarketRepository, MarketScope,
    OwnerId, WorkspaceId,
};
use iskworks_sde::{CandidateRecipeKind, TypeSearchResult};
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use rust_decimal::prelude::ToPrimitive;
use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::default_market;
use crate::mcp::response::{isk, Answer, ToolFailure};
use crate::mcp::McpServer;
use crate::{workspace_context, ApiError, AppState};

const MAX_CHOICES: usize = 10;
/// Older prices are asked for again.
const PRICE_MAX_AGE: Duration = Duration::days(1);

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct LookupItemArgs {
    /// The item's full name in any case, part of it, or its type id.
    pub(crate) item: String,
}

#[derive(Debug, Default, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Lookup {
    /// Null when `choices` has something to pick from.
    item: Option<Item>,
    /// Items the text could mean. Call again with one's `typeId`. Null when
    /// `item` is given.
    choices: Option<Vec<Choice>>,
}

#[derive(Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Choice {
    type_id: i64,
    name: String,
    group: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Item {
    type_id: i64,
    name: String,
    group: Option<String>,
    category: Option<String>,
    volume_m3: Option<f64>,
    /// When packaged, if that differs.
    packaged_volume_m3: Option<f64>,
    /// Blueprints and reaction formulas that make it.
    made_by: Vec<Recipe>,
    /// Per batch, before any loss.
    reprocesses_into: Vec<Output>,
    /// How many recipes use it as a material.
    used_in_recipes: i64,
    /// Units in the user's tracked stock.
    owned: Option<u64>,
    /// How many of those are held for Epics.
    reserved: Option<u64>,
    /// Where the prices are from.
    market: Option<String>,
    /// ISK per unit: what selling to a buy order pays right now.
    best_buy: Option<String>,
    /// ISK per unit: what buying from a sell order costs right now.
    best_sell: Option<String>,
    /// How fresh the prices are. With a time but no price there are no such
    /// orders; without a time the market hasn't been read.
    book_observed_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
enum RecipeKind {
    Manufacturing,
    Reaction,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct Recipe {
    kind: RecipeKind,
    name: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct Output {
    item: String,
    quantity: i64,
}

/// The item's book, as far as it is known.
#[derive(Debug, Default)]
struct Prices {
    market: Option<String>,
    book: MarketItemMarketData,
    /// When the book was last confirmed, also an empty one.
    checked_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Copy, Default)]
struct Stock {
    owned: u64,
    reserved: u64,
}

#[tool_router(router = item_router, vis = "pub(crate)")]
impl McpServer {
    #[tool(
        name = "lookup_item",
        description = "What an EVE item is: its group, volume, how it is made, its market price \
                       and how many the user has. An unclear name returns items to choose from.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn lookup_item(
        &self,
        Parameters(args): Parameters<LookupItemArgs>,
    ) -> Result<Json<Answer<Lookup>>, ToolFailure> {
        let now = Utc::now();
        let (workspace_id, owner_id) = workspace_context(&self.state).await?;
        let wanted = args.item.trim();
        let type_id = match wanted.parse::<i64>() {
            Ok(type_id) => type_id,
            Err(_) => {
                let found = self.state.sde_repository.search_types(wanted, 50).await?;
                match pick_type(wanted, found)? {
                    Picked::One(type_id) => type_id,
                    Picked::Choices(choices) => {
                        return Ok(Json(Answer {
                            as_of: now,
                            data: Lookup {
                                item: None,
                                choices: Some(choices),
                            },
                            notes: Vec::new(),
                        }))
                    }
                }
            }
        };
        // Prices come from the book below, which has both sides.
        let info = self
            .state
            .type_info_service()
            .info(workspace_id, type_id, PilotChoice::AllV, None, now)
            .await?
            .ok_or_else(no_such_item)?;

        let mut notes = Vec::new();
        let stock = match stock(&self.state, workspace_id, owner_id, type_id).await {
            Ok(stock) => Some(stock),
            Err(error) => {
                let failure = ToolFailure::from(error);
                notes.push(format!(
                    "The stock could not be loaded: {}",
                    failure.message
                ));
                None
            }
        };
        let prices = if info.market_group_path.is_empty() {
            None
        } else {
            match prices(&self.state, workspace_id, &info, now).await {
                Ok(prices) => Some(prices),
                Err(error) => {
                    let failure = ToolFailure::from(error);
                    notes.push(format!("Prices could not be loaded: {}", failure.message));
                    Some(Prices::default())
                }
            }
        };
        let mut answer = item_answer(info, stock, prices, now);
        // One failure note is enough about the price.
        if !notes.is_empty() {
            answer.notes.retain(|note| !note.starts_with(UNPRICED));
        }
        answer.notes.extend(notes);
        Ok(Json(answer))
    }
}

const UNPRICED: &str = "There is no price yet";

fn no_such_item() -> ToolFailure {
    ToolFailure::invalid("No such item. Try part of its name.")
}

#[derive(Debug, PartialEq, Eq)]
enum Picked {
    One(i64),
    Choices(Vec<Choice>),
}

fn pick_type(wanted: &str, found: Vec<TypeSearchResult>) -> Result<Picked, ToolFailure> {
    let published: Vec<TypeSearchResult> =
        found.into_iter().filter(|found| found.published).collect();
    let folded = wanted.to_lowercase();
    let (exact, partial): (Vec<_>, Vec<_>) = published
        .into_iter()
        .partition(|found| found.type_name.to_lowercase() == folded);
    let choices = match exact.as_slice() {
        [one] => return Ok(Picked::One(one.type_id)),
        [] => partial,
        _ => exact,
    };
    if choices.is_empty() {
        return Err(no_such_item());
    }
    Ok(Picked::Choices(
        choices
            .into_iter()
            .take(MAX_CHOICES)
            .map(|found| Choice {
                type_id: found.type_id,
                name: found.type_name,
                group: found.group_name,
            })
            .collect(),
    ))
}

async fn stock(
    state: &AppState,
    workspace_id: WorkspaceId,
    owner_id: OwnerId,
    type_id: i64,
) -> Result<Stock, ApiError> {
    let balances = state
        .inventory_repository()?
        .list_balances(workspace_id, owner_id)
        .await?;
    Ok(Stock {
        owned: balances
            .iter()
            .find(|balance| balance.key.type_id == type_id)
            .map_or(0, |balance| balance.quantity),
        reserved: state
            .reserved_quantity(workspace_id, owner_id, type_id)
            .await?,
    })
}

/// Reads the stored book. A missing or old one is asked for, which leaves
/// the fetching to the worker: an agent looping over items must not spend
/// our ESI budget.
async fn prices(
    state: &AppState,
    workspace_id: WorkspaceId,
    info: &TypeInfoView,
    now: DateTime<Utc>,
) -> Result<Prices, ApiError> {
    let (scope, market) = default_market(state, workspace_id).await?;
    let repository = state.market_repository()?;
    let type_ids = [info.type_id];
    let (books, checked_at) = tokio::try_join!(
        repository.scoped_order_books(workspace_id, scope, &type_ids),
        repository.item_freshness(workspace_id, scope, &type_ids),
    )?;
    if info.published && is_old(checked_at, now) {
        if let Err(error) = ask_for_price(&*repository, workspace_id, scope, info, now).await {
            tracing::warn!(%error, type_id = info.type_id, "could not ask for a price");
        }
    }
    Ok(Prices {
        market,
        book: books
            .get(&info.type_id)
            .map(|orders| summarize_scoped_orders(orders))
            .unwrap_or_default(),
        checked_at,
    })
}

fn is_old(checked_at: Option<DateTime<Utc>>, now: DateTime<Utc>) -> bool {
    checked_at.is_none_or(|checked| now - checked > PRICE_MAX_AGE)
}

async fn ask_for_price(
    repository: &dyn MarketRepository,
    workspace_id: WorkspaceId,
    scope: MarketScope,
    info: &TypeInfoView,
    now: DateTime<Utc>,
) -> Result<(), MarketError> {
    register_price_demand(
        repository,
        workspace_id,
        scope,
        &BTreeSet::from([info.type_id]),
        &HashMap::from([(info.type_id, info.name.clone())]),
        now,
    )
    .await
}

fn item_answer(
    info: TypeInfoView,
    stock: Option<Stock>,
    prices: Option<Prices>,
    now: DateTime<Utc>,
) -> Answer<Lookup> {
    let mut notes = Vec::new();
    if !info.published {
        notes.push("This item isn't available in the game.".to_string());
    }
    match &prices {
        None => notes.push("This item isn't sold on the market.".to_string()),
        Some(prices) if prices.checked_at.is_none() => notes.push(format!(
            "{UNPRICED}. ISK Works will fetch it; ask again in a few minutes."
        )),
        Some(prices) if is_old(prices.checked_at, now) => notes.push(
            "The price is over a day old. ISK Works will refresh it; ask again in a few minutes."
                .to_string(),
        ),
        Some(_) => {}
    }
    let prices = prices.unwrap_or_default();
    let volume = |value: Option<Decimal>| value.and_then(|value| value.to_f64());
    let basics = &info.basics;
    let item = Item {
        type_id: info.type_id,
        group: info.group.map(|group| group.name),
        category: info.category.map(|category| category.name),
        volume_m3: volume(basics.volume_m3),
        packaged_volume_m3: volume(
            basics
                .packaged_volume_m3
                .filter(|packaged| Some(*packaged) != basics.volume_m3),
        ),
        made_by: info
            .industry
            .produced_by
            .into_iter()
            .map(|producer| Recipe {
                kind: match producer.kind {
                    CandidateRecipeKind::Manufacturing => RecipeKind::Manufacturing,
                    CandidateRecipeKind::Reaction => RecipeKind::Reaction,
                },
                name: producer.name,
            })
            .collect(),
        reprocesses_into: info
            .industry
            .reprocesses_into
            .into_iter()
            .map(|output| Output {
                item: output.name,
                quantity: output.quantity,
            })
            .collect(),
        used_in_recipes: info.industry.used_in_count,
        owned: stock.map(|stock| stock.owned),
        reserved: stock.map(|stock| stock.reserved),
        market: prices.market,
        best_buy: prices.book.best_buy.map(|price| isk(price.0)),
        best_sell: prices.book.best_sell.map(|price| isk(price.0)),
        book_observed_at: prices.checked_at,
        name: info.name,
    };
    Answer {
        as_of: now,
        data: Lookup {
            item: Some(item),
            choices: None,
        },
        notes,
    }
}

#[cfg(test)]
mod tests {
    use iskworks_app::{NamedId, TypeBasics, TypeIndustry, TypeProducer, TypeQuantity};
    use iskworks_core::Money;
    use serde_json::json;

    use super::*;

    fn now() -> DateTime<Utc> {
        "2026-12-31T12:00:00Z".parse().unwrap()
    }

    fn found(type_id: i64, name: &str, published: bool) -> TypeSearchResult {
        TypeSearchResult {
            type_id,
            type_name: name.into(),
            group_name: Some("Mineral".into()),
            published,
        }
    }

    #[test]
    fn one_exact_name_wins_and_anything_else_is_a_choice() {
        let ids = |wanted: &str, results| match pick_type(wanted, results).unwrap() {
            Picked::One(type_id) => vec![type_id],
            Picked::Choices(choices) => {
                let ids: Vec<i64> = choices.iter().map(|choice| choice.type_id).collect();
                [vec![0], ids].concat()
            }
        };
        let tritanium = || {
            vec![
                found(34, "Tritanium", true),
                found(82_579, "Tritanium Prospecting Array 1", true),
            ]
        };
        assert_eq!(ids("tritanium", tritanium()), [34]);
        assert_eq!(ids("trit", tritanium()), [0, 34, 82_579]);
        let twins = || vec![found(1, "Twin", true), found(2, "Twin", true)];
        let shared = [twins(), vec![found(3, "Twin Two", true)]].concat();
        assert_eq!(ids("Twin", shared), [0, 1, 2]);
        let old = vec![found(1, "Twin", false), found(2, "Twin", true)];
        assert_eq!(ids("Twin", old), [2]);

        let many = (0..20).map(|n| found(n, "Thing", true)).collect();
        assert_eq!(ids("thin", many).len(), 1 + MAX_CHOICES);
        for none in [vec![], vec![found(1, "Twin", false)]] {
            assert_eq!(pick_type("Twin", none).unwrap_err(), no_such_item());
        }
    }

    fn info(published: bool) -> TypeInfoView {
        TypeInfoView {
            type_id: 587,
            name: "Rifter".into(),
            published,
            group: Some(NamedId {
                id: 25,
                name: "Frigate".into(),
            }),
            category: Some(NamedId {
                id: 6,
                name: "Ship".into(),
            }),
            meta_group: None,
            market_group_path: vec!["Ships".into()],
            price: None,
            description: vec![],
            basics: TypeBasics {
                volume_m3: Some("27289".parse().unwrap()),
                packaged_volume_m3: Some("2500".parse().unwrap()),
                ..TypeBasics::default()
            },
            attributes: vec![],
            traits: vec![],
            requirements: vec![],
            missing: None,
            industry: TypeIndustry {
                produced_by: vec![TypeProducer {
                    kind: CandidateRecipeKind::Manufacturing,
                    type_id: 691,
                    name: Some("Rifter Blueprint".into()),
                }],
                reprocesses_into: vec![TypeQuantity {
                    type_id: 34,
                    name: "Tritanium".into(),
                    quantity: 32_000,
                }],
                used_in_count: 2,
            },
            blueprint: None,
            variation_count: 1,
            used_with: None,
        }
    }

    fn prices(checked_at: Option<&str>) -> Option<Prices> {
        Some(Prices {
            market: Some("Jita 4-4".into()),
            book: MarketItemMarketData {
                best_buy: checked_at.map(|_| Money::parse("400000").unwrap()),
                best_sell: checked_at.map(|_| Money::parse("500000.5").unwrap()),
                ..MarketItemMarketData::default()
            },
            checked_at: checked_at.map(|at| at.parse().unwrap()),
        })
    }

    #[test]
    fn an_item_shows_both_prices_and_what_is_owned() {
        let stock = Stock {
            owned: 5,
            reserved: 2,
        };
        let prices = prices(Some("2026-12-31T11:00:00Z"));
        let answer = item_answer(info(true), Some(stock), prices, now());
        assert!(answer.notes.is_empty());
        assert_eq!(
            serde_json::to_value(&answer.data).unwrap(),
            json!({"choices": null, "item": {
                "typeId": 587, "name": "Rifter", "group": "Frigate", "category": "Ship",
                "volumeM3": 27289.0, "packagedVolumeM3": 2500.0,
                "madeBy": [{"kind": "manufacturing", "name": "Rifter Blueprint"}],
                "reprocessesInto": [{"item": "Tritanium", "quantity": 32000}],
                "usedInRecipes": 2, "owned": 5, "reserved": 2, "market": "Jita 4-4",
                "bestBuy": "400000.00", "bestSell": "500000.50",
                "bookObservedAt": "2026-12-31T11:00:00Z",
            }})
        );
    }

    #[test]
    fn a_missing_or_old_price_says_when_to_ask_again() {
        let notes = |info, prices| item_answer(info, None, prices, now()).notes;
        assert!(notes(info(true), prices(None))[0].starts_with(UNPRICED));
        let old = prices(Some("2026-12-30T11:00:00Z"));
        assert!(notes(info(true), old)[0].contains("over a day old"));
        assert_eq!(notes(info(false), None).len(), 2);
    }
}
