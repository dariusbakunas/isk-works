//! The shopping list. Adding a Build, Epic, fit or invention works out what it
//! is missing right then; reading the list only adds up what was stored and
//! prices it in the list's market. The arithmetic is
//! `iskworks_core::shopping_list`.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use chrono::{DateTime, Utc};
use iskworks_core::build_materials::PlanningInventory;
use iskworks_core::fitting::{fit_needs, FitId, FitRepository};
use iskworks_core::industry::BuildMaterialsProjectionOutcome;
use iskworks_core::market_orders::{
    BookOrder, CharacterMarketOrderRepository, JumpGraph, WorkspaceMarketOrder,
};
use iskworks_core::order::OrderId;
use iskworks_core::shopping_list::{
    build_missing, epic_missing, missing_lines, shopping_buy_price, shopping_estimate,
    shopping_items, shopping_pool, validated_line_quantity, validated_lines, BuyLocation,
    CharacterTradeSync, MissingLine, NewShoppingEntry, ShoppingAddition, ShoppingBuyPrice,
    ShoppingEntry, ShoppingEntryId, ShoppingEntryKind, ShoppingItem, ShoppingItemSource,
    ShoppingLine, ShoppingListRepository, ShoppingListSettings, ShoppingOrigin, ShoppingPurchase,
    SHOPPING_LABEL_MAX,
};
use iskworks_core::{
    material_category, BuildId, FacilityError, IndustryError, IndustryRepository, IndustryService,
    InventoryError, InventoryRunwayRepository, MarketError, MarketLocationClassification,
    MarketOrderSide, MarketOrderView, MarketRepository, MarketScope, MaterialCategory, Money,
    OwnerId, RunwayFacts, StoreError, WorkspaceId,
};
use iskworks_sde::{SdeError, SdeReadRepository};
use rust_decimal::Decimal;
use serde::Serialize;

mod items;
use items::synced;

#[derive(Debug, thiserror::Error)]
pub enum ShoppingListError {
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Inventory(#[from] InventoryError),
    #[error(transparent)]
    Industry(#[from] IndustryError),
    #[error(transparent)]
    Market(#[from] MarketError),
    #[error(transparent)]
    Sde(#[from] SdeError),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShoppingMarketView {
    #[serde(flatten)]
    pub scope: MarketScope,
    pub name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShoppingEntryView {
    pub id: ShoppingEntryId,
    pub kind: ShoppingEntryKind,
    pub label: String,
    pub quantity: u64,
    pub build_id: Option<BuildId>,
    pub fit_id: Option<FitId>,
    pub order_id: Option<OrderId>,
    pub added_at: DateTime<Utc>,
    /// Types it added that aren't all bought.
    pub items_to_buy: usize,
    /// Types it added at all; 0 when stock covered everything.
    pub items: usize,
}

/// How many of an item one entry added.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShoppingItemSourceView {
    pub entry_id: ShoppingEntryId,
    pub label: String,
    pub quantity: u64,
}

/// A Build on the list and how many times it was added.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ListedBuildView {
    pub build_id: BuildId,
    pub quantity: u64,
}

/// An open buy order of one of the workspace's characters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShoppingOrderView {
    pub order_id: i64,
    pub character_name: String,
    pub location_name: Option<String>,
    pub price: Money,
    pub volume_remain: u64,
}

/// A buy that isn't in Inventory yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShoppingPurchaseView {
    /// The wallet transaction, as Finance refers to it.
    pub observation_id: uuid::Uuid,
    pub character_name: String,
    pub quantity: u64,
    pub unit_price: Money,
    pub transacted_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShoppingItemView {
    pub type_id: i64,
    pub name: String,
    pub category: MaterialCategory,
    /// Bought ones included.
    pub quantity: u64,
    /// What the user marked as bought.
    pub bought: u64,
    pub to_buy: u64,
    pub unit_volume_m3: Option<Decimal>,
    /// Buying `to_buy` from sell orders; `None` when none are known.
    pub estimated_cost: Option<Money>,
    /// Fewer are for sale than that: the cost covers only those.
    pub partial_estimate: bool,
    /// What a new buy order at the list's station or structure would need
    /// to come first. `None` when an own order leads, no other order
    /// competes, or the market is a whole region.
    pub suggested_buy_price: Option<Money>,
    pub own_order_leads: bool,
    pub sources: Vec<ShoppingItemSourceView>,
    /// Every open buy order for it. They don't change `to_buy`.
    pub orders: Vec<ShoppingOrderView>,
    /// Buys since it was put on the list, newest first. They don't change
    /// `to_buy`.
    pub purchases: Vec<ShoppingPurchaseView>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShoppingTotalsView {
    pub items_to_buy: usize,
    pub estimated_cost: Money,
    pub volume_m3: Decimal,
    /// Items to buy with no estimate; left out of `estimated_cost`.
    pub unpriced_count: usize,
}

/// How current the orders and purchases are. Each time is the character's
/// that synced longest ago; `None` when none has.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShoppingSyncedView {
    pub orders: Option<DateTime<Utc>>,
    pub transactions: Option<DateTime<Utc>>,
    /// Characters whose orders aren't shown, because they never allowed
    /// ISK Works to read them.
    pub orders_not_allowed: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShoppingListView {
    pub market: ShoppingMarketView,
    pub entries: Vec<ShoppingEntryView>,
    pub items: Vec<ShoppingItemView>,
    pub totals: ShoppingTotalsView,
    pub synced: ShoppingSyncedView,
}

pub struct ShoppingListService {
    list: Arc<dyn ShoppingListRepository>,
    runway: Arc<dyn InventoryRunwayRepository>,
    industry: IndustryService,
    builds: Arc<dyn IndustryRepository>,
    sde: Arc<dyn SdeReadRepository>,
    market: Arc<dyn MarketRepository>,
    fits: Option<Arc<dyn FitRepository>>,
    orders: Option<Arc<dyn CharacterMarketOrderRepository>>,
}

/// The characters' trades, shown next to the items.
struct Trades {
    buy_orders: Vec<WorkspaceMarketOrder>,
    syncs: Vec<CharacterTradeSync>,
}

impl ShoppingListService {
    #[must_use]
    pub fn new(
        list: Arc<dyn ShoppingListRepository>,
        runway: Arc<dyn InventoryRunwayRepository>,
        industry: Arc<dyn IndustryRepository>,
        sde: Arc<dyn SdeReadRepository>,
        market: Arc<dyn MarketRepository>,
    ) -> Self {
        Self {
            list,
            runway,
            industry: IndustryService::new(industry.clone(), sde.clone()).quantities_only(),
            builds: industry,
            sde,
            market,
            fits: None,
            orders: None,
        }
    }

    /// Shows the characters' own open buy orders.
    #[must_use]
    pub fn with_orders(mut self, orders: Arc<dyn CharacterMarketOrderRepository>) -> Self {
        self.orders = Some(orders);
        self
    }

    #[must_use]
    pub fn with_fits(mut self, fits: Arc<dyn FitRepository>) -> Self {
        self.fits = Some(fits);
        self
    }

    /// The whole list, as it was put together.
    pub async fn view(
        &self,
        workspace_id: WorkspaceId,
        default_market: MarketScope,
    ) -> Result<ShoppingListView, ShoppingListError> {
        let (settings, entries, trades) = tokio::try_join!(
            async { Ok(self.list.shopping_settings(workspace_id).await?) },
            async { Ok(self.list.shopping_entries(workspace_id).await?) },
            self.trades(workspace_id),
        )?;
        let market = settings.market.unwrap_or(default_market);
        let (items, name) = tokio::try_join!(
            self.item_views(workspace_id, market, shopping_items(&entries), &trades),
            self.market_name(workspace_id, market),
        )?;
        Ok(ShoppingListView {
            market: ShoppingMarketView {
                scope: market,
                name,
            },
            entries: entries.into_iter().map(entry_view).collect(),
            totals: totals(&items)?,
            items,
            synced: synced(trades.syncs),
        })
    }

    pub async fn listed_builds(
        &self,
        workspace_id: WorkspaceId,
    ) -> Result<Vec<ListedBuildView>, ShoppingListError> {
        let entries = self.list.shopping_entries(workspace_id).await?;
        Ok(entries
            .iter()
            .filter_map(|entry| {
                entry.build_id.map(|build_id| ListedBuildView {
                    build_id,
                    quantity: entry.quantity,
                })
            })
            .collect())
    }

    async fn trades(&self, workspace_id: WorkspaceId) -> Result<Trades, ShoppingListError> {
        let (mut buy_orders, syncs) = tokio::try_join!(
            async {
                match &self.orders {
                    Some(orders) => orders.open_market_orders(workspace_id).await,
                    None => Ok(Vec::new()),
                }
            },
            self.list.trade_syncs(workspace_id),
        )?;
        buy_orders
            .retain(|row| row.order.side == MarketOrderSide::Buy && !row.order.is_corporation);
        Ok(Trades { buy_orders, syncs })
    }

    /// The stock that nothing on the list and no other open Epic counts on.
    async fn pool(
        &self,
        workspace_id: WorkspaceId,
        owner_id: OwnerId,
        adding: Option<OrderId>,
    ) -> Result<(RunwayFacts, PlanningInventory), ShoppingListError> {
        let (facts, claims) = tokio::try_join!(
            async { Ok::<_, ShoppingListError>(self.runway.runway_facts(workspace_id).await?) },
            async { Ok(self.list.shopping_claims(workspace_id).await?) },
        )?;
        let pool = shopping_pool(&facts, owner_id, &claims, adding);
        Ok((facts, pool))
    }

    /// Stores the entry and returns how many types it is missing.
    async fn add(
        &self,
        workspace_id: WorkspaceId,
        origin: ShoppingOrigin,
        label: &str,
        quantity: u64,
        lines: Vec<MissingLine>,
    ) -> Result<usize, ShoppingListError> {
        let missing = lines.iter().filter(|line| line.quantity > 0).count();
        let addition = ShoppingAddition {
            origin,
            label: label.chars().take(SHOPPING_LABEL_MAX).collect(),
            quantity,
            lines,
        };
        self.list.add_shopping_entry(workspace_id, addition).await?;
        Ok(missing)
    }

    /// What a Build is missing, or why that can't be worked out.
    async fn build_lines(
        &self,
        workspace_id: WorkspaceId,
        owner_id: OwnerId,
        build_id: BuildId,
    ) -> Result<Vec<MissingLine>, ShoppingListError> {
        let (_, before) = self.pool(workspace_id, owner_id, None).await?;
        let mut after = before.clone();
        let outcome = match self
            .project(workspace_id, owner_id, build_id, &mut after)
            .await
        {
            Ok(Some(outcome)) => outcome,
            Ok(None) => return Err(unplannable("it has no saved plan yet")),
            Err(IndustryError::BuildNotFound) => return Err(StoreError::NotFound.into()),
            Err(error) if is_internal(&error) => return Err(error.into()),
            Err(error) => return Err(unplannable(&error.to_string())),
        };
        Err(unplannable(match outcome {
            BuildMaterialsProjectionOutcome::Complete(aggregate) => {
                return Ok(build_missing(&aggregate.sources, &before, &after));
            }
            BuildMaterialsProjectionOutcome::Incomplete { missing_nodes } => {
                tracing::warn!(?build_id, ?missing_nodes, "shopping list: incomplete plan");
                "part of its plan was never saved"
            }
            BuildMaterialsProjectionOutcome::MixedOwnerTree { node } => {
                tracing::error!(?build_id, ?node, "shopping list: plan spans owners");
                "its production plan is invalid"
            }
            BuildMaterialsProjectionOutcome::CanonicalGraphInvalid { error } => {
                tracing::warn!(?build_id, %error, "shopping list: invalid plan");
                "its production plan is invalid"
            }
        }))
    }

    async fn project(
        &self,
        workspace_id: WorkspaceId,
        owner_id: OwnerId,
        build_id: BuildId,
        pool: &mut PlanningInventory,
    ) -> Result<Option<BuildMaterialsProjectionOutcome>, IndustryError> {
        let build = self.builds.get_build(workspace_id, build_id).await?;
        let Some(mut command) = self
            .industry
            .reconstruct_preview_command(workspace_id, &build)
            .await?
        else {
            return Ok(None);
        };
        command.build_id = Some(build_id);
        let projection = self
            .industry
            .project_build_materials(workspace_id, owner_id, &command, pool, Utc::now(), false)
            .await?;
        Ok(Some(projection.outcome))
    }

    async fn market_name(
        &self,
        workspace_id: WorkspaceId,
        market: MarketScope,
    ) -> Result<Option<String>, ShoppingListError> {
        Ok(match market.location_id {
            Some(location_id) => self
                .market
                .resolve_order_location_names(workspace_id, &[location_id])
                .await?
                .remove(&location_id),
            None => self
                .sde
                .list_regions()
                .await?
                .into_iter()
                .find(|region| region.region_id == market.region_id)
                .map(|region| region.region_name),
        })
    }

    /// Adds what one more of a root Build is missing right now, at its saved
    /// runs. Like the other adds, returns how many types that is.
    pub async fn add_build(
        &self,
        workspace_id: WorkspaceId,
        owner_id: OwnerId,
        build_id: BuildId,
    ) -> Result<usize, ShoppingListError> {
        let lines = self.build_lines(workspace_id, owner_id, build_id).await?;
        let name = self.builds.get_build(workspace_id, build_id).await?.name;
        let origin = ShoppingOrigin::Build(build_id);
        self.add(workspace_id, origin, &name, 1, lines).await
    }

    /// Adds what an open Epic is missing right now and isn't listed for it.
    pub async fn add_epic(
        &self,
        workspace_id: WorkspaceId,
        owner_id: OwnerId,
        order_id: OrderId,
    ) -> Result<usize, ShoppingListError> {
        let (facts, mut pool) = self.pool(workspace_id, owner_id, Some(order_id)).await?;
        let epic = facts
            .epics
            .iter()
            .find(|epic| epic.order_id == order_id && epic.owner_id == owner_id)
            .ok_or(StoreError::NotFound)?;
        let entries = self.list.shopping_entries(workspace_id).await?;
        let listed = entries
            .iter()
            .find(|entry| entry.order_id == Some(order_id))
            .map_or(&[][..], |entry| &entry.lines);
        let lines = epic_missing(&facts, order_id, listed, &mut pool);
        if lines.is_empty() {
            return Ok(0);
        }
        let origin = ShoppingOrigin::Epic(order_id);
        self.add(workspace_id, origin, &epic.display_name, 1, lines)
            .await
    }

    /// `ships` of a saved fit: hull, modules, drones and cargo. Loaded
    /// charges are left out, as a fit doesn't say how many it takes.
    pub async fn add_fit(
        &self,
        workspace_id: WorkspaceId,
        owner_id: OwnerId,
        fit_id: FitId,
        ships: u64,
    ) -> Result<usize, ShoppingListError> {
        let fits = self
            .fits
            .as_ref()
            .ok_or_else(|| StoreError::Persistence("Fits are unavailable.".to_string()))?;
        let fit = fits
            .fit(workspace_id, fit_id)
            .await?
            .ok_or(StoreError::NotFound)?;
        let hull = self
            .sde
            .type_names(&[fit.ship_type_id])
            .await?
            .remove(&fit.ship_type_id);
        let name = fit.name.trim();
        let label = hull.map_or_else(|| name.to_string(), |hull| format!("{hull} · {name}"));
        let entry = NewShoppingEntry {
            label: label.chars().take(SHOPPING_LABEL_MAX).collect(),
            quantity: ships,
            lines: fit_needs(&fit.input())
                .into_iter()
                .map(|(type_id, quantity)| ShoppingLine {
                    type_id,
                    quantity: u64::from(quantity),
                })
                .collect(),
        }
        .validated()?;
        self.add_needs(workspace_id, owner_id, ShoppingOrigin::Fit(fit_id), entry)
            .await
    }

    async fn add_needs(
        &self,
        workspace_id: WorkspaceId,
        owner_id: OwnerId,
        origin: ShoppingOrigin,
        entry: NewShoppingEntry,
    ) -> Result<usize, ShoppingListError> {
        let (_, mut pool) = self.pool(workspace_id, owner_id, None).await?;
        let lines = missing_lines(&entry.lines, entry.quantity, &mut pool);
        self.add(workspace_id, origin, &entry.label, entry.quantity, lines)
            .await
    }

    /// Invention: `entry.lines` are per attempt.
    pub async fn add_invention(
        &self,
        workspace_id: WorkspaceId,
        owner_id: OwnerId,
        entry: NewShoppingEntry,
    ) -> Result<usize, ShoppingListError> {
        let entry = entry.validated()?;
        self.check_types(&entry.lines).await?;
        self.add_needs(workspace_id, owner_id, ShoppingOrigin::Invention, entry)
            .await
    }

    pub async fn add_items(
        &self,
        workspace_id: WorkspaceId,
        lines: Vec<ShoppingLine>,
    ) -> Result<(), ShoppingListError> {
        let lines = validated_lines(lines)?;
        self.check_types(&lines).await?;
        Ok(self.list.add_shopping_items(workspace_id, lines).await?)
    }

    /// Sets how many of a type to buy for an entry; 0 takes it off.
    pub async fn set_line(
        &self,
        workspace_id: WorkspaceId,
        id: ShoppingEntryId,
        type_id: i64,
        quantity: u64,
    ) -> Result<(), ShoppingListError> {
        if quantity > 0 {
            validated_line_quantity(quantity)?;
        }
        Ok(self
            .list
            .set_shopping_line(workspace_id, id, type_id, quantity)
            .await?)
    }

    /// Marks everything listed of the types as bought, or not bought.
    pub async fn set_bought(
        &self,
        workspace_id: WorkspaceId,
        type_ids: &[i64],
        bought: bool,
    ) -> Result<(), ShoppingListError> {
        Ok(self
            .list
            .set_shopping_bought(workspace_id, type_ids, bought)
            .await?)
    }

    pub async fn save_settings(
        &self,
        workspace_id: WorkspaceId,
        settings: ShoppingListSettings,
    ) -> Result<(), ShoppingListError> {
        Ok(self
            .list
            .save_shopping_settings(workspace_id, settings)
            .await?)
    }

    pub async fn remove_entry(
        &self,
        workspace_id: WorkspaceId,
        id: ShoppingEntryId,
    ) -> Result<(), ShoppingListError> {
        Ok(self.list.remove_shopping_entry(workspace_id, id).await?)
    }

    pub async fn clear(&self, workspace_id: WorkspaceId) -> Result<(), ShoppingListError> {
        Ok(self.list.clear_shopping_list(workspace_id).await?)
    }

    async fn check_types(&self, lines: &[ShoppingLine]) -> Result<(), ShoppingListError> {
        let type_ids: BTreeSet<i64> = lines.iter().map(|line| line.type_id).collect();
        let known = self
            .sde
            .type_names(&type_ids.iter().copied().collect::<Vec<_>>())
            .await?;
        match type_ids.iter().find(|id| !known.contains_key(id)) {
            Some(unknown) => {
                Err(StoreError::Validation(format!("unknown item type {unknown}")).into())
            }
            None => Ok(()),
        }
    }
}

fn unplannable(reason: &str) -> ShoppingListError {
    StoreError::Validation(format!("this Build can't be planned: {reason}")).into()
}

/// Whether the error is ours rather than something about the Build's plan.
fn is_internal(error: &IndustryError) -> bool {
    matches!(
        error,
        IndustryError::Persistence(_)
            | IndustryError::StaticData(_)
            | IndustryError::Market(MarketError::Persistence(_))
            | IndustryError::Facility(FacilityError::Persistence(_))
    )
}

fn entry_view(entry: ShoppingEntry) -> ShoppingEntryView {
    let items = entry.lines.iter().filter(|line| line.quantity > 0);
    ShoppingEntryView {
        items: items.clone().count(),
        items_to_buy: items.filter(|line| line.bought < line.quantity).count(),
        id: entry.id,
        kind: entry.kind,
        label: entry.label,
        quantity: entry.quantity,
        build_id: entry.build_id,
        fit_id: entry.fit_id,
        order_id: entry.order_id,
        added_at: entry.added_at,
    }
}

fn totals(items: &[ShoppingItemView]) -> Result<ShoppingTotalsView, IndustryError> {
    let mut totals = ShoppingTotalsView {
        items_to_buy: 0,
        estimated_cost: Money::zero(),
        volume_m3: Decimal::ZERO,
        unpriced_count: 0,
    };
    for item in items.iter().filter(|item| item.to_buy > 0) {
        totals.items_to_buy += 1;
        match item.estimated_cost {
            Some(cost) => totals.estimated_cost = totals.estimated_cost.checked_add(cost)?,
            None => totals.unpriced_count += 1,
        }
        if let Some(volume) = item.unit_volume_m3 {
            totals.volume_m3 += volume * Decimal::from(item.to_buy);
        }
    }
    Ok(totals)
}
