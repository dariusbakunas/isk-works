//! What the Contracts page computes from a contract: item value, sale
//! margin, courier figures, section totals and the summary tiles (spec
//! §5.2–§5.5 as amended by the prototype notes). Pure: prices, cost bases
//! and routes come in from the caller.

use std::collections::{BTreeMap, HashMap, HashSet};

use chrono::{DateTime, Datelike, Utc};
use rust_decimal::Decimal;
use serde::Serialize;

use super::{
    deadline, CharacterContract, ContractItem, ContractRole, ContractRow, ContractSection,
    ContractStatus, ContractType, DerivedState,
};
use crate::market_orders::Route;

/// The items' market value from the issuer's side.
#[derive(Debug, Clone, Default, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContractValue {
    /// Items the issuer gives.
    pub offered: Decimal,
    /// Items the issuer asks for in return.
    pub asked: Decimal,
    /// `offered - asked`.
    pub value: Decimal,
    /// Item types with no price: the value is partial.
    pub unpriced_types: u32,
    /// Blueprint lines, which are never valued.
    pub unvalued_blueprints: u32,
    /// The contract asks for items: a swap.
    pub asks_for_items: bool,
}

impl ContractValue {
    /// Some lines aren't in the value: unpriced types or blueprints.
    #[must_use]
    pub fn is_partial(&self) -> bool {
        self.unpriced_types > 0 || self.unvalued_blueprints > 0
    }
}

/// A blueprint copy (by its raw quantity) or a blueprint type: neither is
/// valued (Q4).
fn is_blueprint(item: &ContractItem, blueprint_types: &HashSet<i64>) -> bool {
    item.is_blueprint_copy() || blueprint_types.contains(&item.type_id)
}

/// Values a contract's items at `unit_prices`. `None` when it has no items
/// (couriers, or items not fetched yet).
#[must_use]
pub fn contract_value(
    items: &[ContractItem],
    unit_prices: &HashMap<i64, Decimal>,
    blueprint_types: &HashSet<i64>,
) -> Option<ContractValue> {
    if items.is_empty() {
        return None;
    }
    let mut value = ContractValue::default();
    let mut unpriced: HashSet<i64> = HashSet::new();
    for item in items {
        if !item.is_included {
            value.asks_for_items = true;
        }
        if is_blueprint(item, blueprint_types) {
            value.unvalued_blueprints += 1;
            continue;
        }
        let Some(price) = unit_prices.get(&item.type_id) else {
            unpriced.insert(item.type_id);
            continue;
        };
        let line = *price * Decimal::from(item.quantity);
        if item.is_included {
            value.offered += line;
        } else {
            value.asked += line;
        }
    }
    value.value = value.offered - value.asked;
    value.unpriced_types = u32::try_from(unpriced.len()).unwrap_or(u32::MAX);
    Some(value)
}

/// What the offered items cost the workspace, at average unit cost.
/// Blueprints are left out, like their value. `None` when any other
/// offered type has no cost basis.
#[must_use]
pub fn cost_basis(
    items: &[ContractItem],
    unit_costs: &HashMap<i64, Decimal>,
    blueprint_types: &HashSet<i64>,
) -> Option<Decimal> {
    let mut total = Decimal::ZERO;
    let mut any = false;
    for item in items
        .iter()
        .filter(|item| item.is_included && !is_blueprint(item, blueprint_types))
    {
        total += *unit_costs.get(&item.type_id)? * Decimal::from(item.quantity);
        any = true;
    }
    any.then_some(total)
}

/// The price a listing sells at now: an item exchange's price; an
/// auction's buyout, else its top bid, else its starting price.
#[must_use]
pub fn listing_price(contract: &CharacterContract, top_bid: Option<Decimal>) -> Option<Decimal> {
    match contract.contract_type {
        ContractType::ItemExchange => contract.price,
        ContractType::Auction => contract.buyout.or(top_bid).or(contract.price),
        _ => None,
    }
}

/// Sale figures for an item exchange or auction (spec §5.3).
#[derive(Debug, Clone, Default, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaleFigures {
    pub cost_basis: Option<Decimal>,
    /// `price - cost_basis`; for an auction, at the top bid (else the
    /// starting price). `None` for swaps and without a cost basis.
    pub margin: Option<Decimal>,
    /// An auction's margin if it sells at the buyout.
    pub margin_at_buyout: Option<Decimal>,
    /// `price / value - 1`.
    pub vs_value: Option<Decimal>,
    /// Asks for items in return: value and vs value only (Q5).
    pub swap: bool,
}

/// `None` for couriers and other types.
#[must_use]
pub fn sale_figures(
    contract: &CharacterContract,
    value: Option<&ContractValue>,
    cost_basis: Option<Decimal>,
    top_bid: Option<Decimal>,
) -> Option<SaleFigures> {
    let sale_price = match contract.contract_type {
        ContractType::ItemExchange => contract.price?,
        ContractType::Auction => top_bid.or(contract.price)?,
        _ => return None,
    };
    let swap = value.is_some_and(|value| value.asks_for_items);
    let vs_value = value
        .filter(|value| value.value > Decimal::ZERO)
        .map(|value| sale_price / value.value - Decimal::ONE);
    let margin_of = |price: Decimal| cost_basis.filter(|_| !swap).map(|cost| price - cost);
    Some(SaleFigures {
        cost_basis,
        margin: margin_of(sale_price),
        margin_at_buyout: match contract.contract_type {
            ContractType::Auction => contract.buyout.and_then(margin_of),
            _ => None,
        },
        vs_value,
        swap,
    })
}

/// Courier figures (spec §5.4, without cargo: ESI doesn't list a courier's
/// items).
#[derive(Debug, Clone, Default, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CourierFigures {
    pub jumps: Option<u32>,
    pub reward_per_jump: Option<Decimal>,
    pub reward_per_m3: Option<Decimal>,
    pub via_low_sec: Option<bool>,
    pub min_security: Option<Decimal>,
    pub collateral: Option<Decimal>,
    pub deadline: Option<DateTime<Utc>>,
}

#[must_use]
pub fn courier_figures(
    contract: &CharacterContract,
    route: Option<&Route>,
    security: &HashMap<i64, Decimal>,
) -> Option<CourierFigures> {
    if contract.contract_type != ContractType::Courier {
        return None;
    }
    let reward = contract.reward.unwrap_or_default();
    let jumps = route.map(|route| route.jumps);
    Some(CourierFigures {
        jumps,
        reward_per_jump: jumps
            .filter(|jumps| *jumps > 0)
            .map(|jumps| reward / Decimal::from(jumps)),
        reward_per_m3: contract
            .volume
            .filter(|volume| *volume > Decimal::ZERO)
            .map(|volume| reward / volume),
        via_low_sec: route.and_then(|route| route.via_low_sec(security)),
        min_security: route.and_then(|route| route.min_security(security)),
        collateral: contract.collateral,
        deadline: deadline(contract),
    })
}

/// What the totals need of one row.
#[derive(Debug, Clone, Copy)]
pub struct TotalsRow<'a> {
    pub row: &'a ContractRow,
    pub derived: Option<DerivedState>,
    pub top_bid: Option<Decimal>,
    /// The items' value, when known.
    pub item_value: Option<Decimal>,
}

/// A section's header total. `expired` is the part from expired
/// listings, shown in brackets.
#[derive(Debug, Clone, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SectionTotal {
    pub section: ContractSection,
    pub count: u32,
    pub total: Decimal,
    pub expired: Decimal,
}

/// Header totals for the active sections:
/// - Issued and Between my characters: listing prices of item exchanges
///   and auctions, outstanding and expired; couriers excluded (a reward is
///   a cost, not a sale);
/// - Assigned to me: the price;
/// - Hauling: the collateral.
#[must_use]
pub fn section_totals(rows: &[TotalsRow<'_>]) -> Vec<SectionTotal> {
    let mut totals: Vec<SectionTotal> = Vec::new();
    for section in [
        ContractSection::Issued,
        ContractSection::AssignedToMe,
        ContractSection::Hauling,
        ContractSection::BetweenMyCharacters,
    ] {
        let mut total = SectionTotal {
            section,
            count: 0,
            total: Decimal::ZERO,
            expired: Decimal::ZERO,
        };
        for entry in rows.iter().filter(|entry| entry.row.section == section) {
            total.count += 1;
            let contract = &entry.row.contract;
            let amount = match section {
                ContractSection::AssignedToMe => contract.price,
                ContractSection::Hauling => contract.collateral,
                _ => listing_price(contract, entry.top_bid),
            }
            .unwrap_or_default();
            total.total += amount;
            if entry.derived == Some(DerivedState::Expired) {
                total.expired += amount;
            }
        }
        totals.push(total);
    }
    totals
}

/// When a contract left the active sections: ESI's completion date for
/// finished ones, else when a sync saw its status change.
#[must_use]
pub fn ended_at(row: &ContractRow) -> Option<DateTime<Utc>> {
    row.contract.date_completed.or(row.status_changed_at)
}

/// One History month (by `ended_at`): the price of finished contracts only.
#[derive(Debug, Clone, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MonthTotal {
    pub year: i32,
    pub month: u32,
    pub count: u32,
    pub finished_total: Decimal,
}

/// Newest month first. Contracts with no end date are left out.
#[must_use]
pub fn history_months(rows: &[TotalsRow<'_>]) -> Vec<MonthTotal> {
    let mut months: BTreeMap<(i32, u32), MonthTotal> = BTreeMap::new();
    for entry in rows
        .iter()
        .filter(|entry| entry.row.section == ContractSection::History)
    {
        let Some(ended) = ended_at(entry.row) else {
            continue;
        };
        let key = (ended.year(), ended.month());
        let month = months.entry(key).or_insert(MonthTotal {
            year: key.0,
            month: key.1,
            count: 0,
            finished_total: Decimal::ZERO,
        });
        month.count += 1;
        if entry.row.contract.status.is_finished() {
            month.finished_total += entry.row.contract.price.unwrap_or_default();
        }
    }
    months.into_values().rev().collect()
}

/// The summary tiles (spec §5.5). There's no under-collateralised tile:
/// ESI lists no courier cargo to compare the collateral with.
#[derive(Debug, Clone, Default, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContractsSummary {
    /// Item exchanges and auctions issued by me, not expired, at listing
    /// price.
    pub listed_count: u32,
    pub listed_value: Decimal,
    /// Expired listings issued by me, whose items are waiting to be
    /// collected, and those items' value (where known).
    pub expired_count: u32,
    pub expired_item_value: Decimal,
    pub assigned_to_me: u32,
    pub hauling_count: u32,
    pub collateral_at_risk: Decimal,
    pub next_deadline: Option<DateTime<Utc>>,
    pub overdue_count: u32,
}

#[must_use]
pub fn contracts_summary(rows: &[TotalsRow<'_>]) -> ContractsSummary {
    let mut summary = ContractsSummary::default();
    for entry in rows {
        let row = entry.row;
        let contract = &row.contract;
        if entry.derived == Some(DerivedState::Overdue) {
            summary.overdue_count += 1;
        }
        match row.section {
            ContractSection::Issued | ContractSection::BetweenMyCharacters
                if row.has_role(ContractRole::Issuer)
                    && contract.status == ContractStatus::Outstanding =>
            {
                let Some(price) = listing_price(contract, entry.top_bid) else {
                    continue;
                };
                if entry.derived == Some(DerivedState::Expired) {
                    summary.expired_count += 1;
                    summary.expired_item_value += entry.item_value.unwrap_or_default();
                } else if row.section == ContractSection::Issued {
                    summary.listed_count += 1;
                    summary.listed_value += price;
                }
            }
            ContractSection::AssignedToMe if entry.derived.is_none() => {
                summary.assigned_to_me += 1;
            }
            ContractSection::Hauling => {
                summary.hauling_count += 1;
                summary.collateral_at_risk += contract.collateral.unwrap_or_default();
                if let Some(due) = deadline(contract) {
                    summary.next_deadline =
                        Some(summary.next_deadline.map_or(due, |next| next.min(due)));
                }
            }
            _ => {}
        }
    }
    summary
}

#[cfg(test)]
mod tests;
