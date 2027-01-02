//! What the MCP `get_finances` tool reads beyond Finance analytics: wallet
//! changes by reason, single trades, and who the user trades with.

use chrono::{DateTime, NaiveDate, Utc};

use crate::{ConnectedCharacterId, Money};

/// Characters and UTC days, both days included.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerRange {
    /// Empty means every connected character.
    pub connection_ids: Vec<ConnectedCharacterId>,
    pub date_from: NaiveDate,
    pub date_to: NaiveDate,
}

/// Everything the wallet journal says moved ISK. It already contains the
/// market trades, so never add the two up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WalletChanges {
    pub reasons: Vec<WalletReason>,
    /// Transfers between the user's own characters, left out of `reasons`.
    pub own_transfers: WalletFlow,
    /// The first day on record; `None` without a journal, which isn't the
    /// same as no changes.
    pub available_from: Option<NaiveDate>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WalletReason {
    /// EVE's own name for it, such as `bounty_prizes`.
    pub ref_type: String,
    pub flow: WalletFlow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WalletFlow {
    pub isk_in: Money,
    /// Positive.
    pub isk_out: Money,
    pub entries: u64,
}

impl Default for WalletFlow {
    fn default() -> Self {
        Self {
            isk_in: Money::zero(),
            isk_out: Money::zero(),
            entries: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TradeQuery {
    pub range: LedgerRange,
    /// Only purchases or only sales.
    pub is_buy: Option<bool>,
    /// Part of the item's name, in any case.
    pub item: Option<String>,
    /// Part of the other side's name, in any case.
    pub partner: Option<String>,
    pub limit: u32,
}

/// The newest trades. The totals count every match, also beyond `limit`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TradePage {
    pub trades: Vec<Trade>,
    pub total: u64,
    pub sold: Money,
    pub bought: Money,
    /// The first trade on record of these characters, whatever the filters.
    pub earliest: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trade {
    pub item: String,
    pub is_buy: bool,
    pub quantity: u64,
    pub unit_price: Money,
    pub total: Money,
    pub traded_at: DateTime<Utc>,
    pub character: String,
    pub location: Option<String>,
    /// `None` while the name isn't known yet.
    pub partner: Option<String>,
    /// The other side is one of the user's own characters.
    pub own_trade: bool,
}

/// Ranked by ISK, without the user's own characters.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TradingPartners {
    pub customers: Vec<TradingPartner>,
    pub suppliers: Vec<TradingPartner>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TradingPartner {
    pub name: Option<String>,
    pub total: Money,
    pub trades: u64,
    pub last_traded_at: DateTime<Utc>,
}
