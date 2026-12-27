//! The shopping list as the window shows it: every Build on it projected
//! against one shared stock pool, added up with open Epics, invention, fits
//! and loose items, and priced in the list's market. The arithmetic is
//! `iskworks_core::shopping_list`.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use chrono::{DateTime, Utc};
use iskworks_core::build_materials::{MaterialSource, PlanningInventory};
use iskworks_core::fitting::{fit_needs, FitId, FitRepository};
use iskworks_core::industry::BuildMaterialsProjectionOutcome;
use iskworks_core::market_orders::{
    BookOrder, CharacterMarketOrderRepository, JumpGraph, WorkspaceMarketOrder,
};
use iskworks_core::order::OrderId;
use iskworks_core::shopping_list::{
    build_demands, epic_sources, line_demands, shopping_buy_price, shopping_estimate,
    shopping_items, shopping_pool, validated_line_quantity, validated_lines, validated_quantity,
    BuyLocation, CharacterTradeSync, NewShoppingEntry, ShoppingBuyPrice, ShoppingEntry,
    ShoppingEntryId, ShoppingEntryKind, ShoppingItem, ShoppingItemSource, ShoppingLine,
    ShoppingListRepository, ShoppingListSettings, ShoppingPurchase, ShoppingSource,
    ShoppingSourceId,
};
use iskworks_core::{
    material_category, BuildId, FacilityError, IndustryError, IndustryRepository, IndustryService,
    InventoryError, InventoryRunwayRepository, MarketError, MarketLocationClassification,
    MarketOrderSide, MarketOrderView, MarketRepository, MarketScope, MaterialCategory, Money,
    OwnerId, StoreError, WorkspaceId,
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
    pub added_at: DateTime<Utc>,
    /// Types it needs more of than the stock it was given.
    pub short_items: usize,
    /// Why a Build could not be planned; it then adds nothing to the list.
    pub problem: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShoppingEpicView {
    pub order_id: OrderId,
    pub display_name: String,
    pub short_items: usize,
}

/// What one entry or Epic (exactly one id is set) needs of an item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShoppingItemSourceView {
    pub entry_id: Option<ShoppingEntryId>,
    pub order_id: Option<OrderId>,
    pub label: String,
    pub needed: u64,
    pub from_stock: u64,
    pub no_build_yet: bool,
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

/// `needed = from_stock + bought + on_order + to_buy`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShoppingItemView {
    pub type_id: i64,
    pub name: String,
    pub category: MaterialCategory,
    pub needed: u64,
    pub from_stock: u64,
    /// Part of what is missing that `purchases` cover.
    pub bought: u64,
    /// Part of the rest that `orders` cover.
    pub on_order: u64,
    pub to_buy: u64,
    pub unit_volume_m3: Option<Decimal>,
    /// Buying `to_buy` from sell orders; `None` when none are known.
    pub estimated_cost: Option<Money>,
    /// Fewer are for sale than needed: the cost covers only those.
    pub partial_estimate: bool,
    /// What a new buy order at the list's station or structure would need
    /// to come first. `None` when an own order leads, no other order
    /// competes, or the market is a whole region.
    pub suggested_buy_price: Option<Money>,
    pub own_order_leads: bool,
    pub sources: Vec<ShoppingItemSourceView>,
    /// Every open buy order for it, also beyond what is needed.
    pub orders: Vec<ShoppingOrderView>,
    /// Every purchase counted, also beyond what is needed. Newest first.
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
    /// A Build could not be planned, so its materials are missing.
    pub incomplete: bool,
}

/// How current the orders and purchases are. Each time is the character's
/// that synced longest ago; `None` when none has.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShoppingSyncedView {
    pub orders: Option<DateTime<Utc>>,
    pub transactions: Option<DateTime<Utc>>,
    /// Characters whose orders aren't counted, because they never allowed
    /// ISK Works to read them.
    pub orders_not_allowed: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShoppingListView {
    pub market: ShoppingMarketView,
    pub include_epics: bool,
    pub entries: Vec<ShoppingEntryView>,
    /// Empty when `include_epics` is off.
    pub epics: Vec<ShoppingEpicView>,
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

/// What the items' numbers and prices are worked out from.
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

    /// Counts the characters' own open buy orders.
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

    /// The whole list. Reads only: a Build is projected as it is saved now.
    pub async fn view(
        &self,
        workspace_id: WorkspaceId,
        owner_id: OwnerId,
        default_market: MarketScope,
    ) -> Result<ShoppingListView, ShoppingListError> {
        let (settings, entries, facts, trades) = tokio::try_join!(
            async { Ok(self.list.shopping_settings(workspace_id).await?) },
            async { Ok(self.list.shopping_entries(workspace_id).await?) },
            async { Ok::<_, ShoppingListError>(self.runway.runway_facts(workspace_id).await?) },
            self.trades(workspace_id),
        )?;
        let market = settings.market.unwrap_or(default_market);
        let recorded = self.recorded_for_items(workspace_id, &entries).await?;

        // Epics take stock first even when hidden: they were there first.
        let mut pool = shopping_pool(&facts, owner_id);
        let mut sources = epic_sources(&facts, owner_id, &mut pool);
        if !settings.include_epics {
            sources.clear();
        }
        let epics = sources
            .iter()
            .filter_map(|source| match source.id {
                ShoppingSourceId::Epic(order_id) => Some(ShoppingEpicView {
                    order_id,
                    display_name: source.label.clone(),
                    short_items: source.short_items(),
                }),
                ShoppingSourceId::Entry(_) => None,
            })
            .collect();

        // One after another: each entry sees the stock the last one left.
        let mut names: BTreeMap<i64, String> = facts
            .types
            .into_iter()
            .map(|fact| (fact.type_id, fact.name))
            .collect();
        let mut entry_views = Vec::with_capacity(entries.len());
        for entry in entries {
            let demands = match entry.build_id {
                Some(build_id) => self
                    .build_sources(workspace_id, owner_id, build_id, &mut pool, &mut names)
                    .await
                    .map(|sources| build_demands(&sources, entry.added_at)),
                None => Ok(line_demands(&entry, &recorded, &mut pool)),
            };
            let (demands, problem) = match demands {
                Ok(demands) => (demands, None),
                Err(problem) => (Vec::new(), Some(problem)),
            };
            let source = ShoppingSource {
                id: ShoppingSourceId::Entry(entry.id),
                label: entry.label.clone(),
                demands,
            };
            entry_views.push(entry_view(entry, source.short_items(), problem));
            sources.push(source);
        }

        let items = self
            .item_views(
                workspace_id,
                market,
                shopping_items(&sources),
                &names,
                &trades,
            )
            .await?;
        let incomplete = entry_views.iter().any(|entry| entry.problem.is_some());
        Ok(ShoppingListView {
            market: ShoppingMarketView {
                scope: market,
                name: self.market_name(workspace_id, market).await?,
            },
            include_epics: settings.include_epics,
            entries: entry_views,
            epics,
            totals: totals(&items, incomplete)?,
            items,
            synced: synced(trades.syncs),
        })
    }

    /// The Builds on the list that still count, without projecting them.
    pub async fn listed_builds(
        &self,
        workspace_id: WorkspaceId,
    ) -> Result<Vec<BuildId>, ShoppingListError> {
        let entries = self.list.shopping_entries(workspace_id).await?;
        Ok(entries.iter().filter_map(|entry| entry.build_id).collect())
    }

    /// What was bought and recorded in Inventory since the first loose item
    /// was added, which is all the stock those may use.
    async fn recorded_for_items(
        &self,
        workspace_id: WorkspaceId,
        entries: &[ShoppingEntry],
    ) -> Result<Vec<ShoppingPurchase>, ShoppingListError> {
        let lines: Vec<_> = entries
            .iter()
            .filter(|entry| entry.kind == ShoppingEntryKind::Items)
            .flat_map(|entry| &entry.lines)
            .collect();
        let Some(since) = lines.iter().map(|line| line.added_at).min() else {
            return Ok(Vec::new());
        };
        let type_ids: Vec<i64> = lines.iter().map(|line| line.type_id).collect();
        Ok(self
            .list
            .market_purchases(workspace_id, &type_ids, since, true)
            .await?)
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

    /// A Build's leaf materials, or why it has none. The pool changes only
    /// when the projection succeeds, so a broken Build can't hold on to stock.
    async fn build_sources(
        &self,
        workspace_id: WorkspaceId,
        owner_id: OwnerId,
        build_id: BuildId,
        pool: &mut PlanningInventory,
        names: &mut BTreeMap<i64, String>,
    ) -> Result<Vec<MaterialSource>, String> {
        let mut trial = pool.clone();
        let outcome = match self
            .project(workspace_id, owner_id, build_id, &mut trial)
            .await
        {
            Ok(Some(outcome)) => outcome,
            Ok(None) => return Err("This Build has no saved plan yet.".to_string()),
            Err(error) => {
                tracing::warn!(?build_id, %error, "shopping list: a Build can't be planned");
                return Err(problem_of(&error));
            }
        };
        let reason = match outcome {
            BuildMaterialsProjectionOutcome::Complete(aggregate) => {
                *pool = trial;
                for source in &aggregate.sources {
                    names
                        .entry(source.type_id)
                        .or_insert_with(|| source.type_name.clone());
                }
                return Ok(aggregate.sources);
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
        };
        Err(format!("This Build can't be planned: {reason}."))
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

    pub async fn add_build(
        &self,
        workspace_id: WorkspaceId,
        build_id: BuildId,
    ) -> Result<ShoppingEntryId, ShoppingListError> {
        Ok(self.list.add_shopping_build(workspace_id, build_id).await?)
    }

    /// `ships` of a saved fit: hull, modules, drones and cargo. Loaded
    /// charges are left out, as a fit doesn't say how many it takes.
    pub async fn add_fit(
        &self,
        workspace_id: WorkspaceId,
        fit_id: FitId,
        ships: u64,
    ) -> Result<ShoppingEntryId, ShoppingListError> {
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
            label: label
                .chars()
                .take(iskworks_core::shopping_list::SHOPPING_LABEL_MAX)
                .collect(),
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
        Ok(self
            .list
            .add_shopping_fit(workspace_id, fit_id, entry)
            .await?)
    }

    /// Invention: `entry.lines` are per attempt.
    pub async fn add_invention(
        &self,
        workspace_id: WorkspaceId,
        entry: NewShoppingEntry,
    ) -> Result<ShoppingEntryId, ShoppingListError> {
        let entry = entry.validated()?;
        self.check_types(&entry.lines).await?;
        Ok(self
            .list
            .add_shopping_invention(workspace_id, entry)
            .await?)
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

    /// Sets a loose item's quantity; 0 removes it.
    pub async fn set_item(
        &self,
        workspace_id: WorkspaceId,
        type_id: i64,
        quantity: u64,
    ) -> Result<(), ShoppingListError> {
        if quantity > 0 {
            validated_line_quantity(quantity)?;
            self.check_types(&[ShoppingLine { type_id, quantity }])
                .await?;
        }
        Ok(self
            .list
            .set_shopping_item(workspace_id, type_id, quantity)
            .await?)
    }

    pub async fn set_quantity(
        &self,
        workspace_id: WorkspaceId,
        id: ShoppingEntryId,
        quantity: u64,
    ) -> Result<(), ShoppingListError> {
        let quantity = validated_quantity(quantity)?;
        Ok(self
            .list
            .set_shopping_quantity(workspace_id, id, quantity)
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

/// What to tell the user. Storage and static data errors stay in the log. One
/// here is most likely this Build's own data: the list's other reads worked.
fn problem_of(error: &IndustryError) -> String {
    match error {
        IndustryError::Persistence(_)
        | IndustryError::StaticData(_)
        | IndustryError::Market(MarketError::Persistence(_))
        | IndustryError::Facility(FacilityError::Persistence(_)) => {
            "This Build couldn't be loaded.".to_string()
        }
        error => format!("This Build can't be planned: {error}."),
    }
}

fn entry_view(
    entry: ShoppingEntry,
    short_items: usize,
    problem: Option<String>,
) -> ShoppingEntryView {
    ShoppingEntryView {
        id: entry.id,
        kind: entry.kind,
        label: entry.label,
        quantity: entry.quantity,
        build_id: entry.build_id,
        fit_id: entry.fit_id,
        added_at: entry.added_at,
        short_items,
        problem,
    }
}

fn totals(
    items: &[ShoppingItemView],
    incomplete: bool,
) -> Result<ShoppingTotalsView, IndustryError> {
    let mut totals = ShoppingTotalsView {
        items_to_buy: 0,
        estimated_cost: Money::zero(),
        volume_m3: Decimal::ZERO,
        unpriced_count: 0,
        incomplete,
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
