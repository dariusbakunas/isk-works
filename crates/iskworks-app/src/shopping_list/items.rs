//! The list's items as shown: what is bought and on order taken off, named,
//! and priced in the list's market.

use super::*;

/// How far a buy order's range can reach, in jumps.
const MAX_ORDER_RANGE_JUMPS: u8 = 40;

type Books = BTreeMap<i64, Vec<MarketOrderView>>;

impl ShoppingListService {
    pub(super) async fn item_views(
        &self,
        workspace_id: WorkspaceId,
        market: MarketScope,
        mut items: Vec<ShoppingItem>,
        names: &BTreeMap<i64, String>,
        trades: &Trades,
    ) -> Result<Vec<ShoppingItemView>, ShoppingListError> {
        let Some(since) = items.iter().map(|item| item.since).min() else {
            return Ok(Vec::new());
        };
        let type_ids: Vec<i64> = items.iter().map(|item| item.type_id).collect();
        let mut references = self.sde.type_reference(&type_ids).await?;
        let purchases = self
            .list
            .market_purchases(workspace_id, &type_ids, since, false)
            .await?;
        let mut orders: HashMap<i64, Vec<&WorkspaceMarketOrder>> = HashMap::new();
        for row in &trades.buy_orders {
            orders.entry(row.order.type_id).or_default().push(row);
        }
        for item in &mut items {
            let bought = purchases
                .iter()
                .filter(|purchase| item.counts(purchase))
                .map(|purchase| purchase.quantity)
                .sum();
            let on_order = orders
                .get(&item.type_id)
                .into_iter()
                .flatten()
                .map(|row| volume(row))
                .sum();
            item.cover(bought, on_order);
        }

        let types_where = |wanted: fn(&ShoppingItem) -> bool| -> Vec<i64> {
            items
                .iter()
                .filter(|item| wanted(item))
                .map(|item| item.type_id)
                .collect()
        };
        let (books, (region_books, at), locations) = tokio::try_join!(
            self.books(workspace_id, market, types_where(|item| item.to_buy > 0)),
            // An order that covers everything can still be outbid.
            self.buy_market(
                workspace_id,
                market,
                types_where(|item| item.to_buy + item.on_order > 0),
            ),
            self.order_locations(workspace_id, trades),
        )?;

        let mut views = items
            .into_iter()
            .map(|item| {
                let reference = references.remove(&item.type_id).unwrap_or_default();
                let estimate = shopping_estimate(
                    books.get(&item.type_id).map_or(&[][..], Vec::as_slice),
                    item.to_buy,
                )?;
                let own = orders.remove(&item.type_id).unwrap_or_default();
                let price = match (&at, item.to_buy + item.on_order) {
                    (Some(at), 1..) => {
                        let book: Vec<BookOrder> = region_books
                            .get(&item.type_id)
                            .into_iter()
                            .flatten()
                            .filter_map(BookOrder::from_view)
                            .collect();
                        let own: Vec<_> = own.iter().map(|row| &row.order).collect();
                        shopping_buy_price(&book, &own, at)
                    }
                    _ => ShoppingBuyPrice::default(),
                };
                Ok(ShoppingItemView {
                    type_id: item.type_id,
                    name: reference
                        .type_name
                        .or_else(|| names.get(&item.type_id).cloned())
                        .unwrap_or_else(|| format!("Type {}", item.type_id)),
                    category: material_category(
                        reference.group_name.as_deref(),
                        reference.category_name.as_deref(),
                    ),
                    needed: item.needed,
                    from_stock: item.from_stock,
                    bought: item.bought,
                    on_order: item.on_order,
                    to_buy: item.to_buy,
                    unit_volume_m3: reference.packaged_volume_m3,
                    estimated_cost: estimate.map(|estimate| estimate.cost),
                    partial_estimate: estimate.is_some_and(|estimate| estimate.partial),
                    suggested_buy_price: price.suggested,
                    own_order_leads: price.own_order_leads,
                    orders: own
                        .into_iter()
                        .map(|row| ShoppingOrderView {
                            order_id: row.order.order_id,
                            character_name: row.character_name.clone(),
                            location_name: locations.get(&row.order.location_id).cloned(),
                            price: Money(row.order.price),
                            volume_remain: volume(row),
                        })
                        .collect(),
                    purchases: purchases
                        .iter()
                        .filter(|purchase| item.counts(purchase))
                        .map(purchase_view)
                        .collect(),
                    sources: item.sources.into_iter().map(source_view).collect(),
                })
            })
            .collect::<Result<Vec<_>, ShoppingListError>>()?;
        views.sort_by(|a, b| {
            (a.to_buy == 0, a.category, &a.name, a.type_id).cmp(&(
                b.to_buy == 0,
                b.category,
                &b.name,
                b.type_id,
            ))
        });
        Ok(views)
    }

    async fn books(
        &self,
        workspace_id: WorkspaceId,
        market: MarketScope,
        type_ids: Vec<i64>,
    ) -> Result<Books, ShoppingListError> {
        if type_ids.is_empty() {
            return Ok(Books::new());
        }
        Ok(self
            .market
            .scoped_order_books(workspace_id, market, &type_ids)
            .await?)
    }

    /// The region's orders and where a buy order would be placed; nothing
    /// when the list's market is a whole region.
    async fn buy_market(
        &self,
        workspace_id: WorkspaceId,
        market: MarketScope,
        type_ids: Vec<i64>,
    ) -> Result<(Books, Option<BuyLocation>), ShoppingListError> {
        let Some(location_id) = market.location_id.filter(|_| !type_ids.is_empty()) else {
            return Ok((Books::new(), None));
        };
        let region = MarketScope {
            region_id: market.region_id,
            location_id: None,
        };
        let system = async {
            Ok::<_, ShoppingListError>(
                match self
                    .market
                    .classify_location(workspace_id, location_id)
                    .await?
                {
                    MarketLocationClassification::NpcStation => self
                        .sde
                        .resolve_npc_stations(&[location_id])
                        .await?
                        .first()
                        .map(|station| station.solar_system_id),
                    MarketLocationClassification::Structure { solar_system_id } => {
                        Some(solar_system_id)
                    }
                    MarketLocationClassification::Unknown => None,
                },
            )
        };
        let gates = async { Ok(self.sde.region_stargate_edges(market.region_id).await?) };
        let (books, solar_system_id, gates) =
            tokio::try_join!(self.books(workspace_id, region, type_ids), system, gates)?;
        let graph = JumpGraph::from_edges(gates);
        let at = BuyLocation {
            location_id,
            solar_system_id,
            jump_distances: solar_system_id
                .filter(|_| !graph.is_empty())
                .map(|system| graph.jump_distances(system, MAX_ORDER_RANGE_JUMPS)),
        };
        Ok((books, Some(at)))
    }

    async fn order_locations(
        &self,
        workspace_id: WorkspaceId,
        trades: &Trades,
    ) -> Result<BTreeMap<i64, String>, ShoppingListError> {
        let ids: BTreeSet<i64> = trades
            .buy_orders
            .iter()
            .map(|row| row.order.location_id)
            .collect();
        if ids.is_empty() {
            return Ok(BTreeMap::new());
        }
        let ids: Vec<i64> = ids.into_iter().collect();
        Ok(self
            .market
            .resolve_order_location_names(workspace_id, &ids)
            .await?)
    }
}

fn volume(row: &WorkspaceMarketOrder) -> u64 {
    u64::try_from(row.order.volume_remain).unwrap_or(0)
}

fn purchase_view(purchase: &ShoppingPurchase) -> ShoppingPurchaseView {
    ShoppingPurchaseView {
        observation_id: purchase.observation_id,
        character_name: purchase.character_name.clone(),
        quantity: purchase.quantity,
        unit_price: purchase.unit_price,
        transacted_at: purchase.transacted_at,
    }
}

fn source_view(source: ShoppingItemSource) -> ShoppingItemSourceView {
    let (entry_id, order_id) = match source.id {
        ShoppingSourceId::Entry(id) => (Some(id), None),
        ShoppingSourceId::Epic(id) => (None, Some(id)),
    };
    ShoppingItemSourceView {
        entry_id,
        order_id,
        label: source.label,
        needed: source.needed,
        from_stock: source.from_stock,
        no_build_yet: source.no_build_yet,
    }
}

pub(super) fn synced(syncs: Vec<CharacterTradeSync>) -> ShoppingSyncedView {
    ShoppingSyncedView {
        orders: syncs
            .iter()
            .filter(|sync| sync.orders_allowed)
            .filter_map(|sync| sync.orders_synced_at)
            .min(),
        transactions: syncs
            .iter()
            .filter_map(|sync| sync.purchases_synced_at)
            .min(),
        orders_not_allowed: syncs
            .into_iter()
            .filter(|sync| !sync.orders_allowed)
            .map(|sync| sync.character_name)
            .collect(),
    }
}
