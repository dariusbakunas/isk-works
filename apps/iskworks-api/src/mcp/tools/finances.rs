//! `get_finances`: what the user bought and sold, with whom, and what moved
//! ISK in and out of their wallets.

use chrono::{DateTime, Duration, NaiveDate, Utc};
use iskworks_app::CharacterRosterEntry;
use iskworks_core::{
    CategoryTotal, CharacterSourceKind, FinanceAnalytics, FinanceAnalyticsQuery, Granularity,
    LedgerRange, Money, TopItem, TradePage, TradeQuery, TradingPartner, TradingPartners,
    WalletChanges, WalletFlow,
};
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::mcp::response::{
    isk, limit, pick_character, sync_notes, Answer, Page, SyncState, ToolFailure,
};
use crate::mcp::McpServer;
use crate::workspace_context;

const DEFAULT_DAYS: i64 = 30;
const TOP_PARTNERS: u32 = 5;
const TOP_REASONS: usize = 10;
const TOP_CHARACTERS: usize = 10;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) enum View {
    /// Totals for the period.
    #[default]
    Summary,
    /// Single market trades, the newest first.
    Trades,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Side {
    /// The user bought.
    Buy,
    /// The user sold.
    Sell,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct GetFinancesArgs {
    /// Default `summary`.
    #[serde(default)]
    pub(crate) view: View,
    /// The first day, such as 2027-01-31, in UTC. Default 30 days up to
    /// `dateTo`.
    pub(crate) date_from: Option<NaiveDate>,
    /// The last day, included, in UTC. Default today. At most 731 days in all.
    pub(crate) date_to: Option<NaiveDate>,
    /// Only this character. The name, in any case.
    pub(crate) character: Option<String>,
    /// With view `trades`: only items whose name contains this, in any case.
    pub(crate) item: Option<String>,
    /// With view `trades`: only trades with a player or corporation whose name
    /// contains this, in any case.
    pub(crate) partner: Option<String>,
    /// With view `trades`: only purchases or only sales.
    pub(crate) side: Option<Side>,
    /// With view `trades`: how many to return, 1 to 50. Default 20.
    pub(crate) limit: Option<u32>,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Finances {
    /// The days covered, both included, in UTC.
    date_from: NaiveDate,
    date_to: NaiveDate,
    /// With view `summary`.
    summary: Option<Summary>,
    /// With view `trades`.
    trades: Option<Trades>,
}

/// `trading` and `walletChanges` overlap. Never add them up.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct Summary {
    trading: Trading,
    /// Null when no wallet history has been loaded.
    trading_fees: Option<TradingFees>,
    /// Everything that moved ISK, trades included. Null when no wallet history
    /// has been loaded.
    wallet_changes: Option<Wallet>,
}

/// Market trades, without those between the user's own characters.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct Trading {
    sold: String,
    bought: String,
    /// Sold minus bought. Not profit: purchases include stock the user still
    /// has, and fees and job costs aren't in it.
    net: String,
    trades: u64,
    /// The equally long period before. Null when the trades on record don't
    /// reach back over all of it.
    previous: Option<Previous>,
    sold_by_category: Vec<Category>,
    bought_by_category: Vec<Category>,
    /// The items sold for the most ISK.
    top_sold: Vec<Item>,
    /// The items bought for the most ISK.
    top_bought: Vec<Item>,
    by_character: Page<Character>,
    /// Whom the user sold the most to.
    best_customers: Vec<Partner>,
    /// Whom the user bought the most from.
    biggest_suppliers: Vec<Partner>,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct Previous {
    date_from: NaiveDate,
    date_to: NaiveDate,
    sold: String,
    bought: String,
    net: String,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct Category {
    category: String,
    total: String,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct Item {
    item: String,
    quantity: u64,
    average_price: String,
    total: String,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct Character {
    character: String,
    sold: String,
    bought: String,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct Partner {
    /// A player or a corporation. Null while the name isn't known yet.
    name: Option<String>,
    total: String,
    trades: u64,
    last_traded_at: DateTime<Utc>,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct TradingFees {
    total: String,
    brokers_fee: String,
    sales_tax: String,
    /// Paid to the owners of player structures.
    structure_tax: String,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct Wallet {
    isk_in: String,
    isk_out: String,
    /// How much the balance changed, apart from transfers between the user's
    /// own characters. Not profit: it includes ISK set aside for buy orders,
    /// stock bought and transfers.
    net: String,
    /// The reasons that moved the most ISK.
    reasons: Vec<Reason>,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct Reason {
    /// EVE's name for it, mostly.
    reason: String,
    isk_in: String,
    isk_out: String,
    entries: u64,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Trades {
    /// Of every matching trade, also those left out by `limit`.
    sold: String,
    bought: String,
    trades: Page<TradeRow>,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TradeRow {
    item: String,
    side: Side,
    quantity: u64,
    unit_price: String,
    total: String,
    traded_at: DateTime<Utc>,
    character: String,
    location: Option<String>,
    /// The buyer of a sale or the seller of a purchase: a player or a
    /// corporation. Null while the name isn't known yet.
    partner: Option<String>,
    /// Between two of the user's own characters, so neither income nor
    /// spending.
    own_trade: bool,
}

#[tool_router(router = finances_router, vis = "pub(crate)")]
impl McpServer {
    #[tool(
        name = "get_finances",
        description = "What the user bought and sold on the market and with whom, trading fees, \
                       and everything that moved ISK in or out of their wallets, over a period; or \
                       the single trades. Neither net is profit: say what it counts. Only personal \
                       wallets of connected characters are known, never a corporation's.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn get_finances(
        &self,
        Parameters(args): Parameters<GetFinancesArgs>,
    ) -> Result<Json<Answer<Finances>>, ToolFailure> {
        let now = Utc::now();
        let (workspace_id, _) = workspace_context(&self.state).await?;
        let mut characters = self
            .state
            .character_roster_service()?
            .list(workspace_id)
            .await?;
        let query = query(&args, &mut characters, now)?;
        let range = LedgerRange {
            connection_ids: query.connection_ids.clone(),
            date_from: query.date_from,
            date_to: query.date_to,
        };
        let repository = self.state.finance_repository()?;
        let answer = match args.view {
            View::Summary => {
                let analytics = self.state.finance_analytics_repository()?;
                let (analytics, changes, partners) = tokio::try_join!(
                    analytics.analytics(workspace_id, query),
                    repository.wallet_changes(workspace_id, &range),
                    repository.trading_partners(workspace_id, &range, TOP_PARTNERS),
                )?;
                summary_answer(analytics, changes, partners, &characters, now)
            }
            View::Trades => {
                let query = TradeQuery {
                    range: range.clone(),
                    is_buy: args.side.map(|side| side == Side::Buy),
                    item: args.item.clone(),
                    partner: args.partner.clone(),
                    limit: limit(args.limit)? as u32,
                };
                let page = repository.trades(workspace_id, &query).await?;
                trades_answer(page, &range, &characters, now)
            }
        };
        Ok(Json(answer))
    }
}

/// Checks the arguments, and keeps only the characters asked for.
fn query(
    args: &GetFinancesArgs,
    characters: &mut Vec<CharacterRosterEntry>,
    now: DateTime<Utc>,
) -> Result<FinanceAnalyticsQuery, ToolFailure> {
    let for_trades = args.item.is_some()
        || args.partner.is_some()
        || args.side.is_some()
        || args.limit.is_some();
    if args.view == View::Summary && for_trades {
        return Err(ToolFailure::invalid(
            "item, partner, side and limit only work with view trades.",
        ));
    }
    let mut connection_ids = Vec::new();
    if let Some(wanted) = &args.character {
        let names = characters.iter().map(|c| c.character_name.as_str());
        let name = pick_character(wanted, names.collect())?.to_string();
        characters.retain(|character| character.character_name == name);
        connection_ids = characters.iter().map(|c| c.connection_id).collect();
    }
    let date_to = args.date_to.unwrap_or_else(|| now.date_naive());
    let date_from = args
        .date_from
        .or_else(|| date_to.checked_sub_signed(Duration::days(DEFAULT_DAYS - 1)))
        .unwrap_or(date_to);
    let query = FinanceAnalyticsQuery {
        connection_ids,
        date_from,
        date_to,
        include_income: true,
        include_expenses: true,
        granularity: Granularity::Month,
        compare_previous: true,
        exclude_inventory_buys: false,
        category: None,
    };
    Ok(query.validate()?)
}

fn money(value: Money) -> String {
    isk(value.0)
}

fn net(plus: Money, minus: Money) -> String {
    isk(plus.0 - minus.0)
}

fn summary_answer(
    analytics: FinanceAnalytics,
    changes: WalletChanges,
    partners: TradingPartners,
    characters: &[CharacterRosterEntry],
    now: DateTime<Utc>,
) -> Answer<Finances> {
    let range = &analytics.range;
    let mut notes = character_notes(characters, now);
    notes.extend(trade_history_note(
        analytics.earliest_observed_at.map(|at| at.date_naive()),
        range.date_from,
    ));
    if let Some(from) = changes
        .available_from
        .filter(|from| *from > range.date_from)
    {
        notes.push(format!(
            "The first wallet entry on record is from {from}, so tradingFees and walletChanges \
             only cover the time since then. Don't compare them with trades from before it."
        ));
    }
    let own = &analytics.excluded_intra_account;
    if own.transaction_count > 0 {
        notes.push(format!(
            "trading leaves out {} trades worth {} ISK between the user's own characters.",
            own.transaction_count,
            money(own.total_isk)
        ));
    }
    if changes.own_transfers.entries > 0 {
        notes.push(format!(
            "walletChanges leaves out transfers between the user's own characters: {} ISK in and \
             {} ISK out.",
            money(changes.own_transfers.isk_in),
            money(changes.own_transfers.isk_out)
        ));
    }
    if changes.available_from.is_none() && !characters.is_empty() {
        notes.push(
            "No wallet history is on record, so tradingFees and walletChanges are unknown."
                .to_string(),
        );
    }

    let kpis = analytics.kpis;
    let reached = analytics.earliest_observed_at.map(|at| at.date_naive());
    let previous = range
        .previous_date_from
        .zip(range.previous_date_to)
        .filter(|(from, _)| reached.is_some_and(|reached| reached <= *from))
        .zip(kpis.income.delta.zip(kpis.expenses.delta))
        .map(|((date_from, date_to), (sold, bought))| Previous {
            date_from,
            date_to,
            sold: money(sold.previous),
            bought: money(bought.previous),
            net: net(sold.previous, bought.previous),
        });
    let mut by_character = analytics.by_character;
    by_character.sort_by_key(|c| std::cmp::Reverse(c.income.0 + c.expenses.0));
    let by_character = by_character
        .into_iter()
        .map(|character| Character {
            character: character.character_name,
            sold: money(character.income),
            bought: money(character.expenses),
        })
        .collect();
    Answer {
        as_of: now,
        data: Finances {
            date_from: range.date_from,
            date_to: range.date_to,
            summary: Some(Summary {
                trading: Trading {
                    sold: money(kpis.income.value),
                    bought: money(kpis.expenses.value),
                    net: money(kpis.net.value),
                    trades: kpis.transaction_count,
                    previous,
                    sold_by_category: categories(analytics.income_by_category),
                    bought_by_category: categories(analytics.spending_by_category),
                    top_sold: items(analytics.top_earners),
                    top_bought: items(analytics.top_expenses),
                    by_character: Page::first(by_character, TOP_CHARACTERS),
                    best_customers: partner_rows(partners.customers),
                    biggest_suppliers: partner_rows(partners.suppliers),
                },
                trading_fees: kpis.fees.map(|fees| TradingFees {
                    total: money(fees.value),
                    brokers_fee: money(fees.brokers_fee),
                    sales_tax: money(fees.transaction_tax),
                    structure_tax: money(fees.market_provider_tax),
                }),
                wallet_changes: changes.available_from.is_some().then(|| wallet(&changes)),
            }),
            trades: None,
        },
        notes,
    }
}

fn categories(totals: Vec<CategoryTotal>) -> Vec<Category> {
    totals
        .into_iter()
        // A category with trades only in the earlier period.
        .filter(|total| !total.total.0.is_zero())
        .map(|total| Category {
            category: total.category,
            total: money(total.total),
        })
        .collect()
}

fn items(items: Vec<TopItem>) -> Vec<Item> {
    items
        .into_iter()
        .map(|item| Item {
            item: item.type_name,
            quantity: item.quantity,
            average_price: money(item.average_unit_price),
            total: money(item.total),
        })
        .collect()
}

fn partner_rows(partners: Vec<TradingPartner>) -> Vec<Partner> {
    partners
        .into_iter()
        .map(|partner| Partner {
            name: partner.name,
            total: money(partner.total),
            trades: partner.trades,
            last_traded_at: partner.last_traded_at,
        })
        .collect()
}

/// The reasons come largest first; the smallest are folded into one.
fn wallet(changes: &WalletChanges) -> Wallet {
    let sum = |flows: &mut dyn Iterator<Item = &WalletFlow>| {
        flows.fold(WalletFlow::default(), |mut sum, flow| {
            sum.isk_in.0 += flow.isk_in.0;
            sum.isk_out.0 += flow.isk_out.0;
            sum.entries += flow.entries;
            sum
        })
    };
    let reason = |reason: String, flow: &WalletFlow| Reason {
        reason,
        isk_in: money(flow.isk_in),
        isk_out: money(flow.isk_out),
        entries: flow.entries,
    };
    let all = sum(&mut changes.reasons.iter().map(|reason| &reason.flow));
    let (top, rest) = changes
        .reasons
        .split_at(changes.reasons.len().min(TOP_REASONS));
    let mut reasons: Vec<Reason> = top
        .iter()
        .map(|entry| reason(reason_name(&entry.ref_type), &entry.flow))
        .collect();
    if !rest.is_empty() {
        let flow = sum(&mut rest.iter().map(|reason| &reason.flow));
        reasons.push(reason(format!("{} smaller reasons", rest.len()), &flow));
    }
    Wallet {
        isk_in: money(all.isk_in),
        isk_out: money(all.isk_out),
        net: net(all.isk_in, all.isk_out),
        reasons,
    }
}

/// EVE's own names speak for themselves, but for these.
fn reason_name(ref_type: &str) -> String {
    match ref_type {
        "market_escrow" => "market_escrow: paid for market purchases, on the spot or when a buy \
                            order was placed; what comes in is from canceled or expired orders. \
                            Not what is still in open orders"
            .to_string(),
        "market_transaction" => "market_transaction: market sales".to_string(),
        other => other.to_string(),
    }
}

fn trades_answer(
    page: TradePage,
    range: &LedgerRange,
    characters: &[CharacterRosterEntry],
    now: DateTime<Utc>,
) -> Answer<Finances> {
    let mut notes = character_notes(characters, now);
    let earliest = page.earliest.map(|at| at.date_naive());
    notes.extend(trade_history_note(earliest, range.date_from));
    let items: Vec<TradeRow> = page
        .trades
        .into_iter()
        .map(|trade| TradeRow {
            item: trade.item,
            side: if trade.is_buy { Side::Buy } else { Side::Sell },
            quantity: trade.quantity,
            unit_price: money(trade.unit_price),
            total: money(trade.total),
            traded_at: trade.traded_at,
            character: trade.character,
            location: trade.location,
            partner: trade.partner,
            own_trade: trade.own_trade,
        })
        .collect();
    Answer {
        as_of: now,
        data: Finances {
            date_from: range.date_from,
            date_to: range.date_to,
            summary: None,
            trades: Some(Trades {
                sold: money(page.sold),
                bought: money(page.bought),
                trades: Page {
                    total: page.total as usize,
                    returned: items.len(),
                    items,
                },
            }),
        },
        notes,
    }
}

fn character_notes(characters: &[CharacterRosterEntry], now: DateTime<Utc>) -> Vec<String> {
    if characters.is_empty() {
        return vec!["No characters are connected.".to_string()];
    }
    sync_notes(
        characters.iter().map(|character| SyncState {
            character: &character.character_name,
            scope_granted: !character.wallet_scope_missing,
            synced_at: character.trades_observed_at,
            failed: character.trades_sync_failed,
        }),
        CharacterSourceKind::WalletTransactions,
        "trades and wallet changes",
        "",
        now,
    )
}

/// EVE only hands out recent history, so a period can begin before ours does.
fn trade_history_note(earliest: Option<NaiveDate>, from: NaiveDate) -> Option<String> {
    let earliest = earliest.filter(|earliest| *earliest > from)?;
    Some(format!(
        "The first trade on record is from {earliest}. Anything before that is missing here."
    ))
}

#[cfg(test)]
mod tests {
    use iskworks_core::{
        AnalyticsKpis, AnalyticsRange, CharacterTotal, ConnectedCharacterId, Delta, ExcludedTrades,
        FeesKpi, KpiValue, MarginKpi, Trade, WalletKpi, WalletReason,
    };
    use serde_json::{json, Value};

    use super::*;
    use crate::mcp::tools::overview::tests::entry;

    fn now() -> DateTime<Utc> {
        "2027-01-30T12:00:00Z".parse().unwrap()
    }

    fn day(text: &str) -> NaiveDate {
        text.parse().unwrap()
    }

    fn m(value: i64) -> Money {
        Money(value.into())
    }

    fn character(name: &str) -> CharacterRosterEntry {
        let mut character = entry(name, None, None);
        character.trades_observed_at = Some(now());
        character
    }

    fn asked(args: Value) -> Result<FinanceAnalyticsQuery, String> {
        let args = serde_json::from_value(args).unwrap();
        let mut characters = vec![character("Kira Vantor"), character("Mox")];
        query(&args, &mut characters, now()).map_err(|failure| failure.message)
    }

    #[test]
    fn the_period_is_the_last_30_days_unless_asked() {
        let days = |args| {
            let query = asked(args).unwrap();
            (query.date_from.to_string(), query.date_to.to_string())
        };
        let pair = |from: &str, to: &str| (from.to_string(), to.to_string());
        assert_eq!(days(json!({})), pair("2027-01-01", "2027-01-30"));
        assert_eq!(
            days(json!({"dateTo": "2026-12-31"})),
            pair("2026-12-02", "2026-12-31")
        );
        assert_eq!(
            days(json!({"dateFrom": "2026-06-01", "view": "trades", "limit": 5})),
            pair("2026-06-01", "2027-01-30")
        );
    }

    #[test]
    fn arguments_that_cannot_work_are_errors() {
        for (args, expected) in [
            (json!({"item": "Rifter"}), "only work with view trades"),
            (json!({"partner": "Anna"}), "only work with view trades"),
            (json!({"side": "buy"}), "only work with view trades"),
            (json!({"limit": 5}), "only work with view trades"),
            (json!({"dateFrom": "2027-02-01"}), "must not be after"),
            (json!({"dateFrom": "2020-01-01"}), "731 days"),
            (
                json!({"character": "Nobody"}),
                "Connected: Kira Vantor, Mox.",
            ),
        ] {
            let message = asked(args).unwrap_err();
            assert!(message.contains(expected), "{message}");
        }
        assert_eq!(
            asked(json!({"character": "mox"}))
                .unwrap()
                .connection_ids
                .len(),
            1
        );
    }

    fn kpi(value: i64, previous: i64) -> KpiValue {
        KpiValue {
            value: m(value),
            delta: Some(Delta {
                previous: m(previous),
                percent: None,
                is_new: false,
            }),
            sparkline: vec![],
        }
    }

    fn analytics() -> FinanceAnalytics {
        let none = || ExcludedTrades {
            transaction_count: 0,
            total_isk: m(0),
        };
        let category = |name: &str, total| CategoryTotal {
            category: name.into(),
            total: m(total),
            previous: None,
        };
        let top = |name: &str| TopItem {
            type_id: 1,
            type_name: name.into(),
            category: "Ships".into(),
            quantity: 4,
            average_unit_price: Money("2.5".parse().unwrap()),
            total: m(10),
            share_percent: None,
            trend: vec![],
        };
        let trader = |name: &str, income, expenses| CharacterTotal {
            connection_id: ConnectedCharacterId::new(),
            character_name: name.into(),
            income: m(income),
            expenses: m(expenses),
            net: m(income - expenses),
        };
        FinanceAnalytics {
            range: AnalyticsRange {
                date_from: day("2027-01-01"),
                date_to: day("2027-01-30"),
                previous_date_from: Some(day("2026-12-02")),
                previous_date_to: Some(day("2026-12-31")),
                granularity: Granularity::Month,
            },
            earliest_observed_at: Some("2026-12-02T08:00:00Z".parse().unwrap()),
            available_characters: vec![],
            excluded_intra_account: none(),
            excluded_inventory_buys: none(),
            kpis: AnalyticsKpis {
                income: kpi(100, 70),
                expenses: kpi(130, 20),
                net: kpi(-30, 50),
                margin: MarginKpi {
                    percent: None,
                    previous_percent: None,
                    sparkline: vec![],
                },
                wallet_balance: WalletKpi {
                    value: None,
                    delta: None,
                    sparkline: vec![],
                },
                fees: Some(FeesKpi {
                    value: m(6),
                    delta: None,
                    sparkline: vec![],
                    brokers_fee: m(3),
                    transaction_tax: m(2),
                    market_provider_tax: m(1),
                    available_from: None,
                }),
                transaction_count: 12,
            },
            cash_flow: vec![],
            spending_by_category: vec![category("Materials", 130)],
            income_by_category: vec![category("Ships", 100), category("Rigs", 0)],
            by_character: vec![trader("Mox", 1, 1), trader("Kira Vantor", 99, 129)],
            by_location: vec![],
            top_expenses: vec![top("Tritanium")],
            top_earners: vec![top("Rifter")],
            heatmap: vec![],
            insights: vec![],
        }
    }

    fn flow(isk_in: i64, isk_out: i64) -> WalletFlow {
        WalletFlow {
            isk_in: m(isk_in),
            isk_out: m(isk_out),
            entries: 1,
        }
    }

    fn changes(reasons: &[(&str, i64, i64)]) -> WalletChanges {
        WalletChanges {
            reasons: reasons
                .iter()
                .map(|(name, isk_in, isk_out)| WalletReason {
                    ref_type: (*name).into(),
                    flow: flow(*isk_in, *isk_out),
                })
                .collect(),
            own_transfers: WalletFlow::default(),
            available_from: Some(day("2026-12-20")),
        }
    }

    fn partners() -> TradingPartners {
        TradingPartners {
            customers: vec![TradingPartner {
                name: Some("Anna Buyer".into()),
                total: m(60),
                trades: 3,
                last_traded_at: now(),
            }],
            suppliers: vec![],
        }
    }

    fn shown(analytics: FinanceAnalytics, changes: WalletChanges) -> Value {
        let characters = [character("Kira Vantor"), character("Mox")];
        let answer = summary_answer(analytics, changes, partners(), &characters, now());
        serde_json::to_value(answer).unwrap()
    }

    #[test]
    fn the_summary_keeps_trades_and_wallet_changes_apart() {
        let shown = shown(
            analytics(),
            changes(&[("market_escrow", 5, 200), ("bounty_prizes", 80, 0)]),
        );
        assert_eq!(shown["notes"], json!([]));
        assert_eq!(
            shown["data"],
            json!({
                "dateFrom": "2027-01-01", "dateTo": "2027-01-30", "trades": null,
                "summary": {
                    "trading": {
                        "sold": "100.00", "bought": "130.00", "net": "-30.00", "trades": 12,
                        "previous": {"dateFrom": "2026-12-02", "dateTo": "2026-12-31",
                                     "sold": "70.00", "bought": "20.00", "net": "50.00"},
                        "soldByCategory": [{"category": "Ships", "total": "100.00"}],
                        "boughtByCategory": [{"category": "Materials", "total": "130.00"}],
                        "topSold": [{"item": "Rifter", "quantity": 4, "averagePrice": "2.50",
                                     "total": "10.00"}],
                        "topBought": [{"item": "Tritanium", "quantity": 4, "averagePrice": "2.50",
                                       "total": "10.00"}],
                        "byCharacter": {"total": 2, "returned": 2, "items": [
                            {"character": "Kira Vantor", "sold": "99.00", "bought": "129.00"},
                            {"character": "Mox", "sold": "1.00", "bought": "1.00"},
                        ]},
                        "bestCustomers": [{"name": "Anna Buyer", "total": "60.00", "trades": 3,
                                           "lastTradedAt": "2027-01-30T12:00:00Z"}],
                        "biggestSuppliers": [],
                    },
                    "tradingFees": {"total": "6.00", "brokersFee": "3.00", "salesTax": "2.00",
                                    "structureTax": "1.00"},
                    "walletChanges": {
                        "iskIn": "85.00", "iskOut": "200.00", "net": "-115.00",
                        "reasons": [
                            {"reason": reason_name("market_escrow"), "iskIn": "5.00",
                             "iskOut": "200.00", "entries": 1},
                            {"reason": "bounty_prizes", "iskIn": "80.00", "iskOut": "0.00",
                             "entries": 1},
                        ],
                    },
                },
            })
        );
    }

    /// Most escrow entries pay for something bought on the spot.
    #[test]
    fn escrow_does_not_read_as_isk_still_tied_up() {
        let name = reason_name("market_escrow");
        assert!(name.contains("paid for market purchases"), "{name}");
        assert!(name.contains("Not what is still in open orders"), "{name}");
    }

    #[test]
    fn small_reasons_are_folded_and_still_counted() {
        let names: Vec<String> = (0..13).map(|n| format!("reason_{n}")).collect();
        let many: Vec<_> = names.iter().map(|name| (name.as_str(), 10, 1)).collect();
        let shown = shown(analytics(), changes(&many));
        let wallet = &shown["data"]["summary"]["walletChanges"];
        assert_eq!(wallet["net"], "117.00");
        assert_eq!(wallet["reasons"].as_array().unwrap().len(), 11);
        assert_eq!(
            wallet["reasons"][10],
            json!({"reason": "3 smaller reasons", "iskIn": "30.00", "iskOut": "3.00", "entries": 3})
        );
    }

    #[test]
    fn short_history_and_what_is_left_out_are_told() {
        let mut short = analytics();
        short.earliest_observed_at = Some("2027-01-05T08:00:00Z".parse().unwrap());
        short.excluded_intra_account = ExcludedTrades {
            transaction_count: 2,
            total_isk: m(40),
        };
        let mut journal = changes(&[]);
        journal.available_from = Some(day("2027-01-09"));
        journal.own_transfers = flow(900, 800);
        let shown_short = shown(short, journal);
        assert!(shown_short["data"]["summary"]["trading"]["previous"].is_null());
        assert_eq!(
            shown_short["notes"],
            json!([
                "The first trade on record is from 2027-01-05. Anything before that is missing \
                 here.",
                "The first wallet entry on record is from 2027-01-09, so tradingFees and \
                 walletChanges only cover the time since then. Don't compare them with trades \
                 from before it.",
                "trading leaves out 2 trades worth 40.00 ISK between the user's own characters.",
                "walletChanges leaves out transfers between the user's own characters: 900.00 ISK \
                 in and 800.00 ISK out.",
            ])
        );

        // History that begins within the earlier period can't be compared to.
        let mut partly = analytics();
        partly.earliest_observed_at = Some("2026-12-03T00:00:00Z".parse().unwrap());
        let partly = shown(partly, changes(&[]));
        assert!(partly["data"]["summary"]["trading"]["previous"].is_null());

        let mut unknown = changes(&[]);
        unknown.available_from = None;
        let mut no_fees = analytics();
        no_fees.kpis.fees = None;
        let unknown = shown(no_fees, unknown);
        assert!(unknown["data"]["summary"]["walletChanges"].is_null());
        assert!(unknown["notes"][0].as_str().unwrap().contains("unknown"));
    }

    fn trades() -> Value {
        let trade = |is_buy, own_trade| Trade {
            item: "Rifter".into(),
            is_buy,
            quantity: 2,
            unit_price: m(5),
            total: m(10),
            traded_at: now(),
            character: "Mox".into(),
            location: Some("Jita 4-4".into()),
            partner: (!is_buy).then(|| "Anna Buyer".into()),
            own_trade,
        };
        let page = TradePage {
            trades: vec![trade(false, false), trade(true, true)],
            total: 31,
            sold: m(300),
            bought: m(10),
            earliest: Some("2026-06-01T00:00:00Z".parse().unwrap()),
        };
        let range = LedgerRange {
            connection_ids: vec![],
            date_from: day("2027-01-01"),
            date_to: day("2027-01-30"),
        };
        serde_json::to_value(trades_answer(page, &range, &[character("Mox")], now())).unwrap()
    }

    #[test]
    fn trades_name_the_other_side() {
        let shown = trades();
        assert_eq!(shown["notes"], json!([]));
        let trades = &shown["data"]["trades"];
        assert_eq!(
            (&trades["sold"], &trades["bought"]),
            (&json!("300.00"), &json!("10.00"))
        );
        let page = &trades["trades"];
        assert_eq!((&page["total"], &page["returned"]), (&json!(31), &json!(2)));
        assert_eq!(
            page["items"][0],
            json!({
                "item": "Rifter", "side": "sell", "quantity": 2, "unitPrice": "5.00",
                "total": "10.00", "tradedAt": "2027-01-30T12:00:00Z", "character": "Mox",
                "location": "Jita 4-4", "partner": "Anna Buyer", "ownTrade": false,
            })
        );
        let own = &page["items"][1];
        assert_eq!(
            (&own["side"], &own["ownTrade"]),
            (&json!("buy"), &json!(true))
        );
        assert!(own["partner"].is_null());
    }

    #[test]
    fn no_trades_is_never_said_of_a_wallet_we_cannot_see() {
        let note = |change: fn(&mut CharacterRosterEntry)| {
            let mut hidden = character("Mox");
            change(&mut hidden);
            let notes = character_notes(&[character("Kira Vantor"), hidden], now());
            assert_eq!(notes.len(), 1, "{notes:?}");
            assert!(
                notes[0].contains("trades and wallet changes of Mox"),
                "{notes:?}"
            );
            notes[0].clone()
        };
        assert!(note(|c| c.wallet_scope_missing = true).contains("no permission"));
        assert!(note(|c| c.trades_observed_at = None).contains("haven't been loaded"));
        assert!(note(|c| c.trades_sync_failed = true).contains("failed"));
        assert!(
            note(|c| c.trades_observed_at = Some(now() - Duration::hours(2)))
                .contains("2027-01-30 10:00 UTC")
        );
        assert_eq!(
            character_notes(&[], now()),
            ["No characters are connected."]
        );
    }
}
