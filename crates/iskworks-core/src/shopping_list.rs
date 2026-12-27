//! The shopping list: a cart of what is left to buy.
//!
//! What a Build, Epic, fit or invention is missing is worked out once, when
//! it is added, and stays as it is until the user changes it. Each entry
//! remembers the stock it counted on, so the next one added can't count on
//! the same units ([`shopping_pool`]). The caller projects the Builds, which
//! needs repositories; everything here is pure apart from the storage port.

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
    Epic,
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
            Self::Epic => "epic",
            Self::Items => "items",
        }
    }

    #[must_use]
    pub fn from_db(value: &str) -> Option<Self> {
        [
            Self::Build,
            Self::Invention,
            Self::Fit,
            Self::Epic,
            Self::Items,
        ]
        .into_iter()
        .find(|kind| kind.as_str() == value)
    }
}

/// How many of a type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShoppingLine {
    pub type_id: i64,
    pub quantity: u64,
}

/// What an entry being added needs of a type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingLine {
    pub type_id: i64,
    /// Units to buy; 0 when stock covers the need.
    pub quantity: u64,
    /// Units of stock it counts on.
    pub from_stock: u64,
}

/// A line of an entry on the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShoppingEntryLine {
    pub type_id: i64,
    /// Units to buy, bought ones included; 0 when stock covered the need.
    pub quantity: u64,
    /// Units the user marked as bought, at most `quantity`.
    pub bought: u64,
    pub added_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShoppingEntry {
    pub id: ShoppingEntryId,
    pub kind: ShoppingEntryKind,
    /// `None` for a Build entry whose Build was deleted; its lines stay. The
    /// same goes for `fit_id` and `order_id`.
    pub build_id: Option<BuildId>,
    pub fit_id: Option<FitId>,
    pub order_id: Option<OrderId>,
    pub label: String,
    /// Times the Build was added, attempts or ships; 1 for Epics and items.
    pub quantity: u64,
    pub added_at: DateTime<Utc>,
    pub lines: Vec<ShoppingEntryLine>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ShoppingListSettings {
    /// `None` for the workspace's default market.
    pub market: Option<MarketScope>,
}

/// An invention or fit to put on the list, before stock is taken off.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewShoppingEntry {
    pub label: String,
    pub quantity: u64,
    /// Per unit of `quantity`.
    pub lines: Vec<ShoppingLine>,
}

/// What an entry is for. Adding the same Build, fit or Epic again adds to
/// its entry; invention always gets a new one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShoppingOrigin {
    Build(BuildId),
    Fit(FitId),
    Epic(OrderId),
    Invention,
}

/// An entry with its quantities worked out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShoppingAddition {
    pub origin: ShoppingOrigin,
    pub label: String,
    pub quantity: u64,
    pub lines: Vec<MissingLine>,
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

    /// Oldest first, then by id.
    async fn shopping_entries(
        &self,
        workspace_id: WorkspaceId,
    ) -> Result<Vec<ShoppingEntry>, StoreError>;

    /// The stock that Builds, fits and invention on the list count on, by
    /// type: what they took from stock and what was bought for them. Left
    /// out are loose items, which are for stock, and Epics, along with a
    /// Build that became an Epic after it was added: an Epic's claim on
    /// stock is known without the list.
    async fn shopping_claims(
        &self,
        workspace_id: WorkspaceId,
    ) -> Result<Vec<ShoppingLine>, StoreError>;

    /// Adds to the entry for the same Build, fit or Epic, or makes one.
    /// `Validation` when a total passes its limit, for a Build inside
    /// another plan, and for an Epic whose Build is on the list since before
    /// the Epic was made: that would list the same materials twice.
    async fn add_shopping_entry(
        &self,
        workspace_id: WorkspaceId,
        addition: ShoppingAddition,
    ) -> Result<(), StoreError>;

    /// Adds to the loose items' quantities. `Validation` when one passes
    /// [`SHOPPING_LINE_MAX`].
    async fn add_shopping_items(
        &self,
        workspace_id: WorkspaceId,
        lines: Vec<ShoppingLine>,
    ) -> Result<(), StoreError>;

    /// Sets how many of a type to buy for an entry. 0 takes it off, and the
    /// entry too when that was all it had.
    async fn set_shopping_line(
        &self,
        workspace_id: WorkspaceId,
        id: ShoppingEntryId,
        type_id: i64,
        quantity: u64,
    ) -> Result<(), StoreError>;

    /// Marks every unit of the types on the list now as bought, or none.
    async fn set_shopping_bought(
        &self,
        workspace_id: WorkspaceId,
        type_ids: &[i64],
        bought: bool,
    ) -> Result<(), StoreError>;

    async fn remove_shopping_entry(
        &self,
        workspace_id: WorkspaceId,
        id: ShoppingEntryId,
    ) -> Result<(), StoreError>;

    /// Removes every entry; the settings stay.
    async fn clear_shopping_list(&self, workspace_id: WorkspaceId) -> Result<(), StoreError>;

    /// The connected characters' personal buys of `type_ids` from `since`
    /// on that aren't in Inventory, newest first.
    async fn unrecorded_purchases(
        &self,
        workspace_id: WorkspaceId,
        type_ids: &[i64],
        since: DateTime<Utc>,
    ) -> Result<Vec<ShoppingPurchase>, StoreError>;

    /// Every connected character, by name.
    async fn trade_syncs(
        &self,
        workspace_id: WorkspaceId,
    ) -> Result<Vec<CharacterTradeSync>, StoreError>;
}

/// The owner's stock nothing has a claim on yet: without reservations, the
/// free stock open Epics get, and what the list counts on (`claims`). `adding`
/// is the Epic being added, whose own share stays in.
#[must_use]
pub fn shopping_pool(
    facts: &RunwayFacts,
    owner_id: OwnerId,
    claims: &[ShoppingLine],
    adding: Option<OrderId>,
) -> PlanningInventory {
    let mut pool = PlanningInventory::seed_free(
        facts
            .pools
            .iter()
            .filter(|pool| pool.owner_id == owner_id)
            .map(|pool| (pool.type_id, pool.on_hand, pool.active_reserved)),
    );
    for demand in runway_epic_demands(facts) {
        let owned = facts
            .epics
            .iter()
            .any(|epic| epic.order_id == demand.order_id && epic.owner_id == owner_id);
        if owned && adding != Some(demand.order_id) {
            pool.take(demand.type_id, demand.free_claimed);
        }
    }
    for claim in claims {
        pool.take(claim.type_id, claim.quantity);
    }
    pool
}

/// `quantity` times the `lines`, met from `pool`.
#[must_use]
pub fn missing_lines(
    lines: &[ShoppingLine],
    quantity: u64,
    pool: &mut PlanningInventory,
) -> Vec<MissingLine> {
    lines
        .iter()
        .map(|line| {
            let needed = line.quantity.saturating_mul(quantity);
            let from_stock = pool.take(line.type_id, needed);
            MissingLine {
                type_id: line.type_id,
                quantity: needed - from_stock,
                from_stock,
            }
        })
        .collect()
}

/// What a projected Build is missing, and all the stock the projection used:
/// `before` and `after` are the pool around it. That includes components in
/// stock that it would otherwise have to make.
#[must_use]
pub fn build_missing(
    sources: &[MaterialSource],
    before: &PlanningInventory,
    after: &PlanningInventory,
) -> Vec<MissingLine> {
    let mut by_type: BTreeMap<i64, (u64, u64)> = BTreeMap::new();
    for source in sources {
        let missing = source
            .required_quantity
            .saturating_sub(source.allocated_quantity);
        let line = by_type.entry(source.type_id).or_default();
        line.0 = line.0.saturating_add(missing);
    }
    for (type_id, used) in before.used_by(after) {
        by_type.entry(type_id).or_default().1 = used;
    }
    by_type
        .into_iter()
        .filter(|(_, (quantity, from_stock))| quantity + from_stock > 0)
        .map(|(type_id, (quantity, from_stock))| MissingLine {
            type_id,
            quantity,
            from_stock,
        })
        .collect()
}

/// What an open Epic is missing that isn't `listed` for it yet. There is only
/// one of an Epic, so adding it again adds just what is new.
#[must_use]
pub fn epic_missing(
    facts: &RunwayFacts,
    order_id: OrderId,
    listed: &[ShoppingEntryLine],
    pool: &mut PlanningInventory,
) -> Vec<MissingLine> {
    runway_epic_demands(facts)
        .into_iter()
        .filter(|demand| demand.order_id == order_id)
        .filter_map(|demand| {
            let needed = demand.free_claimed + demand.short;
            let from_stock = pool.take(demand.type_id, needed);
            let listed: u64 = listed
                .iter()
                .filter(|line| line.type_id == demand.type_id)
                .map(|line| line.quantity)
                .sum();
            let quantity = (needed - from_stock).saturating_sub(listed);
            // The Epic's claim on stock is known without the list.
            (quantity > 0).then_some(MissingLine {
                type_id: demand.type_id,
                quantity,
                from_stock: 0,
            })
        })
        .collect()
}

/// How many of an item one entry added.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShoppingItemSource {
    pub entry_id: ShoppingEntryId,
    pub label: String,
    pub quantity: u64,
}

/// One type across every entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShoppingItem {
    pub type_id: i64,
    /// Bought ones included.
    pub quantity: u64,
    pub bought: u64,
    /// When it was first added.
    pub since: DateTime<Utc>,
    pub sources: Vec<ShoppingItemSource>,
}

impl ShoppingItem {
    #[must_use]
    pub fn to_buy(&self) -> u64 {
        self.quantity.saturating_sub(self.bought)
    }
}

/// Adds the entries up by type, in type order.
#[must_use]
pub fn shopping_items(entries: &[ShoppingEntry]) -> Vec<ShoppingItem> {
    let mut by_type: BTreeMap<i64, ShoppingItem> = BTreeMap::new();
    for entry in entries {
        for line in entry.lines.iter().filter(|line| line.quantity > 0) {
            let item = by_type.entry(line.type_id).or_insert(ShoppingItem {
                type_id: line.type_id,
                quantity: 0,
                bought: 0,
                since: line.added_at,
                sources: Vec::new(),
            });
            item.quantity = item.quantity.saturating_add(line.quantity);
            item.bought = item.bought.saturating_add(line.bought);
            item.since = item.since.min(line.added_at);
            item.sources.push(ShoppingItemSource {
                entry_id: entry.id,
                label: entry.label.clone(),
                quantity: line.quantity,
            });
        }
    }
    by_type.into_values().collect()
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
