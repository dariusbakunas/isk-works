use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use axum::body::{to_bytes, Body};
use axum::http::{Request, StatusCode};
use chrono::Utc;
use iskworks_api::{build_router, AppState};
use iskworks_app::{PlanetaryCharacter, PlanetaryCharacterSource};
use iskworks_core::pi_planner::fixtures::{self, *};
use iskworks_core::pi_planner::{
    DensityWrite, FakePiSavedPlans, NewSavedPlan, PiPlannerInputsRepository,
    PiSavedPlansRepository, PlanetSettingsWrite, StoredDensity, StoredPlanetSettings,
};
use iskworks_core::planetary::{PlanetaryPreferences, PlanetaryPreferencesRepository};
use iskworks_core::{
    ConnectedCharacterId, MarketError, MarketOrderBook, MarketOrderSide, MarketOrderView,
    MarketPriceSource, MarketScope, Money, PriceSourceId, WorkspaceId,
};
use iskworks_sde::{
    ActiveSde, PlanetCommodity, PlanetPinType, PlanetSchematic, PlannerPlanet, SdeError,
    SystemDistance, TypeReference,
};
use rust_decimal::prelude::FromPrimitive;
use rust_decimal::Decimal;
use serde_json::{json, Value};
use tower::ServiceExt;
use uuid::Uuid;

mod support;
use support::workspace::configured_workspace;

const HOME: i64 = 30_000_797;
const LAVA_I: i64 = 40_000_001;
const BARREN_II: i64 = 40_000_002;
const PLASMA_III: i64 = 40_000_003;

/// The planner data as the current SDE has it, or an import that predates
/// it.
struct FakeSde {
    planner_data: bool,
}

#[async_trait]
impl iskworks_sde::FakeSdeRead for FakeSde {
    async fn active_sde(&self) -> Result<Option<ActiveSde>, SdeError> {
        Ok(None)
    }
    async fn search_manufacturing_blueprints(
        &self,
        _: &str,
        _: u32,
    ) -> Result<Vec<iskworks_sde::BlueprintSearchResult>, SdeError> {
        unimplemented!()
    }
    async fn manufacturing_recipe(
        &self,
        _: i64,
    ) -> Result<Option<iskworks_sde::ManufacturingRecipe>, SdeError> {
        unimplemented!()
    }
    async fn search_types(
        &self,
        _: &str,
        _: u32,
    ) -> Result<Vec<iskworks_sde::TypeSearchResult>, SdeError> {
        unimplemented!()
    }
    async fn planet_pin_types(&self) -> Result<Vec<PlanetPinType>, SdeError> {
        Ok(if self.planner_data {
            fixtures::pin_types()
        } else {
            Vec::new()
        })
    }
    async fn planet_schematic_catalogue(&self) -> Result<Vec<PlanetSchematic>, SdeError> {
        Ok(fixtures::schematics())
    }
    async fn planet_commodities(&self) -> Result<BTreeMap<i64, PlanetCommodity>, SdeError> {
        Ok(fixtures::commodities())
    }
    async fn type_reference(&self, ids: &[i64]) -> Result<BTreeMap<i64, TypeReference>, SdeError> {
        let volumes = fixtures::volumes();
        Ok(ids
            .iter()
            .map(|id| {
                (
                    *id,
                    TypeReference {
                        type_name: Some(name(*id)),
                        packaged_volume_m3: volumes.get(id).and_then(|v| Decimal::from_f64(*v)),
                        ..TypeReference::default()
                    },
                )
            })
            .collect())
    }
    async fn type_names(&self, ids: &[i64]) -> Result<BTreeMap<i64, String>, SdeError> {
        Ok(ids.iter().map(|id| (*id, name(*id))).collect())
    }
    async fn systems_within_jumps(
        &self,
        solar_system_id: i64,
        _: u8,
    ) -> Result<Vec<SystemDistance>, SdeError> {
        Ok(if solar_system_id == HOME {
            vec![SystemDistance {
                solar_system_id: HOME,
                name: "Q-3HS5".into(),
                security_status: Some(Decimal::new(-14, 2)),
                region_name: Some("Insmother".into()),
                wormhole: false,
                jumps: 0,
            }]
        } else {
            Vec::new()
        })
    }
    async fn planets_in_systems(&self, _: &[i64]) -> Result<Vec<PlannerPlanet>, SdeError> {
        let planet = |planet_id, index: i64, type_id| PlannerPlanet {
            planet_id,
            name: format!("Q-3HS5 {}", ["I", "II", "III"][index as usize - 1]),
            solar_system_id: HOME,
            celestial_index: index,
            type_id,
            radius_m: Some(5_000_000),
        };
        Ok(vec![
            planet(LAVA_I, 1, LAVA),
            planet(BARREN_II, 2, BARREN),
            planet(PLASMA_III, 3, PLASMA),
        ])
    }
}

fn name(type_id: i64) -> String {
    match type_id {
        BASE_METALS => "Base Metals",
        NOBLE_METALS => "Noble Metals",
        HEAVY_METALS => "Heavy Metals",
        NON_CS_CRYSTALS => "Non-CS Crystals",
        ROBOTICS => "Robotics",
        BARREN => "Planet (Barren)",
        _ => return format!("Type {type_id}"),
    }
    .to_string()
}

/// Prices every product at best buy 1000 / best sell 1100, Robotics at
/// 75 000.
#[derive(Default)]
struct FakeMarket {
    requested: Mutex<Vec<i64>>,
    scopes: Mutex<Vec<MarketScope>>,
}

#[async_trait]
impl iskworks_core::FakeMarketRepository for FakeMarket {
    async fn scoped_order_books(
        &self,
        _: WorkspaceId,
        scope: MarketScope,
        type_ids: &[i64],
    ) -> Result<BTreeMap<i64, Vec<MarketOrderView>>, MarketError> {
        self.requested.lock().unwrap().extend_from_slice(type_ids);
        self.scopes.lock().unwrap().push(scope);
        let order = |type_id: i64, price: i64, side| MarketOrderView {
            observation_id: None,
            import_batch_id: None,
            imported_file_id: None,
            order_id: type_id * 10 + price % 7,
            type_id,
            type_name: String::new(),
            side,
            price: Money(Decimal::from(price)),
            remaining_volume: 1_000_000,
            entered_volume: 1_000_000,
            minimum_volume: 1,
            order_range: 0,
            issued_at: Utc::now(),
            duration_days: 90,
            observed_at: Utc::now(),
            revalidated_at: None,
            location_id: 60_003_760,
            solar_system_id: 30_000_142,
            region_id: 10_000_002,
            jumps: 0,
        };
        Ok(type_ids
            .iter()
            .map(|type_id| {
                let buy = if *type_id == ROBOTICS { 75_000 } else { 1_000 };
                (
                    *type_id,
                    vec![
                        order(*type_id, buy, MarketOrderSide::Buy),
                        order(*type_id, buy + 100, MarketOrderSide::Sell),
                    ],
                )
            })
            .collect())
    }
    async fn resolve_type_name(&self, _: i64) -> Result<Option<String>, MarketError> {
        unimplemented!()
    }
    async fn location_names(
        &self,
        _: WorkspaceId,
        _: &[i64],
    ) -> Result<BTreeMap<i64, String>, MarketError> {
        unimplemented!()
    }
    async fn save_location_names(
        &self,
        _: WorkspaceId,
        _: Vec<iskworks_core::ResolvedMarketLocation>,
    ) -> Result<(), MarketError> {
        unimplemented!()
    }
    async fn imported_file_checksums(
        &self,
        _: WorkspaceId,
        _: &[String],
    ) -> Result<BTreeSet<String>, MarketError> {
        unimplemented!()
    }
    async fn commit_import(
        &self,
        _: WorkspaceId,
        _: Vec<iskworks_core::ResolvedMarketExport>,
        _: u64,
        _: Vec<String>,
    ) -> Result<iskworks_core::MarketImportBatch, MarketError> {
        unimplemented!()
    }
    async fn list_imports(
        &self,
        _: WorkspaceId,
    ) -> Result<Vec<iskworks_core::MarketImportBatch>, MarketError> {
        unimplemented!()
    }
    async fn get_import(
        &self,
        _: WorkspaceId,
        _: iskworks_core::MarketImportBatchId,
    ) -> Result<iskworks_core::MarketImportBatch, MarketError> {
        unimplemented!()
    }
    async fn get_order_book(
        &self,
        _: WorkspaceId,
        _: i64,
        _: i64,
        _: Option<iskworks_core::MarketImportBatchId>,
    ) -> Result<MarketOrderBook, MarketError> {
        unimplemented!()
    }
    async fn get_market_price_source(
        &self,
        _: WorkspaceId,
        _: PriceSourceId,
    ) -> Result<MarketPriceSource, MarketError> {
        unimplemented!()
    }
}

#[derive(Default)]
struct FakeInputs {
    densities: Mutex<BTreeMap<(i64, i64), StoredDensity>>,
    settings: Mutex<BTreeMap<i64, StoredPlanetSettings>>,
}

#[async_trait]
impl PiPlannerInputsRepository for FakeInputs {
    async fn densities(
        &self,
        _: WorkspaceId,
        _: &[i64],
    ) -> Result<Vec<StoredDensity>, iskworks_core::StoreError> {
        Ok(self.densities.lock().unwrap().values().cloned().collect())
    }
    async fn save_densities(
        &self,
        _: WorkspaceId,
        writes: &[DensityWrite],
    ) -> Result<(), iskworks_core::StoreError> {
        let mut densities = self.densities.lock().unwrap();
        for write in writes {
            let key = (write.planet_id, write.resource_type_id);
            if write.clears() {
                densities.remove(&key);
            } else {
                densities.insert(
                    key,
                    StoredDensity {
                        planet_id: write.planet_id,
                        resource_type_id: write.resource_type_id,
                        density_pct: write.density_pct,
                        head_value: write.head_value,
                        updated_at: Utc::now(),
                    },
                );
            }
        }
        Ok(())
    }
    async fn planet_settings(
        &self,
        _: WorkspaceId,
        _: &[i64],
    ) -> Result<Vec<StoredPlanetSettings>, iskworks_core::StoreError> {
        Ok(self.settings.lock().unwrap().values().cloned().collect())
    }
    async fn save_planet_settings(
        &self,
        _: WorkspaceId,
        writes: &[PlanetSettingsWrite],
    ) -> Result<(), iskworks_core::StoreError> {
        let mut settings = self.settings.lock().unwrap();
        for write in writes {
            if write.clears() {
                settings.remove(&write.planet_id);
            } else {
                settings.insert(
                    write.planet_id,
                    StoredPlanetSettings {
                        planet_id: write.planet_id,
                        customs_rate: write.customs_rate,
                        contested: write.contested,
                        updated_at: Utc::now(),
                    },
                );
            }
        }
        Ok(())
    }
}

struct FakeCharacters;

#[async_trait]
impl PlanetaryCharacterSource for FakeCharacters {
    async fn planetary_characters(
        &self,
        _: WorkspaceId,
    ) -> Result<Vec<PlanetaryCharacter>, iskworks_core::StoreError> {
        Ok(vec![PlanetaryCharacter {
            connection_id: ConnectedCharacterId(Uuid::from_u128(1)),
            eve_character_id: 2_119_000_001,
            name: "Valka".into(),
            scope_granted: true,
            planets_source: None,
            skills_summary: Some(json!({ "skills": [
                { "skill_id": 2495, "trained_skill_level": 4 },
                { "skill_id": 2505, "trained_skill_level": 3 },
            ]})),
        }])
    }
}

#[derive(Default)]
struct FakePreferences;

#[async_trait]
impl PlanetaryPreferencesRepository for FakePreferences {
    async fn planetary_preferences(
        &self,
        _: WorkspaceId,
    ) -> Result<PlanetaryPreferences, iskworks_core::StoreError> {
        Ok(PlanetaryPreferences::default())
    }
    async fn save_planetary_preferences(
        &self,
        _: WorkspaceId,
        _: &PlanetaryPreferences,
    ) -> Result<(), iskworks_core::StoreError> {
        Ok(())
    }
}

struct Harness {
    app: axum::Router,
    market: Arc<FakeMarket>,
    saved: Arc<FakePiSavedPlans>,
}

fn harness(planner_data: bool) -> Harness {
    let market = Arc::new(FakeMarket::default());
    let saved = Arc::new(FakePiSavedPlans::default());
    let app = build_router(
        AppState::new(Arc::new(configured_workspace("PI Planner Test")))
            .with_sde_repository(Arc::new(FakeSde { planner_data }))
            .with_market_repository(market.clone())
            .with_pi_planner_repository(Arc::new(FakeInputs::default()))
            .with_pi_saved_plans_repository(saved.clone())
            .with_planetary_repositories(Arc::new(FakeCharacters), Arc::new(FakePreferences)),
    );
    Harness { app, market, saved }
}

async fn send(app: &axum::Router, request: Request<Body>) -> (StatusCode, Value) {
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn get(uri: &str) -> Request<Body> {
    Request::get(uri).body(Body::empty()).unwrap()
}

fn with_json(method: &str, uri: &str, body: &Value) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

fn scenario() -> Value {
    json!({
        "homeSystemId": HOME,
        "radius": 0,
        "characters": [{ "interplanetaryConsolidation": 4, "commandCenterUpgrades": 4 }],
        "defaultCustomsRate": "0.1",
        "resetDays": 3,
        "haulDays": 3,
        "upliftAtLogin": true,
        "buyIntermediates": false
    })
}

const PLANETS: &str = "/api/planetary/planner/planets?systemId=30000797&radius=0";

#[tokio::test]
async fn entered_densities_and_settings_show_on_the_planets() {
    let harness = harness(true);
    let (status, _) = send(
        &harness.app,
        with_json(
            "PUT",
            "/api/planetary/planner/densities",
            &json!([
                { "planetId": BARREN_II, "resourceTypeId": BASE_METALS, "densityPct": "58" },
                { "planetId": BARREN_II, "resourceTypeId": NOBLE_METALS, "headValue": "160.5" },
            ]),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = send(
        &harness.app,
        with_json(
            "PUT",
            "/api/planetary/planner/planet-settings",
            &json!([{ "planetId": BARREN_II, "customsRate": "0.05", "contested": true }]),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    let (status, body) = send(&harness.app, get(PLANETS)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["systems"][0]["name"], "Q-3HS5");
    assert_eq!(body["systems"][0]["securityStatus"], "-0.14");
    assert_eq!(body["systems"][0]["band"], "null");
    let barren = &body["planets"][1];
    assert_eq!(barren["name"], "Q-3HS5 II");
    assert_eq!(barren["typeName"], "Planet (Barren)");
    assert_eq!(barren["customsRate"], "0.05");
    assert_eq!(barren["contested"], true);
    let resource = |name: &str| {
        barren["resources"]
            .as_array()
            .unwrap()
            .iter()
            .find(|resource| resource["name"] == name)
            .unwrap()
            .clone()
    };
    assert_eq!(resource("Base Metals")["densityPct"], "58");
    assert_eq!(resource("Base Metals")["defaultDensityPct"], "25");
    assert_eq!(resource("Noble Metals")["headValue"], "160.5");
    assert!(resource("Noble Metals")["updatedAt"].is_string());
}

#[tokio::test]
async fn out_of_range_inputs_are_rejected() {
    let harness = harness(true);
    for (uri, body) in [
        (
            "/api/planetary/planner/densities",
            json!([{ "planetId": LAVA_I, "resourceTypeId": BASE_METALS, "densityPct": "101" }]),
        ),
        (
            "/api/planetary/planner/densities",
            json!([{ "planetId": LAVA_I, "resourceTypeId": BASE_METALS, "headValue": "0" }]),
        ),
        (
            "/api/planetary/planner/planet-settings",
            json!([{ "planetId": LAVA_I, "customsRate": "1.2" }]),
        ),
    ] {
        let (status, response) = send(&harness.app, with_json("PUT", uri, &body)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}: {response}");
        assert_eq!(response["error"]["code"], "validation_failed");
    }

    let (status, _) = send(
        &harness.app,
        get("/api/planetary/planner/planets?systemId=30000797&radius=6"),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let mut bad = scenario();
    bad["resetDays"] = json!(5);
    let (status, _) = send(
        &harness.app,
        with_json("POST", "/api/planetary/planner/rank", &bad),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn rank_returns_priced_products_as_decimal_strings() {
    let harness = harness(true);
    send(
        &harness.app,
        with_json(
            "PUT",
            "/api/planetary/planner/densities",
            &json!([
                { "planetId": LAVA_I, "resourceTypeId": HEAVY_METALS, "densityPct": "50" },
                { "planetId": LAVA_I, "resourceTypeId": NON_CS_CRYSTALS, "densityPct": "44" },
                { "planetId": BARREN_II, "resourceTypeId": BASE_METALS, "densityPct": "58" },
                { "planetId": BARREN_II, "resourceTypeId": NOBLE_METALS, "headValue": "160" },
            ]),
        ),
    )
    .await;

    let (status, body) = send(
        &harness.app,
        with_json("POST", "/api/planetary/planner/rank", &scenario()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["availableColonies"], 5);
    let robotics = body["ranked"]
        .as_array()
        .unwrap()
        .iter()
        .find(|product| product["typeId"] == ROBOTICS)
        .expect("Robotics is ranked");
    assert_eq!(robotics["name"], "Robotics");
    assert_eq!(robotics["tier"], 3);
    assert!(robotics["iskPerMonth"].is_string());
    assert!(robotics["confidence"].is_string());
    assert!(robotics["effort"]["haulRunsPerWeek"].is_string());
    let noble = robotics["inputs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|input| input["resourceTypeId"] == NOBLE_METALS)
        .unwrap();
    assert_eq!(noble["planetName"], "Q-3HS5 II");
    assert_eq!(noble["source"], "headValue");
    // Every product was priced.
    assert!(harness.market.requested.lock().unwrap().contains(&ROBOTICS));
}

#[tokio::test]
async fn a_scenario_without_a_market_prices_at_the_workspace_default() {
    let harness = harness(true);
    for path in ["rank", "solve"] {
        let (status, body) = send(
            &harness.app,
            with_json(
                "POST",
                &format!("/api/planetary/planner/{path}"),
                &scenario(),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(
            body["market"],
            json!({ "regionId": 10_000_002, "locationId": 60_003_760 }),
            "{path}"
        );
    }
    let scopes = harness.market.scopes.lock().unwrap();
    assert!(scopes
        .iter()
        .all(|scope| *scope == iskworks_core::DEFAULT_MARKET_SCOPE));
}

#[tokio::test]
async fn a_scenario_prices_at_the_market_it_names() {
    let harness = harness(true);
    let staging = json!({ "regionId": 10_000_060, "locationId": 1_035_466_617_946_i64 });
    let mut priced_at_staging = scenario();
    priced_at_staging["market"] = staging.clone();
    for path in ["rank", "solve"] {
        let (status, body) = send(
            &harness.app,
            with_json(
                "POST",
                &format!("/api/planetary/planner/{path}"),
                &priced_at_staging,
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["market"], staging, "{path}");
    }
    let scopes = harness.market.scopes.lock().unwrap();
    assert!(!scopes.is_empty());
    assert!(scopes.iter().all(|scope| *scope
        == MarketScope {
            region_id: 10_000_060,
            location_id: Some(1_035_466_617_946),
        }));
}

#[tokio::test]
async fn unscanned_planets_rank_only_when_estimated() {
    let harness = harness(true);
    let (status, body) = send(
        &harness.app,
        with_json("POST", "/api/planetary/planner/rank", &scenario()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["ranked"], json!([]));
    let robotics = body["outOfReach"]
        .as_array()
        .unwrap()
        .iter()
        .find(|product| product["typeId"] == ROBOTICS)
        .unwrap();
    assert_eq!(robotics["reason"]["kind"], "notScanned");
    assert!(robotics["reason"]["name"].is_string());

    let mut estimating = scenario();
    estimating["estimateUnscanned"] = json!(true);
    let (status, body) = send(
        &harness.app,
        with_json("POST", "/api/planetary/planner/rank", &estimating),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(!body["ranked"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn characters_prefill_pi_skills() {
    let harness = harness(true);
    let (status, body) = send(&harness.app, get("/api/planetary/planner/characters")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body,
        json!([{
            "eveCharacterId": 2_119_000_001_i64,
            "name": "Valka",
            "interplanetaryConsolidation": 4,
            "commandCenterUpgrades": 3,
        }])
    );
}

#[tokio::test]
async fn solve_returns_a_plan_with_what_ifs() {
    let harness = harness(true);
    send(
        &harness.app,
        with_json(
            "PUT",
            "/api/planetary/planner/densities",
            &json!([
                { "planetId": LAVA_I, "resourceTypeId": HEAVY_METALS, "densityPct": "50" },
                { "planetId": LAVA_I, "resourceTypeId": NON_CS_CRYSTALS, "densityPct": "44" },
                { "planetId": BARREN_II, "resourceTypeId": BASE_METALS, "densityPct": "58" },
                { "planetId": BARREN_II, "resourceTypeId": NOBLE_METALS, "headValue": "160" },
            ]),
        ),
    )
    .await;
    let mut two = scenario();
    two["characters"] = json!([
        { "interplanetaryConsolidation": 2, "commandCenterUpgrades": 4 },
        { "interplanetaryConsolidation": 2, "commandCenterUpgrades": 4 },
    ]);

    let (status, body) = send(
        &harness.app,
        with_json("POST", "/api/planetary/planner/solve", &two),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let plan = &body["plan"];
    assert!(plan["iskPerMonth"].is_string());
    let colonies = plan["colonies"].as_array().unwrap();
    assert!(!colonies.is_empty() && colonies.len() <= 6, "{plan}");
    let first = &colonies[0];
    assert_eq!(first["index"], 0);
    assert!(first["planetName"].as_str().unwrap().starts_with("Q-3HS5"));
    assert!(["extraction", "factory"].contains(&first["role"].as_str().unwrap()));
    assert!(first["cpuUsed"].is_string());
    assert_eq!(first["systemId"], HOME);
    assert_eq!(first["systemName"], "Q-3HS5");
    // Both characters' colonies sit in the one home system.
    let systems = plan["systemsByCharacter"].as_array().unwrap();
    assert_eq!(systems.len(), 2, "{plan}");
    for (character, count) in systems.iter().enumerate() {
        let used = colonies
            .iter()
            .any(|colony| colony["character"] == character);
        assert_eq!(count, &json!(u32::from(used)), "{plan}");
    }
    // Flows end at the market or a colony index.
    assert!(plan["flows"]
        .as_array()
        .unwrap()
        .iter()
        .any(|flow| flow["to"].is_null()));
    let what_ifs = &body["whatIfs"];
    assert_eq!(what_ifs["grid"].as_array().unwrap().len(), 12);
    assert_eq!(what_ifs["perCharacter"].as_array().unwrap().len(), 2);
    assert_eq!(what_ifs["perRadius"][0]["jumps"], 0);
    assert_eq!(plan["systemsOverLimit"], false);
    assert!(what_ifs["withoutSystemLimit"].is_null(), "no limit set");
}

#[tokio::test]
async fn solve_with_exclusive_hotspots_shares_none() {
    let harness = harness(true);
    let mut two = scenario();
    two["estimateUnscanned"] = json!(true);
    two["characters"] = json!([
        { "interplanetaryConsolidation": 4, "commandCenterUpgrades": 4 },
        { "interplanetaryConsolidation": 4, "commandCenterUpgrades": 4 },
    ]);
    let (status, body) = send(
        &harness.app,
        with_json("POST", "/api/planetary/planner/solve", &two),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let shared = body["plan"]["sharedHotspots"].as_array().unwrap();
    assert!(!shared.is_empty(), "the free plan shares: {body}");

    two["exclusiveHotspots"] = json!(true);
    let (status, body) = send(
        &harness.app,
        with_json("POST", "/api/planetary/planner/solve", &two),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["plan"]["sharedHotspots"], json!([]), "{body}");
}

#[tokio::test]
async fn solve_with_a_systems_limit_prices_it() {
    let harness = harness(true);
    let mut limited = scenario();
    limited["estimateUnscanned"] = json!(true);
    limited["maxSystemsPerCharacter"] = json!(1);
    let (status, body) = send(
        &harness.app,
        with_json("POST", "/api/planetary/planner/solve", &limited),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["plan"]["systemsOverLimit"], false, "{body}");
    assert!(body["plan"]["systemsByCharacter"]
        .as_array()
        .unwrap()
        .iter()
        .all(|count| count.as_u64().unwrap() <= 1));
    assert!(body["whatIfs"]["withoutSystemLimit"].is_string(), "{body}");

    limited["maxSystemsPerCharacter"] = json!(0);
    let (status, _) = send(
        &harness.app,
        with_json("POST", "/api/planetary/planner/solve", &limited),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn solve_for_a_target_sells_only_that_product() {
    let harness = harness(true);
    let mut targeted = scenario();
    targeted["estimateUnscanned"] = json!(true);
    targeted["targetTypeId"] = json!(TOXIC_METALS);
    let (status, body) = send(
        &harness.app,
        with_json("POST", "/api/planetary/planner/solve", &targeted),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let market = body["plan"]["flows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|flow| flow["to"].is_null())
        .collect::<Vec<_>>();
    assert!(!market.is_empty(), "{body}");
    assert!(market.iter().all(|flow| flow["typeId"] == TOXIC_METALS));
}

#[tokio::test]
async fn every_planned_colony_carries_its_template() {
    let harness = harness(true);
    let mut estimated = scenario();
    estimated["estimateUnscanned"] = json!(true);
    let (status, body) = send(
        &harness.app,
        with_json("POST", "/api/planetary/planner/solve", &estimated),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let colonies = body["plan"]["colonies"].as_array().unwrap();
    assert!(!colonies.is_empty(), "{body}");
    for colony in colonies {
        let template = &colony["template"];
        let setup = &colony["setup"];
        let pins = template["pins"].as_array().unwrap();
        assert_eq!(pins[0]["kind"], "launchpad");
        let extractors = pins.iter().filter(|pin| pin["kind"] == "extractor").count();
        assert_eq!(extractors as u64, setup["ecus"].as_u64().unwrap());
        assert_eq!(template["links"].as_array().unwrap().len(), pins.len() - 1);
        let exported: Value = serde_json::from_str(template["json"].as_str().unwrap()).unwrap();
        assert_eq!(exported["P"].as_array().unwrap().len(), pins.len());
        assert_eq!(exported["P"][0]["T"], pins[0]["typeId"]);
        assert!(exported["Cmt"]
            .as_str()
            .unwrap()
            .starts_with("ISK Works · "));
    }
}

#[tokio::test]
async fn solve_validates_the_scenario() {
    let harness = harness(true);
    let mut bad = scenario();
    bad["haulDays"] = json!(5);
    let (status, body) = send(
        &harness.app,
        with_json("POST", "/api/planetary/planner/solve", &bad),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
}

#[tokio::test]
async fn an_sde_without_planner_data_is_a_409() {
    let harness = harness(false);
    for request in [
        get(PLANETS),
        get(PRODUCTS),
        with_json("POST", "/api/planetary/planner/rank", &scenario()),
        with_json("POST", RECOMMEND, &making(json!([{ "typeId": ROBOTICS }]))),
        with_json("POST", "/api/planetary/planner/solve", &scenario()),
    ] {
        let (status, body) = send(&harness.app, request).await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["error"]["code"], "sde_missing_planner_data");
    }
}

/// Solves the estimated scenario and returns the body the Plan tab would save.
async fn save_body(harness: &Harness, name: &str) -> Value {
    let mut request = scenario();
    request["estimateUnscanned"] = json!(true);
    let (status, solution) = send(
        &harness.app,
        with_json("POST", "/api/planetary/planner/solve", &request),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{solution}");
    request["characterNames"] = json!(["Valka"]);
    json!({ "name": name, "scenario": request, "solution": solution })
}

#[tokio::test]
async fn a_saved_plan_reopens_unchanged_and_keeps_its_ticks() {
    let harness = harness(true);
    let body = save_body(&harness, "Q-3HS5 · first").await;
    let (status, saved) = send(
        &harness.app,
        with_json("POST", "/api/planetary/plans", &body),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{saved}");
    let id = saved["id"].as_str().unwrap().to_string();
    assert_eq!(saved["name"], "Q-3HS5 · first");
    assert_eq!(saved["snapshotVersion"], 1);
    assert_eq!(saved["homeSystemName"], "Q-3HS5");
    assert_eq!(saved["setUp"], 0);

    let (status, list) = send(&harness.app, get("/api/planetary/plans")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!(list[0]["id"], id.as_str());
    assert!(
        list[0].get("solution").is_none(),
        "the list leaves snapshots out"
    );

    let (status, reopened) = send(&harness.app, get(&format!("/api/planetary/plans/{id}"))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(reopened["solution"], body["solution"]);
    assert_eq!(reopened["scenario"], body["scenario"]);

    let (status, ticked) = send(
        &harness.app,
        with_json(
            "PATCH",
            &format!("/api/planetary/plans/{id}"),
            &json!({ "setUpColonies": [0] }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{ticked}");
    assert_eq!(ticked["setUpColonies"], json!([0]));
    assert_eq!(ticked["setUp"], 1);

    let (status, _) = send(
        &harness.app,
        with_json(
            "PATCH",
            &format!("/api/planetary/plans/{id}"),
            &json!({ "setUpColonies": [999] }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let delete = Request::delete(format!("/api/planetary/plans/{id}"))
        .body(Body::empty())
        .unwrap();
    let (status, _) = send(&harness.app, delete).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = send(&harness.app, get(&format!("/api/planetary/plans/{id}"))).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn saving_junk_is_rejected() {
    let harness = harness(true);
    let mut body = save_body(&harness, "Plan").await;
    body["solution"] = json!({ "plan": {} });
    let (status, _) = send(
        &harness.app,
        with_json("POST", "/api/planetary/plans", &body),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn another_workspaces_plan_is_not_found() {
    let harness = harness(true);
    let body = save_body(&harness, "Elsewhere").await;
    let elsewhere = WorkspaceId(Uuid::from_u128(42));
    let saved = harness
        .saved
        .create_saved_plan(
            elsewhere,
            NewSavedPlan {
                name: "Elsewhere".to_string(),
                snapshot_version: 1,
                scenario: body["scenario"].clone(),
                solution: body["solution"].clone(),
                isk_per_month: Decimal::ONE,
                colonies: 1,
                home_system_id: HOME,
                home_system_name: None,
                price_observed_at: None,
            },
        )
        .await
        .unwrap();
    let id = saved.summary.id;

    let (status, list) = send(&harness.app, get("/api/planetary/plans")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(list.as_array().unwrap().is_empty());
    let (status, _) = send(&harness.app, get(&format!("/api/planetary/plans/{id}"))).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = send(
        &harness.app,
        with_json(
            "PATCH",
            &format!("/api/planetary/plans/{id}"),
            &json!({ "name": "Mine now" }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

const PRODUCTS: &str = "/api/planetary/planner/products";
const RECOMMEND: &str = "/api/planetary/planner/recommend";

fn making(targets: Value) -> Value {
    let mut request = scenario();
    request["targets"] = targets;
    request
}

#[tokio::test]
async fn products_need_no_home_system() {
    let harness = harness(true);
    let (status, body) = send(&harness.app, get(PRODUCTS)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let products = body.as_array().unwrap();
    assert_eq!(products.len(), 8);
    assert_eq!(products[0]["tier"], 1);
    assert_eq!(
        products[7],
        json!({ "typeId": ROBOTICS, "name": "Robotics", "tier": 3 })
    );
}

#[tokio::test]
async fn recommend_lists_planets_and_what_to_scan_before_anything_is_scanned() {
    let harness = harness(true);
    let request = making(json!([{ "typeId": ROBOTICS, "unitsPerWeek": "1000" }]));
    let (status, body) = send(&harness.app, with_json("POST", RECOMMEND, &request)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let resources = body["resources"].as_array().unwrap();
    let names = resources
        .iter()
        .map(|resource| resource["name"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(
        names,
        [
            "Base Metals",
            "Noble Metals",
            "Heavy Metals",
            "Non-CS Crystals"
        ]
    );
    assert_eq!(resources[0]["neededBy"], json!([ROBOTICS]));
    let best = &resources[0]["planets"][0];
    // The Plasma planet has all four resources.
    assert_eq!(best["planetId"], PLASMA_III);
    assert_eq!(best["planetName"], "Q-3HS5 III");
    assert_eq!(best["systemName"], "Q-3HS5");
    assert_eq!(best["source"], "default");
    assert_eq!(best["densityPct"], Value::Null);
    assert_eq!(best["alsoHas"].as_array().unwrap().len(), 3);
    assert_eq!(body["scanFirst"].as_array().unwrap().len(), 1);
    assert_eq!(body["scanFirst"][0]["planetId"], PLASMA_III);
    assert_eq!(
        body["scanFirst"][0]["resources"].as_array().unwrap().len(),
        4
    );
    assert_eq!(body["factories"]["any"].as_array().unwrap().len(), 3);
    assert_eq!(body["factories"]["any"][0]["customsRate"], "0.1");
    assert_eq!(body["factories"]["highTech"], json!([]));
    assert_eq!(body["unreachable"], json!([]));
    assert!(
        harness.market.requested.lock().unwrap().is_empty(),
        "recommendations need no prices"
    );
}

#[tokio::test]
async fn recommend_shows_the_readings_entered() {
    let harness = harness(true);
    let densities = json!([
        { "planetId": BARREN_II, "resourceTypeId": BASE_METALS, "densityPct": "58" },
        { "planetId": LAVA_I, "resourceTypeId": BASE_METALS, "densityPct": "3" },
        { "planetId": BARREN_II, "resourceTypeId": NOBLE_METALS, "headValue": "160" },
    ]);
    let (status, _) = send(
        &harness.app,
        with_json("PUT", "/api/planetary/planner/densities", &densities),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    // An older client's single target reads the same.
    let mut request = scenario();
    request["targetTypeId"] = json!(MECHANICAL_PARTS);
    let (status, body) = send(&harness.app, with_json("POST", RECOMMEND, &request)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let base = body["resources"][0]["planets"].as_array().unwrap();
    let order = base
        .iter()
        .map(|planet| planet["planetId"].as_i64().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(order, [BARREN_II, PLASMA_III, LAVA_I]);
    assert_eq!(base[0]["densityPct"], "58");
    assert_eq!(base[0]["source"], "scanned");
    assert_eq!(base[0]["belowDefault"], false);
    assert_eq!(base[2]["belowDefault"], true);
    let noble = &body["resources"][1]["planets"][0];
    assert_eq!(noble["source"], "headValue");
    assert_eq!(noble["headValue"], "160");
    assert_eq!(body["scanFirst"], json!([]));
}

#[tokio::test]
async fn targets_are_validated() {
    let harness = harness(true);
    let eleven = (0..11)
        .map(|_| json!({ "typeId": ROBOTICS }))
        .collect::<Vec<_>>();
    for targets in [
        json!([]),
        json!(eleven),
        json!([{ "typeId": ROBOTICS }, { "typeId": ROBOTICS }]),
        json!([{ "typeId": BASE_METALS }]),
        json!([{ "typeId": 34 }]),
        json!([{ "typeId": ROBOTICS, "unitsPerWeek": "0" }]),
        json!([{ "typeId": ROBOTICS, "unitsPerWeek": "-5" }]),
    ] {
        let (status, body) = send(
            &harness.app,
            with_json("POST", RECOMMEND, &making(targets.clone())),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{targets}: {body}");
    }
}

#[tokio::test]
async fn solve_reports_every_target() {
    let harness = harness(true);
    let mut request = making(json!([
        { "typeId": MECHANICAL_PARTS, "unitsPerWeek": "100" },
        { "typeId": TOXIC_METALS },
        { "typeId": ROBOTICS, "unitsPerWeek": "1000000" },
    ]));
    request["estimateUnscanned"] = json!(true);
    let (status, body) = send(
        &harness.app,
        with_json("POST", "/api/planetary/planner/solve", &request),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let targets = body["plan"]["targets"].as_array().unwrap();
    assert_eq!(targets.len(), 3);
    assert_eq!(targets[0]["typeId"], MECHANICAL_PARTS);
    assert_eq!(targets[0]["wantedPerWeek"], "100");
    assert_eq!(targets[0]["explicit"], true);
    // One factory: 40 an hour.
    assert_eq!(targets[1]["wantedPerWeek"], "6720");
    assert_eq!(targets[1]["explicit"], false);
    assert_eq!(targets[2]["name"], "Robotics");
    assert_eq!(targets[2]["outcome"], "short");
    assert_eq!(targets[2]["reason"], Value::Null);
    assert_eq!(targets[2]["unpriced"], false);
    let what_ifs = &body["whatIfs"];
    assert_eq!(what_ifs["perCharacterShort"], json!([true]));
    assert!(what_ifs["grid"]
        .as_array()
        .unwrap()
        .iter()
        .all(|cell| cell["short"] == true));
}

#[tokio::test]
async fn solve_says_why_a_target_is_unreachable() {
    let harness = harness(true);
    let request = making(json!([{ "typeId": TOXIC_METALS }]));
    let (status, body) = send(
        &harness.app,
        with_json("POST", "/api/planetary/planner/solve", &request),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["plan"]["colonies"], json!([]));
    let target = &body["plan"]["targets"][0];
    assert_eq!(target["outcome"], "unreachable");
    assert_eq!(target["reason"]["kind"], "notScanned");
    assert_eq!(target["reason"]["name"], "Heavy Metals");
}

#[tokio::test]
async fn a_plan_saved_before_targets_were_reported_opens_and_saves_again() {
    let harness = harness(true);
    let mut body = save_body(&harness, "Before targets").await;
    let object = |value: &mut Value, key: &str| {
        value.as_object_mut().unwrap().remove(key).unwrap();
    };
    object(&mut body["solution"]["plan"], "targets");
    let what_ifs = &mut body["solution"]["whatIfs"];
    object(what_ifs, "perCharacterShort");
    object(what_ifs, "withoutSystemLimitShort");
    for list in ["perRadius", "grid"] {
        for entry in what_ifs[list].as_array_mut().unwrap() {
            object(entry, "short");
        }
    }
    for entry in what_ifs["scanFirst"].as_array_mut().unwrap() {
        object(entry, "decidesTarget");
    }
    body["scenario"]["targetTypeId"] = json!(ROBOTICS);
    let mut reopened = body.clone();
    for _ in 0..2 {
        let (status, saved) = send(
            &harness.app,
            with_json("POST", "/api/planetary/plans", &reopened),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{saved}");
        let id = saved["id"].as_str().unwrap();
        let (status, plan) = send(&harness.app, get(&format!("/api/planetary/plans/{id}"))).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(plan["solution"], body["solution"]);
        reopened["solution"] = plan["solution"].clone();
        reopened["scenario"] = plan["scenario"].clone();
        reopened["name"] = json!("Again");
    }
}

#[tokio::test]
async fn a_solved_plan_with_targets_can_be_saved() {
    let harness = harness(true);
    let reading = json!([
        { "planetId": LAVA_I, "resourceTypeId": HEAVY_METALS, "densityPct": "60" },
    ]);
    let (status, _) = send(
        &harness.app,
        with_json("PUT", "/api/planetary/planner/densities", &reading),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    // The web app sends an amount left open as an explicit null.
    let mut request = making(json!([
        { "typeId": TOXIC_METALS, "unitsPerWeek": null },
        { "typeId": ROBOTICS, "unitsPerWeek": "100" },
    ]));
    let (status, solution) = send(
        &harness.app,
        with_json("POST", "/api/planetary/planner/solve", &request),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{solution}");
    // One is made; the other is saved with its reason.
    assert_eq!(solution["plan"]["targets"][0]["outcome"], "met");
    assert_eq!(solution["plan"]["targets"][1]["outcome"], "unreachable");
    request["characterNames"] = json!(["Valka"]);
    let body = json!({ "name": "Targets", "scenario": request, "solution": solution });
    let (status, saved) = send(
        &harness.app,
        with_json("POST", "/api/planetary/plans", &body),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{saved}");
}
