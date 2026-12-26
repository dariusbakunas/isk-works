use super::*;
use iskworks_core::fitting::{Fit, FitDraft, FitId, FitItem, FitRepository, ModuleState, SlotKind};
use iskworks_core::shopping_list::FakeShoppingList;
use iskworks_core::{
    MarketError, MarketOrderSide, MarketOrderView, MarketScope, Money, RunwayEpic, RunwayFacts,
    RunwayRequirement, RunwayStockPool, StoreError, WorkspaceId,
};
use serde_json::{json, Value};

const TRITANIUM: i64 = 34;
const PYERITE: i64 = 35;
const HULL_SECTION: i64 = 90_001;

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

/// Sells 500 Tritanium at 5 ISK, and nothing else.
struct Market;

#[async_trait]
impl iskworks_core::FakeMarketRepository for Market {
    async fn scoped_order_books(
        &self,
        _: WorkspaceId,
        _: MarketScope,
        type_ids: &[i64],
    ) -> Result<std::collections::BTreeMap<i64, Vec<MarketOrderView>>, MarketError> {
        let order = MarketOrderView {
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
        Ok(type_ids
            .iter()
            .filter(|id| **id == TRITANIUM)
            .map(|id| (*id, vec![order.clone()]))
            .collect())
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

/// A list over `plans`, with their roots already on it in order.
async fn list_of(
    plans: Vec<(FixtureIndustryRepository, BuildId)>,
    facts: impl FnOnce(OwnerId) -> RunwayFacts,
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
    let mut list = FakeShoppingList::default();
    let mut repositories = Vec::new();
    let mut roots = Vec::new();
    for (mut plan, root) in plans {
        for build in plan
            .build
            .iter_mut()
            .chain(plan.linked_builds.get_mut().unwrap())
        {
            build.owner_id = owner_id;
            build.workspace_id = workspace_id;
        }
        let name = plan.build.as_ref().unwrap().name.clone();
        list = list.with_build(workspace_id, root, &name);
        repositories.push(plan);
        roots.push(root);
    }
    let app = build_router(
        AppState::new(Arc::new(workspace))
            .with_industry_repository(Arc::new(Plans {
                plans: repositories,
                unreadable,
            }))
            .with_sde_repository(Arc::new(FixtureSdeRepository))
            .with_inventory_runway_repository(Arc::new(Runway(facts(owner_id))))
            .with_market_repository(Arc::new(Market))
            .with_fit_repository(Arc::new(OneFit(fit())))
            .with_shopping_list_repository(Arc::new(list)),
    );
    for root in roots {
        let body = json!({ "kind": "build", "buildId": root });
        let (status, _) = send(&app, "POST", "/api/shopping-list/entries", body).await;
        assert_eq!(status, StatusCode::CREATED);
    }
    app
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
        assert_eq!(
            of("needed"),
            of("fromStock") + of("bought") + of("onOrder") + of("toBuy"),
            "{item}"
        );
        let sources = item["sources"].as_array().unwrap();
        let sum = |field: &str| -> u64 { sources.iter().map(|s| s[field].as_u64().unwrap()).sum() };
        assert_eq!(
            (of("needed"), of("fromStock")),
            (sum("needed"), sum("fromStock"))
        );
    }
    list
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
async fn two_builds_share_one_stock() {
    // Each needs 100 Tritanium directly and 1,000 through its hull section.
    let app = list_of(vec![plan("First"), plan("Second")], |owner| {
        stock(owner, &[(TRITANIUM, 1_100)])
    })
    .await;

    let list = view(&app).await;

    let tritanium = item(&list, TRITANIUM);
    assert_eq!(tritanium["needed"], 2_200);
    assert_eq!(tritanium["fromStock"], 1_100);
    assert_eq!(tritanium["toBuy"], 1_100);
    assert_eq!(tritanium["sources"][0]["label"], "First");
    assert_eq!(tritanium["sources"][0]["fromStock"], 1_100);
    assert_eq!(tritanium["sources"][1]["fromStock"], 0);
    assert_eq!(list["entries"][0]["shortItems"], 0);
    assert_eq!(list["entries"][1]["shortItems"], 1);
    // Only 500 are for sale at 5 ISK.
    assert_eq!(tritanium["estimatedCost"], "2500.0000");
    assert_eq!(tritanium["partialEstimate"], true);
    assert_eq!(tritanium["category"], "Minerals");
    assert_eq!(
        list["totals"],
        json!({
            "itemsToBuy": 1,
            "estimatedCost": "2500.0000",
            "volumeM3": "11.00",
            "unpricedCount": 0,
            "incomplete": false
        })
    );
    assert_eq!(
        list["market"],
        json!({ "regionId": 10_000_002, "locationId": 60_003_760, "name": "Station 60003760" })
    );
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
    assert_eq!(item(&list, TRITANIUM)["fromStock"], 1_000);
    assert_eq!(item(&list, TRITANIUM)["toBuy"], 100);
}

#[tokio::test]
async fn a_fit_adds_its_hull_modules_and_cargo_per_ship() {
    let app = list_of(Vec::new(), |_| RunwayFacts::default()).await;
    let add = |id: FitId, ships: u64| json!({ "kind": "fit", "fitId": id, "quantity": ships });
    for ships in [2, 1] {
        let (status, _) = send(&app, "POST", "/api/shopping-list/entries", add(FIT, ships)).await;
        assert_eq!(status, StatusCode::CREATED);
    }
    let unknown = add(FitId(uuid::Uuid::nil()), 1);
    let (status, _) = send(&app, "POST", "/api/shopping-list/entries", unknown).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let list = view(&app).await;

    assert_eq!(list["entries"].as_array().unwrap().len(), 1);
    assert_eq!(list["entries"][0]["label"], "Rifter · Tackle Rifter");
    assert_eq!(list["entries"][0]["quantity"], 3);
    assert_eq!(item(&list, 5_876)["needed"], 3);
    assert_eq!(item(&list, HULL_SECTION)["needed"], 3);
    assert_eq!(item(&list, TRITANIUM)["needed"], 120);
}

#[tokio::test]
async fn an_epic_gets_stock_before_a_build_even_when_hidden() {
    let app = list_of(vec![plan("Rifter")], |owner_id| {
        let order_id = iskworks_core::order::OrderId::new();
        RunwayFacts {
            epics: vec![RunwayEpic {
                order_id,
                owner_id,
                display_name: "Ishtar x1".into(),
                created_at: chrono::Utc::now(),
            }],
            requirements: vec![RunwayRequirement {
                order_id,
                type_id: TRITANIUM,
                required: 900,
                reserved: 0,
                consumed: 0,
                unit_cost: None,
            }],
            ..stock(owner_id, &[(TRITANIUM, 1_000)])
        }
    })
    .await;

    let list = view(&app).await;
    assert_eq!(list["epics"][0]["displayName"], "Ishtar x1");
    assert_eq!(list["epics"][0]["shortItems"], 0);
    assert_eq!(item(&list, TRITANIUM)["needed"], 2_000);
    assert_eq!(item(&list, TRITANIUM)["toBuy"], 1_000);

    let settings = json!({ "market": null, "includeEpics": false });
    let (status, _) = send(&app, "PUT", "/api/shopping-list/settings", settings).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let list = view(&app).await;
    assert_eq!(list["includeEpics"], false);
    assert_eq!(list["epics"], json!([]));
    let tritanium = item(&list, TRITANIUM);
    assert_eq!(
        (&tritanium["needed"], &tritanium["toBuy"]),
        (&json!(1_100), &json!(1_000))
    );
}

#[tokio::test]
async fn a_build_that_cannot_be_planned_leaves_the_rest_alone() {
    let (mut broken, broken_id) = plan("Broken");
    // The hull section's producer never got a plan.
    broken.linked_builds.get_mut().unwrap()[0].draft_planning = None;
    let (mut unplanned, unplanned_id) = plan("Unplanned");
    unplanned.build.as_mut().unwrap().draft_planning = None;
    let app = list_of(
        vec![
            (broken, broken_id),
            (unplanned, unplanned_id),
            plan(UNREADABLE),
            plan("Good"),
        ],
        |owner| stock(owner, &[(TRITANIUM, 1_100)]),
    )
    .await;

    let list = view(&app).await;

    let problems: Vec<bool> = list["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["problem"].is_string())
        .collect();
    assert_eq!(problems, [true, true, true, false], "{list}");
    // What storage said stays in the log.
    let unreadable = list["entries"][2]["problem"].as_str().unwrap();
    assert!(!unreadable.contains("bad edge row"), "{unreadable}");
    assert_eq!(list["totals"]["incomplete"], true);
    // The good Build still gets all the stock.
    assert_eq!(item(&list, TRITANIUM)["fromStock"], 1_100);
    assert_eq!(item(&list, TRITANIUM)["toBuy"], 0);
}

#[tokio::test]
async fn invention_and_loose_items_keep_their_own_lines() {
    let app = list_of(Vec::new(), |owner| stock(owner, &[(PYERITE, 15)])).await;
    let invention = json!({
        "kind": "invention", "label": "Ishtar Blueprint", "attempts": 10,
        "lines": [{ "typeId": PYERITE, "quantity": 2 }]
    });
    let (status, added) = send(&app, "POST", "/api/shopping-list/entries", invention).await;
    assert_eq!(status, StatusCode::CREATED);
    let entry = format!(
        "/api/shopping-list/entries/{}",
        added["entryId"].as_str().unwrap()
    );
    let items = json!([
        { "typeId": PYERITE, "quantity": 3 },
        { "typeId": TRITANIUM, "quantity": 40 }
    ]);
    let (status, _) = send(&app, "POST", "/api/shopping-list/items", items).await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    let list = view(&app).await;
    assert_eq!(item(&list, PYERITE)["needed"], 23);
    assert_eq!(item(&list, PYERITE)["toBuy"], 8);
    // Nothing for sale: no cost, rather than a cost of zero.
    assert_eq!(item(&list, PYERITE)["estimatedCost"], Value::Null);
    assert_eq!(list["totals"]["unpricedCount"], 1);
    assert_eq!(list["totals"]["estimatedCost"], "200.0000");

    let (status, _) = send(&app, "PATCH", &entry, json!({ "quantity": 1 })).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let trit = format!("/api/shopping-list/items/{TRITANIUM}");
    let (status, _) = send(&app, "PUT", &trit, json!({ "quantity": 0 })).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let list = view(&app).await;
    assert_eq!(list["items"].as_array().unwrap().len(), 1);
    assert_eq!(item(&list, PYERITE)["needed"], 5);

    let (status, _) = send(&app, "DELETE", &entry, Value::Null).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = send(&app, "DELETE", &entry, Value::Null).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = send(&app, "DELETE", "/api/shopping-list", Value::Null).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(view(&app).await["entries"], json!([]));
}

#[tokio::test]
async fn what_cannot_be_added_is_refused() {
    let app = list_of(Vec::new(), |_| RunwayFacts::default()).await;
    let entries = "/api/shopping-list/entries";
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
async fn the_builds_on_the_list_are_known_without_planning_them() {
    let app = list_of(vec![plan("Rifter")], |_| RunwayFacts::default()).await;
    let builds = "/api/shopping-list/builds";
    let (status, listed) = send(&app, "GET", builds, Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    let entry = &view(&app).await["entries"][0];
    assert_eq!(listed, json!({ "buildIds": [entry["buildId"]] }));

    let entry = format!(
        "/api/shopping-list/entries/{}",
        entry["id"].as_str().unwrap()
    );
    send(&app, "DELETE", &entry, Value::Null).await;
    let (_, listed) = send(&app, "GET", builds, Value::Null).await;
    assert_eq!(listed, json!({ "buildIds": [] }));
}
