use super::*;
use iskworks_core::fitting::{Fit, FitDraft, FitId, FitItem, FitRepository, ModuleState, SlotKind};
use iskworks_core::market_orders::{
    CharacterMarketOrder, CharacterMarketOrderRepository, OrderRange, WorkspaceMarketOrder,
};
use iskworks_core::shopping_list::{CharacterTradeSync, FakeShoppingList, ShoppingPurchase};
use iskworks_core::{
    ConnectedCharacterId, MarketError, MarketLocationClassification, MarketOrderSide,
    MarketOrderView, MarketScope, Money, RunwayEpic, RunwayFacts, RunwayRequirement,
    RunwayStockPool, StoreError, WorkspaceId,
};
use serde_json::{json, Value};

const TRITANIUM: i64 = 34;
const PYERITE: i64 = 35;
const HULL_SECTION: i64 = 90_001;
const ENTRIES: &str = "/api/shopping-list/entries";

/// Several root plans, each served by its own single-root fixture.
struct Plans {
    plans: Vec<FixtureIndustryRepository>,
    /// A plan whose stored records can't be read.
    unreadable: Option<BuildId>,
}

impl Plans {
    fn owning(&self, build_id: BuildId) -> Result<&FixtureIndustryRepository, IndustryError> {
        self.plans
            .iter()
            .find(|plan| plan.all_builds().iter().any(|build| build.id == build_id))
            .ok_or(IndustryError::BuildNotFound)
    }
}

#[async_trait]
impl IndustryRepository for Plans {
    async fn list_builds(&self, _: WorkspaceId) -> Result<Vec<Build>, IndustryError> {
        unimplemented!()
    }
    async fn get_build(
        &self,
        workspace_id: WorkspaceId,
        build_id: BuildId,
    ) -> Result<Build, IndustryError> {
        self.owning(build_id)?
            .get_build(workspace_id, build_id)
            .await
    }
    async fn plan_root_of(
        &self,
        workspace_id: WorkspaceId,
        build_id: BuildId,
    ) -> Result<Option<BuildId>, IndustryError> {
        self.owning(build_id)?
            .plan_root_of(workspace_id, build_id)
            .await
    }
    async fn load_root_plan(
        &self,
        workspace_id: WorkspaceId,
        root_build_id: BuildId,
    ) -> Result<iskworks_core::production_dependency::RootPlanRecords, IndustryError> {
        if self.unreadable == Some(root_build_id) {
            return Err(IndustryError::Persistence("bad edge row".into()));
        }
        self.owning(root_build_id)?
            .load_root_plan(workspace_id, root_build_id)
            .await
    }
    async fn derive_market_price_items(
        &self,
        _: WorkspaceId,
        _: MarketScope,
        _: Vec<iskworks_core::MarketPriceRequest>,
        _: Option<&iskworks_core::MarketScopeEvidence>,
    ) -> Result<Vec<iskworks_core::PriceSourceItem>, IndustryError> {
        panic!("the list needs a Build's quantities, not its prices")
    }
    async fn resolve_market_evidence(
        &self,
        _: WorkspaceId,
        _: MarketScope,
    ) -> Result<iskworks_core::MarketScopeEvidence, IndustryError> {
        panic!("the list needs a Build's quantities, not its prices")
    }
    async fn create_build(&self, _: NewBuild) -> Result<Build, IndustryError> {
        unimplemented!()
    }
    async fn update_draft(
        &self,
        _: WorkspaceId,
        _: BuildId,
        _: iskworks_core::DraftUpdate,
    ) -> Result<Build, IndustryError> {
        unimplemented!()
    }
    async fn rename_build(
        &self,
        _: WorkspaceId,
        _: BuildId,
        _: String,
    ) -> Result<Build, IndustryError> {
        unimplemented!()
    }
    async fn delete_build(
        &self,
        _: WorkspaceId,
        _: BuildId,
        _: u64,
        _: bool,
    ) -> Result<(), IndustryError> {
        unimplemented!()
    }
    async fn list_price_sources(&self, _: WorkspaceId) -> Result<Vec<PriceSource>, IndustryError> {
        unimplemented!()
    }
    async fn get_price_source(
        &self,
        _: WorkspaceId,
        _: iskworks_core::PriceSourceId,
    ) -> Result<PriceSource, IndustryError> {
        unimplemented!()
    }
    async fn create_price_source(&self, _: PriceSource) -> Result<PriceSource, IndustryError> {
        unimplemented!()
    }
    async fn update_price_source(
        &self,
        _: WorkspaceId,
        _: iskworks_core::PriceSourceId,
        _: iskworks_core::UpdatePriceSourceCommand,
    ) -> Result<PriceSource, IndustryError> {
        unimplemented!()
    }
    async fn upsert_price_items(
        &self,
        _: WorkspaceId,
        _: iskworks_core::PriceSourceId,
        _: u64,
        _: Vec<iskworks_core::PriceSourceItem>,
    ) -> Result<PriceSource, IndustryError> {
        unimplemented!()
    }
    async fn remove_price_item(
        &self,
        _: WorkspaceId,
        _: iskworks_core::PriceSourceId,
        _: i64,
        _: u64,
    ) -> Result<PriceSource, IndustryError> {
        unimplemented!()
    }
    async fn delete_price_source(
        &self,
        _: WorkspaceId,
        _: iskworks_core::PriceSourceId,
        _: u64,
    ) -> Result<(), IndustryError> {
        unimplemented!()
    }
}

struct Runway(RunwayFacts);

#[async_trait]
impl iskworks_core::InventoryRunwayRepository for Runway {
    async fn runway_facts(
        &self,
        _: WorkspaceId,
    ) -> Result<RunwayFacts, iskworks_core::InventoryError> {
        Ok(self.0.clone())
    }
}

/// Sells 500 Tritanium at 5 ISK in Jita 4-4 and buys it at 4, nothing else.
struct Market;

#[async_trait]
impl iskworks_core::FakeMarketRepository for Market {
    async fn scoped_order_books(
        &self,
        _: WorkspaceId,
        scope: MarketScope,
        type_ids: &[i64],
    ) -> Result<std::collections::BTreeMap<i64, Vec<MarketOrderView>>, MarketError> {
        let sell = MarketOrderView {
            observation_id: None,
            import_batch_id: None,
            imported_file_id: None,
            order_id: 1,
            type_id: TRITANIUM,
            type_name: "Tritanium".into(),
            side: MarketOrderSide::Sell,
            price: Money::parse("5").unwrap(),
            remaining_volume: 500,
            entered_volume: 500,
            minimum_volume: 1,
            order_range: 32767,
            issued_at: chrono::Utc::now(),
            duration_days: 90,
            observed_at: chrono::Utc::now(),
            revalidated_at: None,
            location_id: 60_003_760,
            solar_system_id: 30_000_142,
            region_id: 10_000_002,
            jumps: 0,
        };
        let buy = MarketOrderView {
            order_id: 2,
            side: MarketOrderSide::Buy,
            price: Money::parse("4").unwrap(),
            ..sell.clone()
        };
        // From Perimeter, reaching the whole region: only in its book.
        let regional = MarketOrderView {
            order_id: 3,
            price: Money::parse("4.5").unwrap(),
            location_id: 60_000_001,
            solar_system_id: 30_000_144,
            ..buy.clone()
        };
        let mut orders = vec![sell, buy];
        if scope.location_id.is_none() {
            orders.push(regional);
        }
        Ok(type_ids
            .iter()
            .filter(|id| **id == TRITANIUM)
            .map(|id| (*id, orders.clone()))
            .collect())
    }
    async fn classify_location(
        &self,
        _: WorkspaceId,
        _: i64,
    ) -> Result<MarketLocationClassification, MarketError> {
        Ok(MarketLocationClassification::NpcStation)
    }
    async fn resolve_order_location_names(
        &self,
        _: WorkspaceId,
        ids: &[i64],
    ) -> Result<std::collections::BTreeMap<i64, String>, MarketError> {
        Ok(ids
            .iter()
            .map(|id| (*id, format!("Station {id}")))
            .collect())
    }
}

/// The name of a plan whose stored records can't be read.
const UNREADABLE: &str = "Unreadable";

/// One saved fit, in any workspace.
struct OneFit(iskworks_core::fitting::Fit);

#[async_trait]
impl FitRepository for OneFit {
    async fn fit(&self, _: WorkspaceId, id: FitId) -> Result<Option<Fit>, StoreError> {
        Ok((self.0.id == id).then(|| self.0.clone()))
    }
    async fn list_fits(&self, _: WorkspaceId) -> Result<Vec<Fit>, StoreError> {
        unimplemented!()
    }
    async fn create_fit(
        &self,
        _: WorkspaceId,
        _: &FitDraft,
        _: chrono::DateTime<chrono::Utc>,
    ) -> Result<Fit, StoreError> {
        unimplemented!()
    }
    async fn update_fit(
        &self,
        _: WorkspaceId,
        _: FitId,
        _: &FitDraft,
        _: chrono::DateTime<chrono::Utc>,
    ) -> Result<Option<Fit>, StoreError> {
        unimplemented!()
    }
    async fn delete_fit(&self, _: WorkspaceId, _: FitId) -> Result<bool, StoreError> {
        unimplemented!()
    }
    async fn fit_tags_in_use(&self, _: WorkspaceId) -> Result<Vec<String>, StoreError> {
        unimplemented!()
    }
    async fn replace_fit_tags(
        &self,
        _: WorkspaceId,
        _: FitId,
        _: &[String],
    ) -> Result<Option<Vec<String>>, StoreError> {
        unimplemented!()
    }
    async fn edit_fit_tags(
        &self,
        _: WorkspaceId,
        _: &[FitId],
        _: &[String],
        _: &[String],
    ) -> Result<(), StoreError> {
        unimplemented!()
    }
}

const FIT: FitId = FitId(uuid::Uuid::from_u128(9));

/// A Rifter with one module and 40 Tritanium in cargo.
fn fit() -> Fit {
    let item = |type_id, slot_kind, quantity| FitItem {
        type_id,
        slot_kind,
        slot_index: None,
        quantity,
        state: ModuleState::Online,
        charge_type_id: None,
        mutation: None,
    };
    Fit {
        id: FIT,
        name: "Tackle Rifter".into(),
        description: String::new(),
        ship_type_id: 5_876,
        items: vec![
            item(HULL_SECTION, SlotKind::Low, 1),
            item(TRITANIUM, SlotKind::Cargo, 40),
        ],
        tags: Vec::new(),
        created_at: chrono::Utc::now(),
        updated_at: chrono::Utc::now(),
    }
}

/// A root Rifter whose hull section is produced in its own plan.
fn plan(name: &str) -> (FixtureIndustryRepository, BuildId) {
    let (mut root, producers, root_id, _) = nested_chain(1);
    root.name = name.into();
    let plan = FixtureIndustryRepository {
        build: Some(root),
        linked_builds: std::sync::Mutex::new(producers),
        ..Default::default()
    };
    (plan, root_id)
}

#[derive(Default)]
struct Trades {
    orders: Vec<WorkspaceMarketOrder>,
    purchases: Vec<ShoppingPurchase>,
    syncs: Vec<CharacterTradeSync>,
}

struct OwnOrders(Vec<WorkspaceMarketOrder>);

#[async_trait]
impl CharacterMarketOrderRepository for OwnOrders {
    async fn replace_open_orders(
        &self,
        _: ConnectedCharacterId,
        _: &[CharacterMarketOrder],
        _: chrono::DateTime<chrono::Utc>,
    ) -> Result<(), StoreError> {
        unimplemented!()
    }
    async fn open_market_orders(
        &self,
        _: WorkspaceId,
    ) -> Result<Vec<WorkspaceMarketOrder>, StoreError> {
        Ok(self.0.clone())
    }
}

/// Aura's order for 200 Tritanium at 3 ISK in Jita 4-4.
fn own_buy(order_id: i64) -> WorkspaceMarketOrder {
    let now = chrono::Utc::now();
    WorkspaceMarketOrder {
        order: CharacterMarketOrder {
            order_id,
            type_id: TRITANIUM,
            region_id: 10_000_002,
            location_id: 60_003_760,
            side: MarketOrderSide::Buy,
            is_corporation: false,
            price: "3".parse().unwrap(),
            volume_total: 1_000,
            volume_remain: 200,
            min_volume: 1,
            range: OrderRange::Station,
            issued_at: now,
            duration_days: 90,
            escrow: None,
        },
        connection_id: ConnectedCharacterId(uuid::Uuid::from_u128(1)),
        eve_character_id: 1,
        character_name: "Aura".into(),
        first_seen_at: now,
        last_seen_at: now,
    }
}

fn bought(quantity: u64, transacted_at: chrono::DateTime<chrono::Utc>) -> ShoppingPurchase {
    ShoppingPurchase {
        observation_id: uuid::Uuid::from_u128(u128::from(quantity)),
        type_id: TRITANIUM,
        character_name: "Aura".into(),
        quantity,
        unit_price: Money::parse("4").unwrap(),
        transacted_at,
    }
}

/// A list over `plans`, with their roots already on it in order.
async fn list_of(
    plans: Vec<(FixtureIndustryRepository, BuildId)>,
    facts: impl FnOnce(OwnerId) -> RunwayFacts,
) -> axum::Router {
    list_with(plans, facts, Trades::default()).await
}

async fn list_with(
    plans: Vec<(FixtureIndustryRepository, BuildId)>,
    facts: impl FnOnce(OwnerId) -> RunwayFacts,
    trades: Trades,
) -> axum::Router {
    let roots: Vec<_> = plans.iter().map(|(_, root)| *root).collect();
    let app = empty_list(plans, facts, trades).await;
    for root in roots {
        add(&app, json!({ "kind": "build", "buildId": root })).await;
    }
    app
}

/// Adds an entry and returns how many items it was missing.
async fn add(app: &axum::Router, entry: Value) -> u64 {
    let (status, added) = send(app, "POST", ENTRIES, entry).await;
    assert_eq!(status, StatusCode::CREATED, "{added}");
    added["missing"].as_u64().unwrap()
}

/// `plans` that can be added to an empty list.
async fn empty_list(
    plans: Vec<(FixtureIndustryRepository, BuildId)>,
    facts: impl FnOnce(OwnerId) -> RunwayFacts,
    trades: Trades,
) -> axum::Router {
    let owner_id = OwnerId::new();
    let workspace = configured_workspace_owned_by("Shopping", owner_id);
    let workspace_id = iskworks_core::WorkspaceRepository::get_workspace_state(&workspace)
        .await
        .unwrap()
        .workspace
        .unwrap()
        .id;
    let unreadable = plans
        .iter()
        .find(|(plan, _)| plan.build.as_ref().unwrap().name == UNREADABLE)
        .map(|(_, root)| *root);
    let list = FakeShoppingList::default()
        .with_purchases(trades.purchases)
        .with_trade_syncs(trades.syncs);
    let mut repositories = Vec::new();
    for (mut plan, _) in plans {
        for build in plan
            .build
            .iter_mut()
            .chain(plan.linked_builds.get_mut().unwrap())
        {
            build.owner_id = owner_id;
            build.workspace_id = workspace_id;
        }
        repositories.push(plan);
    }
    build_router(
        AppState::new(Arc::new(workspace))
            .with_industry_repository(Arc::new(Plans {
                plans: repositories,
                unreadable,
            }))
            .with_sde_repository(Arc::new(FixtureSdeRepository))
            .with_inventory_runway_repository(Arc::new(Runway(facts(owner_id))))
            .with_market_repository(Arc::new(Market))
            .with_fit_repository(Arc::new(OneFit(fit())))
            .with_character_market_orders(Arc::new(OwnOrders(trades.orders)))
            .with_shopping_list_repository(Arc::new(list)),
    )
}

fn stock(owner_id: OwnerId, held: &[(i64, u64)]) -> RunwayFacts {
    RunwayFacts {
        pools: held
            .iter()
            .map(|&(type_id, on_hand)| RunwayStockPool {
                owner_id,
                type_id,
                on_hand,
                active_reserved: 0,
            })
            .collect(),
        ..RunwayFacts::default()
    }
}

async fn send(app: &axum::Router, method: &str, uri: &str, body: Value) -> (StatusCode, Value) {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

/// The list, after checking every item adds up.
async fn view(app: &axum::Router) -> Value {
    let (status, list) = send(app, "GET", "/api/shopping-list", Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    for item in list["items"].as_array().unwrap() {
        let of = |field: &str| item[field].as_u64().unwrap();
        assert_eq!(of("quantity"), of("bought") + of("toBuy"), "{item}");
        let sources = item["sources"].as_array().unwrap();
        let sum: u64 = sources
            .iter()
            .map(|source| source["quantity"].as_u64().unwrap())
            .sum();
        assert_eq!(of("quantity"), sum, "{item}");
    }
    list
}

async fn change(app: &axum::Router, method: &str, uri: &str, body: Value) {
    let (status, error) = send(app, method, uri, body).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{uri}: {error}");
}

fn item(list: &Value, type_id: i64) -> &Value {
    list["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["typeId"] == type_id)
        .unwrap_or_else(|| panic!("no item {type_id} in {list}"))
}

#[tokio::test]
async fn two_builds_never_count_on_the_same_stock() {
    // Each needs 100 Tritanium directly and 1,000 through its hull section.
    let app = list_of(vec![plan("First"), plan("Second")], |owner| {
        stock(owner, &[(TRITANIUM, 1_400)])
    })
    .await;

    let list = view(&app).await;

    let tritanium = item(&list, TRITANIUM);
    assert_eq!(tritanium["toBuy"], 800);
    assert_eq!(tritanium["sources"].as_array().unwrap().len(), 1);
    assert_eq!(tritanium["sources"][0]["label"], "Second");
    // Stock covers the first one, which is still on the list.
    assert_eq!(list["entries"][0]["label"], "First");
    assert_eq!(list["entries"][0]["items"], 0);
    assert_eq!(list["entries"][1]["items"], 1);
    assert_eq!(list["entries"][1]["itemsToBuy"], 1);
    // Only 500 are for sale at 5 ISK.
    assert_eq!(tritanium["estimatedCost"], "2500.0000");
    assert_eq!(tritanium["partialEstimate"], true);
    assert_eq!(tritanium["category"], "Minerals");
    assert_eq!(
        list["totals"],
        json!({
            "itemsToBuy": 1,
            "estimatedCost": "2500.0000",
            "volumeM3": "8.00",
            "unpricedCount": 0
        })
    );
    assert_eq!(
        list["market"],
        json!({ "regionId": 10_000_002, "locationId": 60_003_760, "name": "Station 60003760" })
    );
}

#[tokio::test]
async fn adding_the_same_build_again_adds_more_on_top() {
    let (rifter, root) = plan("Rifter");
    let app = empty_list(
        vec![(rifter, root)],
        |owner| stock(owner, &[(TRITANIUM, 400)]),
        Trades::default(),
    )
    .await;
    let build = json!({ "kind": "build", "buildId": root });

    assert_eq!(add(&app, build.clone()).await, 1);
    assert_eq!(item(&view(&app).await, TRITANIUM)["toBuy"], 700);
    add(&app, build).await;

    let list = view(&app).await;
    assert_eq!(list["entries"].as_array().unwrap().len(), 1);
    assert_eq!(list["entries"][0]["quantity"], 2);
    assert_eq!(item(&list, TRITANIUM)["toBuy"], 1_800);
}

#[tokio::test]
async fn what_is_bought_is_ticked_off_and_more_can_still_be_added() {
    let app = list_of(Vec::new(), |_| RunwayFacts::default()).await;
    let items = "/api/shopping-list/items";
    let more =
        json!([{ "typeId": TRITANIUM, "quantity": 100 }, { "typeId": PYERITE, "quantity": 5 }]);
    change(&app, "POST", items, more.clone()).await;
    let bought = "/api/shopping-list/bought";
    let mark = |types: &[i64], bought| json!({ "typeIds": types, "bought": bought });
    change(&app, "PUT", bought, mark(&[TRITANIUM, PYERITE], true)).await;

    let list = view(&app).await;
    assert_eq!(item(&list, TRITANIUM)["toBuy"], 0);
    assert_eq!(list["totals"]["itemsToBuy"], 0);
    assert_eq!(list["entries"][0]["itemsToBuy"], 0);

    change(&app, "POST", items, more).await;
    let list = view(&app).await;
    assert_eq!(item(&list, TRITANIUM)["quantity"], 200);
    assert_eq!(item(&list, TRITANIUM)["toBuy"], 100);

    change(&app, "PUT", bought, mark(&[TRITANIUM], false)).await;
    let list = view(&app).await;
    assert_eq!(item(&list, TRITANIUM)["toBuy"], 200);
    assert_eq!(item(&list, PYERITE)["toBuy"], 5);
}

#[tokio::test]
async fn stock_of_an_intermediate_shrinks_what_it_is_made_from() {
    let app = list_of(vec![plan("Rifter")], |owner| {
        stock(owner, &[(HULL_SECTION, 1)])
    })
    .await;

    let list = view(&app).await;

    // One of two hull sections is in stock: 100 + 500 instead of 1,100.
    assert_eq!(item(&list, TRITANIUM)["toBuy"], 600);
}

#[tokio::test]
async fn a_component_with_full_scope_ignores_stock() {
    let (mut full, full_id) = plan("Rifter");
    let draft = full.build.as_mut().unwrap().draft_planning.as_mut();
    draft.unwrap().input.fulfillment_scopes = vec![FulfillmentScopeOverride {
        type_id: TRITANIUM,
        scope: FulfillmentScope::Full,
    }];
    let app = list_of(vec![(full, full_id)], |owner| {
        stock(owner, &[(TRITANIUM, 1_100)])
    })
    .await;

    let list = view(&app).await;

    // The hull section's 1,000 come from stock; the Build's own 100 don't.
    assert_eq!(item(&list, TRITANIUM)["toBuy"], 100);
}

#[tokio::test]
async fn a_fit_adds_its_hull_modules_and_cargo_per_ship() {
    let app = list_of(Vec::new(), |_| RunwayFacts::default()).await;
    let ships = |id: FitId, ships: u64| json!({ "kind": "fit", "fitId": id, "quantity": ships });
    assert_eq!(add(&app, ships(FIT, 2)).await, 3);
    add(&app, ships(FIT, 1)).await;
    let unknown = ships(FitId(uuid::Uuid::nil()), 1);
    let (status, _) = send(&app, "POST", ENTRIES, unknown).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let list = view(&app).await;

    assert_eq!(list["entries"].as_array().unwrap().len(), 1);
    assert_eq!(list["entries"][0]["label"], "Rifter · Tackle Rifter");
    assert_eq!(list["entries"][0]["quantity"], 3);
    assert_eq!(item(&list, 5_876)["toBuy"], 3);
    assert_eq!(item(&list, HULL_SECTION)["toBuy"], 3);
    assert_eq!(item(&list, TRITANIUM)["toBuy"], 120);
}

#[tokio::test]
async fn an_epic_is_added_on_request_and_keeps_its_stock_until_then() {
    let order_id = iskworks_core::order::OrderId::new();
    let (rifter, root) = plan("Rifter");
    let app = empty_list(
        vec![(rifter, root)],
        |owner_id| RunwayFacts {
            epics: vec![RunwayEpic {
                order_id,
                owner_id,
                display_name: "Ishtar x1".into(),
                created_at: chrono::Utc::now(),
            }],
            requirements: [(TRITANIUM, 900), (PYERITE, 30)]
                .map(|(type_id, required)| RunwayRequirement {
                    order_id,
                    type_id,
                    required,
                    reserved: 0,
                    consumed: 0,
                    unit_cost: None,
                })
                .to_vec(),
            ..stock(owner_id, &[(TRITANIUM, 1_000)])
        },
        Trades::default(),
    )
    .await;

    add(&app, json!({ "kind": "build", "buildId": root })).await;
    let list = view(&app).await;
    // The Epic isn't on the list, but 900 of the 1,000 are meant for it.
    assert_eq!(list["entries"].as_array().unwrap().len(), 1);
    assert_eq!(item(&list, TRITANIUM)["toBuy"], 1_000);

    let epic = json!({ "kind": "epic", "orderId": order_id });
    assert_eq!(add(&app, epic.clone()).await, 1);
    // There is only one of it: nothing new to add.
    assert_eq!(add(&app, epic).await, 0);
    let list = view(&app).await;
    assert_eq!(list["entries"][1]["kind"], "epic");
    assert_eq!(list["entries"][1]["label"], "Ishtar x1");
    assert_eq!(list["entries"][1]["orderId"], json!(order_id));
    assert_eq!(item(&list, PYERITE)["toBuy"], 30);
    assert_eq!(item(&list, TRITANIUM)["toBuy"], 1_000);

    let unknown = json!({ "kind": "epic", "orderId": uuid::Uuid::nil() });
    let (status, _) = send(&app, "POST", ENTRIES, unknown).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_build_that_cannot_be_planned_is_refused_with_the_reason() {
    let (mut broken, broken_id) = plan("Broken");
    // The hull section's producer never got a plan.
    broken.linked_builds.get_mut().unwrap()[0].draft_planning = None;
    let (mut unplanned, unplanned_id) = plan("Unplanned");
    unplanned.build.as_mut().unwrap().draft_planning = None;
    let (unreadable, unreadable_id) = plan(UNREADABLE);
    let app = empty_list(
        vec![
            (broken, broken_id),
            (unplanned, unplanned_id),
            (unreadable, unreadable_id),
        ],
        |_| RunwayFacts::default(),
        Trades::default(),
    )
    .await;

    for (id, expected, reason) in [
        (broken_id, StatusCode::BAD_REQUEST, "never saved"),
        (unplanned_id, StatusCode::BAD_REQUEST, "no saved plan yet"),
        (unreadable_id, StatusCode::SERVICE_UNAVAILABLE, ""),
    ] {
        let body = json!({ "kind": "build", "buildId": id });
        let (status, error) = send(&app, "POST", ENTRIES, body).await;
        assert_eq!(status, expected, "{error}");
        let error = error.to_string();
        assert!(error.contains(reason), "{error}");
        // What storage said stays in the log.
        assert!(!error.contains("bad edge row"), "{error}");
    }
    assert_eq!(view(&app).await["entries"], json!([]));
}

#[tokio::test]
async fn invention_uses_stock_and_loose_items_come_on_top() {
    let app = list_of(Vec::new(), |owner| stock(owner, &[(PYERITE, 15)])).await;
    let items = json!([
        { "typeId": PYERITE, "quantity": 3 },
        { "typeId": TRITANIUM, "quantity": 40 }
    ]);
    change(&app, "POST", "/api/shopping-list/items", items).await;
    let invention = json!({
        "kind": "invention", "label": "Ishtar Blueprint", "attempts": 10,
        "lines": [{ "typeId": PYERITE, "quantity": 2 }]
    });
    add(&app, invention.clone()).await;
    add(&app, invention).await;

    let list = view(&app).await;
    let amounts: Vec<_> = item(&list, PYERITE)["sources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|source| source["quantity"].as_u64().unwrap())
        .collect();
    assert_eq!(amounts, [3, 5, 20]);
    // Nothing for sale: no cost, rather than a cost of zero.
    assert_eq!(item(&list, PYERITE)["estimatedCost"], Value::Null);
    assert_eq!(list["totals"]["unpricedCount"], 1);
    assert_eq!(list["totals"]["estimatedCost"], "200.0000");

    let entry = |index: usize| {
        format!(
            "{ENTRIES}/{}",
            list["entries"][index]["id"].as_str().unwrap()
        )
    };
    let pyerite = format!("{}/items/{PYERITE}", entry(1));
    change(&app, "PUT", &pyerite, json!({ "quantity": 7 })).await;
    let tritanium = format!("{}/items/{TRITANIUM}", entry(0));
    change(&app, "PUT", &tritanium, json!({ "quantity": 0 })).await;
    let (status, _) = send(&app, "PUT", &tritanium, json!({ "quantity": 1 })).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let changed = view(&app).await;
    assert_eq!(changed["items"].as_array().unwrap().len(), 1);
    assert_eq!(item(&changed, PYERITE)["toBuy"], 30);

    change(&app, "DELETE", &entry(1), Value::Null).await;
    let (status, _) = send(&app, "DELETE", &entry(1), Value::Null).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    change(&app, "DELETE", "/api/shopping-list", Value::Null).await;
    assert_eq!(view(&app).await["entries"], json!([]));
}

#[tokio::test]
async fn what_cannot_be_added_is_refused() {
    let app = list_of(Vec::new(), |_| RunwayFacts::default()).await;
    let entries = ENTRIES;
    let items = "/api/shopping-list/items";
    let unknown_type = 77;

    let missing = json!({ "kind": "build", "buildId": BuildId::new() });
    assert_eq!(
        send(&app, "POST", entries, missing).await.0,
        StatusCode::NOT_FOUND
    );
    for (uri, body) in [
        (items, json!([{ "typeId": unknown_type, "quantity": 1 }])),
        (items, json!([{ "typeId": TRITANIUM, "quantity": 0 }])),
        (items, json!([])),
        (
            entries,
            json!({ "kind": "invention", "label": " ", "attempts": 1,
                    "lines": [{ "typeId": TRITANIUM, "quantity": 1 }] }),
        ),
        (
            entries,
            json!({ "kind": "invention", "label": "Ishtar", "attempts": 1,
                    "lines": [{ "typeId": unknown_type, "quantity": 1 }] }),
        ),
    ] {
        let (status, error) = send(&app, "POST", uri, body.clone()).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}: {error}");
    }
    assert_eq!(view(&app).await["items"], json!([]));
}

#[tokio::test]
async fn the_builds_on_the_list_are_known_without_pricing_it() {
    let app = list_of(vec![plan("Rifter")], |_| RunwayFacts::default()).await;
    let builds = "/api/shopping-list/builds";
    let (status, listed) = send(&app, "GET", builds, Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    let entry = &view(&app).await["entries"][0];
    assert_eq!(
        listed,
        json!({ "builds": [{ "buildId": entry["buildId"], "quantity": 1 }] })
    );

    let entry = format!(
        "/api/shopping-list/entries/{}",
        entry["id"].as_str().unwrap()
    );
    send(&app, "DELETE", &entry, Value::Null).await;
    let (_, listed) = send(&app, "GET", builds, Value::Null).await;
    assert_eq!(listed, json!({ "builds": [] }));
}

#[tokio::test]
async fn purchases_and_buy_orders_are_shown_but_change_nothing() {
    let now = chrono::Utc::now();
    let hour = chrono::Duration::hours(1);
    let mut sell = own_buy(11);
    sell.order.side = MarketOrderSide::Sell;
    let mut corporation = own_buy(12);
    corporation.order.is_corporation = true;
    let sync = |name: &str, orders_allowed, hours| CharacterTradeSync {
        character_name: name.into(),
        orders_allowed,
        orders_synced_at: orders_allowed.then(|| now - hour * hours),
        purchases_synced_at: Some(now - hour * hours),
    };
    let trades = Trades {
        orders: vec![own_buy(10), sell, corporation],
        // The second is from before the Build was added.
        purchases: vec![bought(300, now + hour), bought(500, now - hour)],
        syncs: vec![
            sync("Aura", true, 1),
            sync("Kael", true, 2),
            sync("Vex", false, 3),
        ],
    };
    let app = list_with(
        vec![plan("Rifter")],
        |owner| stock(owner, &[(TRITANIUM, 100)]),
        trades,
    )
    .await;

    let list = view(&app).await;

    let tritanium = item(&list, TRITANIUM);
    assert_eq!(tritanium["quantity"], 1_000);
    assert_eq!(tritanium["bought"], 0);
    assert_eq!(tritanium["toBuy"], 1_000);
    assert_eq!(
        tritanium["orders"],
        json!([{
            "orderId": 10, "characterName": "Aura", "locationName": "Station 60003760",
            "price": "3", "volumeRemain": 200
        }])
    );
    assert_eq!(tritanium["purchases"].as_array().unwrap().len(), 1);
    assert_eq!(tritanium["purchases"][0]["quantity"], 300);
    // One step above the 4.50 order that reaches Jita from Perimeter.
    assert_eq!(tritanium["suggestedBuyPrice"], "4.51");
    assert_eq!(tritanium["ownOrderLeads"], false);

    let synced = &list["synced"];
    assert_eq!(synced["orders"], json!(now - hour * 2));
    assert_eq!(synced["transactions"], json!(now - hour * 3));
    assert_eq!(synced["ordersNotAllowed"], json!(["Vex"]));
}

#[tokio::test]
async fn an_own_order_can_lead_also_for_something_ticked_off() {
    let mut order = own_buy(10);
    order.order.price = "4.6".parse().unwrap();
    order.order.volume_remain = 5_000;
    let trades = Trades {
        orders: vec![order],
        ..Trades::default()
    };
    let app = list_with(vec![plan("Rifter")], |_| RunwayFacts::default(), trades).await;

    let bought = json!({ "typeIds": [TRITANIUM], "bought": true });
    change(&app, "PUT", "/api/shopping-list/bought", bought).await;
    let list = view(&app).await;

    let tritanium = item(&list, TRITANIUM);
    assert_eq!(tritanium["toBuy"], 0);
    assert_eq!(tritanium["orders"][0]["volumeRemain"], 5_000);
    assert_eq!(tritanium["ownOrderLeads"], true);
    assert_eq!(tritanium["suggestedBuyPrice"], Value::Null);
    assert_eq!(list["totals"]["itemsToBuy"], 0);

    // A whole region has no single place to compare prices at.
    let settings = json!({ "market": { "regionId": 10_000_002 } });
    let (status, _) = send(&app, "PUT", "/api/shopping-list/settings", settings).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(item(&view(&app).await, TRITANIUM)["ownOrderLeads"], false);
}
