//! What has already been bought or ordered for the list, and the price that
//! would put a new buy order first.

use std::cmp::Reverse;
use std::collections::HashMap;

use rust_decimal::Decimal;

use super::*;
use crate::market_orders::{
    buy_order_reaches, next_price_step, BookOrder, CharacterMarketOrder, PriceDirection,
};
use crate::MarketOrderSide;

/// A market buy that isn't in Inventory: never recorded there, or its
/// recording was reverted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShoppingPurchase {
    /// The wallet transaction, as Finance refers to it.
    pub observation_id: Uuid,
    pub type_id: i64,
    pub character_name: String,
    pub quantity: u64,
    pub unit_price: Money,
    pub transacted_at: DateTime<Utc>,
}

/// How current one connected character's trades are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CharacterTradeSync {
    pub character_name: String,
    /// The character lets ISK Works read their market orders.
    pub orders_allowed: bool,
    /// `None` until the first successful sync.
    pub orders_synced_at: Option<DateTime<Utc>>,
    pub purchases_synced_at: Option<DateTime<Utc>>,
}

impl ShoppingItem {
    /// Whether `purchase` may be for this item: one from before anything
    /// needed it was for something else.
    #[must_use]
    pub fn counts(&self, purchase: &ShoppingPurchase) -> bool {
        purchase.type_id == self.type_id && purchase.transacted_at >= self.since
    }

    /// Takes what was bought, then what is on order, off what is missing.
    /// Neither covers more than that, so the parts always add up to `needed`.
    pub fn cover(&mut self, bought: u64, on_order: u64) {
        let missing = self.needed.saturating_sub(self.from_stock);
        self.bought = bought.min(missing);
        self.on_order = on_order.min(missing - self.bought);
        self.to_buy = missing - self.bought - self.on_order;
    }
}

/// The station or structure a buy order would be placed at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuyLocation {
    pub location_id: i64,
    /// `None` when ISK Works doesn't know the location.
    pub solar_system_id: Option<i64>,
    /// Jumps to the systems around it; `None` without stargate data.
    pub jump_distances: Option<HashMap<i64, u8>>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ShoppingBuyPrice {
    /// One step above the best competing buy order. `None` when there is
    /// none, or when an own order already leads.
    pub suggested: Option<Money>,
    pub own_order_leads: bool,
}

/// Where a new buy order for one type stands at `at`. `book` is the type's
/// orders in the whole region, since a buy order can reach other stations;
/// `own` are the workspace's open orders for it, which never compete. An
/// order whose reach can't be worked out is left out.
#[must_use]
pub fn shopping_buy_price(
    book: &[BookOrder],
    own: &[&CharacterMarketOrder],
    at: &BuyLocation,
) -> ShoppingBuyPrice {
    // The higher price is served first, then the older order.
    type Rank = (Decimal, Reverse<DateTime<Utc>>);
    let is_own = |order: &BookOrder| own.iter().any(|own| own.order_id == order.order_id);
    let reaching = |order: &&BookOrder| {
        order.side == MarketOrderSide::Buy
            && buy_order_reaches(
                order,
                at.location_id,
                at.solar_system_id,
                at.jump_distances.as_ref(),
            ) == Some(true)
    };
    let rank = |order: &BookOrder| -> Rank { (order.price, Reverse(order.issued_at)) };

    let competitor = book
        .iter()
        .filter(reaching)
        .filter(|order| !is_own(order))
        .map(rank)
        .max();
    // The book is newer than the character sync, so its copy of an own
    // order wins. One the book doesn't list yet only counts at `at` itself.
    let unlisted = own
        .iter()
        .filter(|own| own.side == MarketOrderSide::Buy && own.location_id == at.location_id)
        .filter(|own| !book.iter().any(|order| order.order_id == own.order_id))
        .map(|own| (own.price, Reverse(own.issued_at)));
    let best_own = book
        .iter()
        .filter(reaching)
        .filter(|order| is_own(order))
        .map(rank)
        .chain(unlisted)
        .max();

    let own_order_leads = best_own.is_some_and(|own| competitor.is_none_or(|other| own >= other));
    ShoppingBuyPrice {
        suggested: competitor
            .filter(|_| !own_order_leads)
            .and_then(|(price, _)| next_price_step(price, PriceDirection::Up))
            .map(Money),
        own_order_leads,
    }
}
