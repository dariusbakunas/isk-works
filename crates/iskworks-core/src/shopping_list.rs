//! The shopping list: what is left to buy across everything the workspace
//! plans to make.
//!
//! Entries are Builds (projected live), invention attempts, fits and loose
//! items. One [`PlanningInventory`] pool is drawn down by open Epics first
//! and then by each entry in the order it was added, so no unit of stock is
//! counted for two of them. The caller projects the Builds, which needs
//! repositories; everything here is pure apart from the storage port.

use std::collections::BTreeMap;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::build_materials::{MaterialSource, PlanningInventory};
use crate::fitting::FitId;
use crate::order::OrderId;
use crate::{
    calculate_market_depth, runway_epic_demands, BuildId, MarketError, MarketOrderView,
    MarketPricingPolicy, MarketScope, Money, OwnerId, RunwayFacts, StoreError, WorkspaceId,
};

#[cfg(any(test, feature = "test-support"))]
mod fake;
#[cfg(any(test, feature = "test-support"))]
pub use fake::FakeShoppingList;
mod tracking;
pub use tracking::{
    shopping_buy_price, BuyLocation, CharacterTradeSync, ShoppingBuyPrice, ShoppingPurchase,
};
#[cfg(test)]
mod tests;

/// Longest entry label, in characters.
pub const SHOPPING_LABEL_MAX: usize = 200;
/// Most units on one line.
pub const SHOPPING_LINE_MAX: u64 = 1_000_000_000_000;
/// Most attempts or ships on one entry.
pub const SHOPPING_QUANTITY_MAX: u64 = 100_000;
/// Most Builds on the list: each one is projected on every read.
pub const SHOPPING_BUILDS_MAX: usize = 50;
/// Most types in one write.
pub const SHOPPING_LINES_MAX: usize = 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ShoppingEntryId(pub Uuid);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ShoppingEntryKind {
    Build,
    Invention,
    Fit,
    /// Loose items; a workspace has at most one such entry.
    Items,
}

impl ShoppingEntryKind {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Build => "build",
            Self::Invention => "invention",
            Self::Fit => "fit",
            Self::Items => "items",
        }
    }

    /// Whether the user sets how many: a Build's runs are its own, and
    /// loose items have a quantity each.
    #[must_use]
    pub fn has_quantity(self) -> bool {
        matches!(self, Self::Invention | Self::Fit)
    }

    #[must_use]
    pub fn from_db(value: &str) -> Option<Self> {
        [Self::Build, Self::Invention, Self::Fit, Self::Items]
            .into_iter()
            .find(|kind| kind.as_str() == value)
    }
}

/// How many of a type one unit of an entry needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShoppingLine {
    pub type_id: i64,
    pub quantity: u64,
}

/// A line of an entry on the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShoppingEntryLine {
    pub type_id: i64,
    pub quantity: u64,
    /// When the need appeared: each loose item has its own time, any other
    /// entry's lines share the entry's.
    pub added_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShoppingEntry {
    pub id: ShoppingEntryId,
    pub kind: ShoppingEntryKind,
    /// Set for a Build entry only.
    pub build_id: Option<BuildId>,
    /// `None` for a fit entry whose fit was deleted; its lines stay.
    pub fit_id: Option<FitId>,
    pub label: String,
    /// Attempts or ships; 1 for Builds and items.
    pub quantity: u64,
    pub added_at: DateTime<Utc>,
    /// Per unit of `quantity`; empty for a Build, which is projected.
    pub lines: Vec<ShoppingEntryLine>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShoppingListSettings {
    /// `None` for the workspace's default market.
    pub market: Option<MarketScope>,
    pub include_epics: bool,
}

impl Default for ShoppingListSettings {
    fn default() -> Self {
        Self {
            market: None,
            include_epics: true,
        }
    }
}

/// An invention or fit to put on the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewShoppingEntry {
    pub label: String,
    pub quantity: u64,
    pub lines: Vec<ShoppingLine>,
}

impl NewShoppingEntry {
    /// Trims the label and checks it, the quantity and the lines.
    pub fn validated(self) -> Result<Self, StoreError> {
        let label = self.label.trim().to_string();
        let length = label.chars().count();
        if length == 0 || length > SHOPPING_LABEL_MAX {
            return Err(StoreError::Validation(format!(
                "label must be 1 to {SHOPPING_LABEL_MAX} characters"
            )));
        }
        Ok(Self {
            label,
            quantity: validated_quantity(self.quantity)?,
            lines: validated_lines(self.lines)?,
        })
    }
}

/// An entry's quantity (attempts or ships).
pub fn validated_quantity(quantity: u64) -> Result<u64, StoreError> {
    within(quantity, SHOPPING_QUANTITY_MAX)
}

/// One line's quantity.
pub fn validated_line_quantity(quantity: u64) -> Result<u64, StoreError> {
    within(quantity, SHOPPING_LINE_MAX)
}

fn within(quantity: u64, max: u64) -> Result<u64, StoreError> {
    if quantity == 0 || quantity > max {
        return Err(StoreError::Validation(format!(
            "quantity must be 1 to {max}"
        )));
    }
    Ok(quantity)
}

/// Checks the lines and adds up repeated types, by type.
pub fn validated_lines(lines: Vec<ShoppingLine>) -> Result<Vec<ShoppingLine>, StoreError> {
    if lines.is_empty() || lines.len() > SHOPPING_LINES_MAX {
        return Err(StoreError::Validation(format!(
            "send 1 to {SHOPPING_LINES_MAX} items"
        )));
    }
    let mut by_type: BTreeMap<i64, u64> = BTreeMap::new();
    for line in lines {
        if line.type_id <= 0 {
            return Err(StoreError::Validation("typeId must be positive".into()));
        }
        let total = by_type.entry(line.type_id).or_default();
        *total =
            validated_line_quantity(total.saturating_add(validated_line_quantity(line.quantity)?))?;
    }
    Ok(by_type
        .into_iter()
        .map(|(type_id, quantity)| ShoppingLine { type_id, quantity })
        .collect())
}

/// The error for setting the quantity of an entry that has none.
#[must_use]
pub fn fixed_quantity() -> StoreError {
    StoreError::Validation("this entry's quantity can't be changed".to_string())
}

/// Every method is scoped to the workspace: another workspace's entry,
/// Build or fit is `NotFound`.
#[async_trait]
pub trait ShoppingListRepository: Send + Sync {
    /// The defaults when nothing was saved.
    async fn shopping_settings(
        &self,
        workspace_id: WorkspaceId,
    ) -> Result<ShoppingListSettings, StoreError>;

    async fn save_shopping_settings(
        &self,
        workspace_id: WorkspaceId,
        settings: ShoppingListSettings,
    ) -> Result<(), StoreError>;

    /// The entries that count, oldest first, then by id. A Build that a
    /// non-canceled Epic was created from after it was added is left out:
    /// the Epic's own demand has replaced it.
    async fn shopping_entries(
        &self,
        workspace_id: WorkspaceId,
    ) -> Result<Vec<ShoppingEntry>, StoreError>;

    /// Puts a root Build on the list. One already there is added anew: it
    /// counts from now, also when an Epic had replaced it.
    /// `Validation` for a Build inside another plan, or past
    /// [`SHOPPING_BUILDS_MAX`].
    async fn add_shopping_build(
        &self,
        workspace_id: WorkspaceId,
        build_id: BuildId,
    ) -> Result<ShoppingEntryId, StoreError>;

    /// Adds a fit. One already there takes the new label and lines, and
    /// its quantity grows by the new one. `Validation` when that passes
    /// [`SHOPPING_QUANTITY_MAX`].
    async fn add_shopping_fit(
        &self,
        workspace_id: WorkspaceId,
        fit_id: FitId,
        entry: NewShoppingEntry,
    ) -> Result<ShoppingEntryId, StoreError>;

    /// Always a new entry.
    async fn add_shopping_invention(
        &self,
        workspace_id: WorkspaceId,
        entry: NewShoppingEntry,
    ) -> Result<ShoppingEntryId, StoreError>;

    /// Adds to the loose items' quantities. `Validation` when one passes
    /// [`SHOPPING_LINE_MAX`].
    async fn add_shopping_items(
        &self,
        workspace_id: WorkspaceId,
        lines: Vec<ShoppingLine>,
    ) -> Result<(), StoreError>;

    /// Sets one loose item's quantity; 0 removes it.
    async fn set_shopping_item(
        &self,
        workspace_id: WorkspaceId,
        type_id: i64,
        quantity: u64,
    ) -> Result<(), StoreError>;

    /// `Validation` for a Build or the loose items.
    async fn set_shopping_quantity(
        &self,
        workspace_id: WorkspaceId,
        id: ShoppingEntryId,
        quantity: u64,
    ) -> Result<(), StoreError>;

    async fn remove_shopping_entry(
        &self,
        workspace_id: WorkspaceId,
        id: ShoppingEntryId,
    ) -> Result<(), StoreError>;

    /// Removes every entry; the settings stay.
    async fn clear_shopping_list(&self, workspace_id: WorkspaceId) -> Result<(), StoreError>;

    /// The connected characters' personal buys of `type_ids` from `since`
    /// on, newest first: those `recorded` in Inventory, or those that aren't.
    async fn market_purchases(
        &self,
        workspace_id: WorkspaceId,
        type_ids: &[i64],
        since: DateTime<Utc>,
        recorded: bool,
    ) -> Result<Vec<ShoppingPurchase>, StoreError>;

    /// Every connected character, by name.
    async fn trade_syncs(
        &self,
        workspace_id: WorkspaceId,
    ) -> Result<Vec<CharacterTradeSync>, StoreError>;
}

/// What one Epic or entry needs of a type, and the stock it was given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShoppingDemand {
    pub type_id: i64,
    pub needed: u64,
    pub from_stock: u64,
    /// Meant to be produced, but no Build exists for it yet.
    pub no_build_yet: bool,
    /// When this need appeared.
    pub since: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShoppingSourceId {
    Epic(OrderId),
    Entry(ShoppingEntryId),
}

/// One Epic or entry with its demand, at most one per type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShoppingSource {
    pub id: ShoppingSourceId,
    pub label: String,
    pub demands: Vec<ShoppingDemand>,
}

impl ShoppingSource {
    /// Types its own demand exceeds the stock it was given.
    #[must_use]
    pub fn short_items(&self) -> usize {
        self.demands
            .iter()
            .filter(|demand| demand.needed > demand.from_stock)
            .count()
    }
}

/// The owner's stock that no Epic has reserved.
#[must_use]
pub fn shopping_pool(facts: &RunwayFacts, owner_id: OwnerId) -> PlanningInventory {
    PlanningInventory::seed_free(
        facts
            .pools
            .iter()
            .filter(|pool| pool.owner_id == owner_id)
            .map(|pool| (pool.type_id, pool.on_hand, pool.active_reserved)),
    )
}

/// The owner's open Epics, oldest first, drawing what they claim from
/// `pool`. Run it even when Epics are hidden: they still get stock first.
#[must_use]
pub fn epic_sources(
    facts: &RunwayFacts,
    owner_id: OwnerId,
    pool: &mut PlanningInventory,
) -> Vec<ShoppingSource> {
    let demands = runway_epic_demands(facts);
    let mut epics: Vec<_> = facts
        .epics
        .iter()
        .filter(|epic| epic.owner_id == owner_id)
        .collect();
    epics.sort_by_key(|epic| (epic.created_at, epic.order_id.0));
    epics
        .into_iter()
        .filter_map(|epic| {
            let demands: Vec<_> = demands
                .iter()
                .filter(|demand| demand.order_id == epic.order_id)
                .map(|demand| {
                    pool.take(demand.type_id, demand.free_claimed);
                    ShoppingDemand {
                        type_id: demand.type_id,
                        needed: demand.outstanding,
                        from_stock: demand.outstanding - demand.short,
                        no_build_yet: false,
                        since: epic.created_at,
                    }
                })
                .collect();
            (!demands.is_empty()).then(|| ShoppingSource {
                id: ShoppingSourceId::Epic(epic.order_id),
                label: epic.display_name.clone(),
                demands,
            })
        })
        .collect()
}

/// An entry's lines times its quantity, met from `pool`. Loose items come on
/// top of the stock already there: all they take is what was bought since they
/// were added, from the `recorded` purchases.
#[must_use]
pub fn line_demands(
    entry: &ShoppingEntry,
    recorded: &[ShoppingPurchase],
    pool: &mut PlanningInventory,
) -> Vec<ShoppingDemand> {
    entry
        .lines
        .iter()
        .map(|line| {
            let needed = line.quantity.saturating_mul(entry.quantity);
            let usable = match entry.kind {
                ShoppingEntryKind::Items => recorded
                    .iter()
                    .filter(|buy| buy.type_id == line.type_id && buy.transacted_at >= line.added_at)
                    .fold(0u64, |sum, buy| sum.saturating_add(buy.quantity))
                    .min(needed),
                _ => needed,
            };
            ShoppingDemand {
                type_id: line.type_id,
                needed,
                from_stock: pool.take(line.type_id, usable),
                no_build_yet: false,
                since: line.added_at,
            }
        })
        .collect()
}

/// The leaf demand of a projected Build added at `since`, one per type.
#[must_use]
pub fn build_demands(sources: &[MaterialSource], since: DateTime<Utc>) -> Vec<ShoppingDemand> {
    let mut by_type: BTreeMap<i64, ShoppingDemand> = BTreeMap::new();
    for source in sources {
        let demand = by_type.entry(source.type_id).or_insert(ShoppingDemand {
            type_id: source.type_id,
            needed: 0,
            from_stock: 0,
            no_build_yet: false,
            since,
        });
        demand.needed = demand.needed.saturating_add(source.required_quantity);
        demand.from_stock = demand.from_stock.saturating_add(source.allocated_quantity);
        demand.no_build_yet |= source.provisional;
    }
    by_type.into_values().collect()
}

/// What one source needs of an item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShoppingItemSource {
    pub id: ShoppingSourceId,
    pub label: String,
    pub needed: u64,
    pub from_stock: u64,
    pub no_build_yet: bool,
}

/// One type across every source:
/// `needed = from_stock + bought + on_order + to_buy`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShoppingItem {
    pub type_id: i64,
    pub needed: u64,
    pub from_stock: u64,
    /// Bought but not in Inventory yet; 0 until [`ShoppingItem::cover`].
    pub bought: u64,
    /// In open buy orders; 0 until [`ShoppingItem::cover`].
    pub on_order: u64,
    pub to_buy: u64,
    /// When the first source needed it.
    pub since: DateTime<Utc>,
    pub sources: Vec<ShoppingItemSource>,
}

/// Adds the sources up by type, in type order.
#[must_use]
pub fn shopping_items(sources: &[ShoppingSource]) -> Vec<ShoppingItem> {
    let mut by_type: BTreeMap<i64, ShoppingItem> = BTreeMap::new();
    for source in sources {
        for demand in &source.demands {
            let item = by_type.entry(demand.type_id).or_insert(ShoppingItem {
                type_id: demand.type_id,
                needed: 0,
                from_stock: 0,
                bought: 0,
                on_order: 0,
                to_buy: 0,
                since: demand.since,
                sources: Vec::new(),
            });
            item.needed = item.needed.saturating_add(demand.needed);
            item.from_stock = item.from_stock.saturating_add(demand.from_stock);
            item.since = item.since.min(demand.since);
            item.sources.push(ShoppingItemSource {
                id: source.id,
                label: source.label.clone(),
                needed: demand.needed,
                from_stock: demand.from_stock,
                no_build_yet: demand.no_build_yet,
            });
        }
    }
    let mut items: Vec<_> = by_type.into_values().collect();
    for item in &mut items {
        item.cover(0, 0);
    }
    items
}

/// What buying from the sell orders on the market costs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShoppingEstimate {
    pub cost: Money,
    /// Not enough is for sale; `cost` covers only what is.
    pub partial: bool,
}

/// `None` when there is nothing to buy or nothing for sale.
pub fn shopping_estimate(
    orders: &[MarketOrderView],
    to_buy: u64,
) -> Result<Option<ShoppingEstimate>, MarketError> {
    if to_buy == 0 {
        return Ok(None);
    }
    let depth = calculate_market_depth(
        orders,
        MarketPricingPolicy::AcquireQuantityFromSellOrders,
        to_buy,
    )?;
    Ok((depth.covered_quantity > 0).then_some(ShoppingEstimate {
        cost: depth.total,
        partial: !depth.fully_covered,
    }))
}
