use std::collections::BTreeMap;
use std::str::FromStr;
use std::sync::Mutex;

use async_trait::async_trait;
use chrono::Utc;
use iskworks_core::pi_planner::fixtures::{self, *};
use iskworks_core::pi_planner::{StoredDensity, StoredPlanetSettings};
use iskworks_core::{
    ConnectedCharacterId, MarketImportBatch, MarketImportBatchId, MarketOrderBook, MarketOrderSide,
    MarketOrderView, MarketPriceSource, Money, PriceSourceId, ResolvedMarketExport,
    ResolvedMarketLocation, StoreError,
};
use iskworks_sde::{
    ActiveSde, PlanetCommodity, PlanetPinType, PlanetSchematic, PlannerPlanet, TypeReference,
};
use serde_json::json;

use super::*;
use crate::{FakePlanetaryCharacters, PlanetaryCharacter};

const HOME: i64 = 30_000_001;
const NEXT_DOOR: i64 = 30_000_002;
const LAVA_I: i64 = 40_000_001;
const BARREN_II: i64 = 40_000_002;
const PLASMA_III: i64 = 40_000_003;
const BARREN_NEXT_DOOR: i64 = 40_000_011;

fn d(value: &str) -> Decimal {
    Decimal::from_str(value).unwrap()
}

struct FakeSde {
    pins: Vec<PlanetPinType>,
}

impl FakeSde {
    fn planner() -> Self {
        Self {
            pins: fixtures::pin_types(),
        }
    }

    /// An import that predates the PI Planner data.
    fn old() -> Self {
        Self { pins: Vec::new() }
    }
}

fn system(solar_system_id: i64, name: &str, jumps: u8) -> SystemDistance {
    SystemDistance {
        solar_system_id,
        name: name.to_string(),
        security_status: Some(d("-0.4")),
        region_name: Some("Insmother".to_string()),
        wormhole: false,
        jumps,
    }
}

fn planet(
    planet_id: i64,
    name: &str,
    solar_system_id: i64,
    index: i64,
    type_id: i64,
) -> PlannerPlanet {
    PlannerPlanet {
        planet_id,
        name: name.to_string(),
        solar_system_id,
        celestial_index: index,
        type_id,
        radius_m: Some(5_000_000),
    }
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
        Ok(self.pins.clone())
    }
    async fn planet_schematic_catalogue(&self) -> Result<Vec<PlanetSchematic>, SdeError> {
        Ok(fixtures::schematics())
    }
    async fn planet_commodities(&self) -> Result<BTreeMap<i64, PlanetCommodity>, SdeError> {
        Ok(fixtures::commodities())
    }
    async fn type_reference(
        &self,
        type_ids: &[i64],
    ) -> Result<BTreeMap<i64, TypeReference>, SdeError> {
        let volumes = fixtures::volumes();
        Ok(type_ids
            .iter()
            .map(|type_id| {
                (
                    *type_id,
                    TypeReference {
                        type_name: Some(type_name(*type_id)),
                        group_id: None,
                        group_name: None,
                        category_id: None,
                        category_name: None,
                        packaged_volume_m3: volumes
                            .get(type_id)
                            .and_then(|volume| Decimal::from_f64(*volume)),
                    },
                )
            })
            .collect())
    }
    /// Like the real import: planet types have no `sde_types` row.
    async fn type_names(&self, type_ids: &[i64]) -> Result<BTreeMap<i64, String>, SdeError> {
        Ok(type_ids
            .iter()
            .filter(|type_id| ![BARREN, LAVA, PLASMA].contains(type_id))
            .map(|type_id| (*type_id, type_name(*type_id)))
            .collect())
    }
    async fn systems_within_jumps(
        &self,
        solar_system_id: i64,
        max_jumps: u8,
    ) -> Result<Vec<SystemDistance>, SdeError> {
        if solar_system_id != HOME {
            return Ok(Vec::new());
        }
        let mut systems = vec![system(HOME, "Q-3HS5", 0)];
        if max_jumps > 0 {
            systems.push(system(NEXT_DOOR, "N-NEXT", 1));
        }
        Ok(systems)
    }
    async fn planets_in_systems(
        &self,
        solar_system_ids: &[i64],
    ) -> Result<Vec<PlannerPlanet>, SdeError> {
        Ok([
            planet(BARREN_NEXT_DOOR, "N-NEXT I", NEXT_DOOR, 1, BARREN),
            planet(PLASMA_III, "Q-3HS5 III", HOME, 3, PLASMA),
            planet(LAVA_I, "Q-3HS5 I", HOME, 1, LAVA),
            planet(BARREN_II, "Q-3HS5 II", HOME, 2, BARREN),
        ]
        .into_iter()
        .filter(|planet| solar_system_ids.contains(&planet.solar_system_id))
        .collect())
    }
}

fn type_name(type_id: i64) -> String {
    match type_id {
        BASE_METALS => "Base Metals",
        AQUEOUS_LIQUIDS => "Aqueous Liquids",
        NOBLE_METALS => "Noble Metals",
        HEAVY_METALS => "Heavy Metals",
        NON_CS_CRYSTALS => "Non-CS Crystals",
        2073 => "Microorganisms",
        2288 => "Carbon Compounds",
        REACTIVE_METALS => "Reactive Metals",
        PRECIOUS_METALS => "Precious Metals",
        TOXIC_METALS => "Toxic Metals",
        CHIRAL_STRUCTURES => "Chiral Structures",
        WATER => "Water",
        MECHANICAL_PARTS => "Mechanical Parts",
        CONSUMER_ELECTRONICS => "Consumer Electronics",
        ROBOTICS => "Robotics",
        2524 => "Barren Command Center",
        2549 => "Lava Command Center",
        2551 => "Plasma Command Center",
        _ => return format!("Type {type_id}"),
    }
    .to_string()
}

/// Best buy and best sell by type id.
struct FakeMarket(BTreeMap<i64, (&'static str, &'static str)>);

fn order(type_id: i64, side: MarketOrderSide, price: &str) -> MarketOrderView {
    MarketOrderView {
        observation_id: None,
        import_batch_id: None,
        imported_file_id: None,
        order_id: type_id * 10 + i64::from(side == MarketOrderSide::Buy),
        type_id,
        type_name: String::new(),
        side,
        price: Money(d(price)),
        remaining_volume: 1_000,
        entered_volume: 1_000,
        minimum_volume: 1,
        order_range: 32_767,
        issued_at: Utc::now() - chrono::Duration::minutes(30),
        duration_days: 90,
        observed_at: Utc::now() - chrono::Duration::minutes(3),
        revalidated_at: None,
        location_id: 60_003_760,
        solar_system_id: HOME,
        region_id: 10_000_001,
        jumps: 0,
    }
}

#[async_trait]
impl iskworks_core::FakeMarketRepository for FakeMarket {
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
        _: Vec<ResolvedMarketLocation>,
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
        _: Vec<ResolvedMarketExport>,
        _: u64,
        _: Vec<String>,
    ) -> Result<MarketImportBatch, MarketError> {
        unimplemented!()
    }
    async fn list_imports(&self, _: WorkspaceId) -> Result<Vec<MarketImportBatch>, MarketError> {
        unimplemented!()
    }
    async fn get_import(
        &self,
        _: WorkspaceId,
        _: MarketImportBatchId,
    ) -> Result<MarketImportBatch, MarketError> {
        unimplemented!()
    }
    async fn get_order_book(
        &self,
        _: WorkspaceId,
        _: i64,
        _: i64,
        _: Option<MarketImportBatchId>,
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
    async fn scoped_order_books(
        &self,
        _: WorkspaceId,
        _: MarketScope,
        type_ids: &[i64],
    ) -> Result<BTreeMap<i64, Vec<MarketOrderView>>, MarketError> {
        Ok(type_ids
            .iter()
            .filter_map(|type_id| {
                self.0.get(type_id).map(|(buy, sell)| {
                    (
                        *type_id,
                        vec![
                            order(*type_id, MarketOrderSide::Buy, buy),
                            order(*type_id, MarketOrderSide::Sell, sell),
                        ],
                    )
                })
            })
            .collect())
    }
}

/// Every product priced except Consumer Electronics.
fn market() -> FakeMarket {
    FakeMarket(BTreeMap::from([
        (WATER, ("300", "320")),
        (REACTIVE_METALS, ("350", "370")),
        (PRECIOUS_METALS, ("400", "420")),
        (TOXIC_METALS, ("380", "400")),
        (CHIRAL_STRUCTURES, ("390", "410")),
        (MECHANICAL_PARTS, ("9000", "9500")),
        (ROBOTICS, ("75000", "80000")),
    ]))
}

#[derive(Default)]
struct FakeInputs {
    densities: Mutex<BTreeMap<(uuid::Uuid, i64, i64), StoredDensity>>,
    settings: Mutex<BTreeMap<(uuid::Uuid, i64), StoredPlanetSettings>>,
}

#[async_trait]
impl PiPlannerInputsRepository for FakeInputs {
    async fn densities(
        &self,
        workspace_id: WorkspaceId,
        planet_ids: &[i64],
    ) -> Result<Vec<StoredDensity>, iskworks_core::StoreError> {
        Ok(self
            .densities
            .lock()
            .unwrap()
            .iter()
            .filter(|((ws, planet, _), _)| *ws == workspace_id.0 && planet_ids.contains(planet))
            .map(|(_, density)| density.clone())
            .collect())
    }
    async fn save_densities(
        &self,
        workspace_id: WorkspaceId,
        writes: &[DensityWrite],
    ) -> Result<(), iskworks_core::StoreError> {
        let mut densities = self.densities.lock().unwrap();
        for write in writes {
            let key = (workspace_id.0, write.planet_id, write.resource_type_id);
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
        workspace_id: WorkspaceId,
        planet_ids: &[i64],
    ) -> Result<Vec<StoredPlanetSettings>, iskworks_core::StoreError> {
        Ok(self
            .settings
            .lock()
            .unwrap()
            .iter()
            .filter(|((ws, planet), _)| *ws == workspace_id.0 && planet_ids.contains(planet))
            .map(|(_, settings)| settings.clone())
            .collect())
    }
    async fn save_planet_settings(
        &self,
        workspace_id: WorkspaceId,
        writes: &[PlanetSettingsWrite],
    ) -> Result<(), iskworks_core::StoreError> {
        let mut settings = self.settings.lock().unwrap();
        for write in writes {
            let key = (workspace_id.0, write.planet_id);
            if write.clears() {
                settings.remove(&key);
            } else {
                settings.insert(
                    key,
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

fn workspace() -> WorkspaceId {
    WorkspaceId(uuid::Uuid::from_u128(1))
}

fn service(sde: FakeSde) -> (PiPlannerService, Arc<FakeInputs>) {
    let inputs = Arc::new(FakeInputs::default());
    (
        PiPlannerService::new(Arc::new(sde), Arc::new(market()), inputs.clone()),
        inputs,
    )
}

fn density(
    planet_id: i64,
    resource_type_id: i64,
    pct: Option<&str>,
    head: Option<&str>,
) -> DensityWriteDto {
    DensityWriteDto {
        planet_id,
        resource_type_id,
        density_pct: pct.map(d),
        head_value: head.map(d),
    }
}

/// The Q-3HS5 readings the rank tests use.
async fn enter_q3hs5(service: &PiPlannerService) {
    service
        .save_densities(
            workspace(),
            vec![
                density(LAVA_I, BASE_METALS, Some("40"), None),
                density(LAVA_I, HEAVY_METALS, Some("50"), None),
                density(LAVA_I, NON_CS_CRYSTALS, Some("44"), None),
                density(BARREN_II, BASE_METALS, Some("58"), None),
                density(BARREN_II, NOBLE_METALS, None, Some("160")),
                density(BARREN_II, AQUEOUS_LIQUIDS, Some("50"), None),
                density(PLASMA_III, HEAVY_METALS, Some("61"), None),
                density(PLASMA_III, NON_CS_CRYSTALS, Some("57"), None),
            ],
        )
        .await
        .unwrap();
}

fn scenario_request(radius: u8) -> PlannerScenarioDto {
    PlannerScenarioDto {
        home_system_id: HOME,
        radius,
        characters: vec![PlannerCharacterDto {
            interplanetary_consolidation: 4,
            command_center_upgrades: 4,
        }],
        default_customs_rate: d("0.1"),
        reset_days: 3,
        haul_days: 3,
        uplift_at_login: true,
        buy_intermediates: false,
        max_colonies: None,
        max_systems_per_character: None,
        exclusive_hotspots: false,
        estimate_unscanned: true,
        targets: Vec::new(),
        target_type_id: None,
        market: None,
    }
}

fn scope() -> MarketScope {
    iskworks_core::DEFAULT_MARKET_SCOPE
}

#[tokio::test]
async fn planets_lists_systems_in_range_and_their_resources_with_entries() {
    let (service, _) = service(FakeSde::planner());
    enter_q3hs5(&service).await;
    service
        .save_planet_settings(
            workspace(),
            vec![PlanetSettingsWriteDto {
                planet_id: BARREN_II,
                customs_rate: Some(d("0.05")),
                contested: true,
            }],
        )
        .await
        .unwrap();

    let home = service.planets(workspace(), HOME, 0).await.unwrap();
    assert_eq!(home.systems.len(), 1);
    let names: Vec<&str> = home
        .planets
        .iter()
        .map(|planet| planet.name.as_str())
        .collect();
    assert_eq!(names, ["Q-3HS5 I", "Q-3HS5 II", "Q-3HS5 III"]);

    let barren = &home.planets[1];
    assert_eq!(barren.type_name, "Planet (Barren)");
    assert_eq!(barren.customs_rate.as_deref(), Some("0.05"));
    assert!(barren.contested);
    let resources: Vec<(&str, Option<&str>, Option<&str>)> = barren
        .resources
        .iter()
        .map(|resource| {
            (
                resource.name.as_str(),
                resource.density_pct.as_deref(),
                resource.head_value.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        resources,
        [
            ("Aqueous Liquids", Some("50"), None),
            ("Base Metals", Some("58"), None),
            ("Carbon Compounds", None, None),
            ("Microorganisms", None, None),
            ("Noble Metals", None, Some("160")),
        ]
    );
    assert_eq!(barren.resources[0].default_density_pct, "25");
    assert!(barren.resources[0].updated_at.is_some());

    let wider = service.planets(workspace(), HOME, 1).await.unwrap();
    assert_eq!(wider.systems.len(), 2);
    assert_eq!(wider.planets.last().unwrap().name, "N-NEXT I");
    assert_eq!(wider.planets.last().unwrap().jumps, 1);
}

#[tokio::test]
async fn planets_rejects_an_unknown_system_and_a_wide_radius() {
    let (service, _) = service(FakeSde::planner());
    assert!(matches!(
        service.planets(workspace(), 1, 0).await,
        Err(PiPlannerError::Store(StoreError::Validation(_)))
    ));
    assert!(matches!(
        service.planets(workspace(), HOME, 6).await,
        Err(PiPlannerError::Store(StoreError::Validation(_)))
    ));
}

#[tokio::test]
async fn an_old_sde_is_missing_planner_data() {
    let (service, _) = service(FakeSde::old());
    assert!(matches!(
        service.planets(workspace(), HOME, 0).await,
        Err(PiPlannerError::SdeMissingPlannerData)
    ));
    assert!(matches!(
        service
            .rank(workspace(), scope(), scenario_request(0))
            .await,
        Err(PiPlannerError::SdeMissingPlannerData)
    ));
}

#[tokio::test]
async fn saving_validates_and_clears() {
    let (service, inputs) = service(FakeSde::planner());
    assert!(service
        .save_densities(
            workspace(),
            vec![density(LAVA_I, BASE_METALS, Some("101"), None)]
        )
        .await
        .is_err());
    assert!(service
        .save_planet_settings(
            workspace(),
            vec![PlanetSettingsWriteDto {
                planet_id: LAVA_I,
                customs_rate: Some(d("2")),
                contested: false,
            }],
        )
        .await
        .is_err());

    enter_q3hs5(&service).await;
    service
        .save_densities(workspace(), vec![density(LAVA_I, BASE_METALS, None, None)])
        .await
        .unwrap();
    assert_eq!(inputs.densities.lock().unwrap().len(), 7);
}

#[tokio::test]
async fn rank_prices_products_and_names_their_inputs() {
    let (service, _) = service(FakeSde::planner());
    enter_q3hs5(&service).await;
    service
        .save_planet_settings(
            workspace(),
            vec![PlanetSettingsWriteDto {
                planet_id: PLASMA_III,
                customs_rate: None,
                contested: true,
            }],
        )
        .await
        .unwrap();

    let ranking = service
        .rank(workspace(), scope(), scenario_request(0))
        .await
        .unwrap();
    assert_eq!(ranking.available_colonies, 5);
    assert!(ranking.price_observed_at.is_some());

    let robotics = ranking
        .ranked
        .iter()
        .find(|product| product.type_id == ROBOTICS)
        .expect("Robotics is in reach");
    assert_eq!(robotics.name, "Robotics");
    assert_eq!(robotics.tier, 3);
    assert!(d(&robotics.isk_per_month) > Decimal::ZERO);
    let noble = robotics
        .inputs
        .iter()
        .find(|input| input.resource_type_id == NOBLE_METALS)
        .unwrap();
    assert_eq!(noble.planet_name, "Q-3HS5 II");
    assert!(matches!(noble.source, YieldSourceDto::HeadValue));
    let heavy = robotics
        .inputs
        .iter()
        .find(|input| input.resource_type_id == HEAVY_METALS)
        .unwrap();
    assert_eq!(heavy.planet_name, "Q-3HS5 III");
    assert!(heavy.contested);

    let electronics = ranking
        .out_of_reach
        .iter()
        .find(|product| product.type_id == CONSUMER_ELECTRONICS)
        .unwrap();
    assert!(matches!(electronics.reason, OutOfReachReasonDto::NoPrice));

    let json = serde_json::to_value(&ranking).unwrap();
    assert_eq!(json["outOfReach"][0]["reason"]["kind"], "noPrice");
}

#[tokio::test]
async fn rank_validates_the_scenario() {
    let (service, _) = service(FakeSde::planner());
    let invalid = |change: fn(&mut PlannerScenarioDto)| {
        let mut request = scenario_request(0);
        change(&mut request);
        request
    };
    for request in [
        invalid(|request| request.reset_days = 5),
        invalid(|request| request.haul_days = 0),
        invalid(|request| request.characters.clear()),
        invalid(|request| request.characters[0].command_center_upgrades = 6),
        invalid(|request| request.default_customs_rate = d("1.5")),
        invalid(|request| request.max_colonies = Some(0)),
        invalid(|request| request.max_systems_per_character = Some(0)),
        invalid(|request| request.radius = 6),
    ] {
        assert!(
            matches!(
                service.rank(workspace(), scope(), request).await,
                Err(PiPlannerError::Store(StoreError::Validation(_)))
            ),
            "should be invalid"
        );
    }
}

#[tokio::test]
async fn characters_prefill_pi_skills_from_the_skills_sync() {
    let (service, _) = service(FakeSde::planner());
    assert!(service.characters(workspace()).await.unwrap().is_empty());

    let character = |id: i64, summary: Option<serde_json::Value>| PlanetaryCharacter {
        connection_id: ConnectedCharacterId(uuid::Uuid::from_u128(id as u128)),
        eve_character_id: id,
        name: format!("Pilot {id}"),
        scope_granted: true,
        planets_source: None,
        skills_summary: summary,
    };
    let service = service.with_characters(Arc::new(FakePlanetaryCharacters(vec![
        character(
            1,
            Some(json!({ "skills": [
                { "skill_id": 2495, "trained_skill_level": 4 },
                { "skill_id": 2505, "trained_skill_level": 5 },
            ]})),
        ),
        character(2, None),
    ])));
    let characters = service.characters(workspace()).await.unwrap();
    assert_eq!(characters[0].interplanetary_consolidation, Some(4));
    assert_eq!(characters[0].command_center_upgrades, Some(5));
    assert_eq!(characters[1].interplanetary_consolidation, None);
}

/// A solve of the Q-3HS5 fixtures with readings entered, estimating the rest.
async fn solved() -> PlannerSolutionDto {
    let (service, _) = service(FakeSde::planner());
    enter_q3hs5(&service).await;
    let mut request = scenario_request(0);
    request.characters.push(request.characters[0]);
    service.solve(workspace(), scope(), request).await.unwrap()
}

#[tokio::test]
async fn a_solution_round_trips_through_json() {
    let solution = solved().await;
    assert!(!solution.plan.colonies.is_empty());
    let json = serde_json::to_value(&solution).unwrap();
    let parsed: PlannerSolutionDto = serde_json::from_value(json.clone()).unwrap();
    assert_eq!(serde_json::to_value(&parsed).unwrap(), json);
}

fn saved_plans() -> PiSavedPlansService {
    PiSavedPlansService::new(Arc::new(
        iskworks_core::pi_planner::FakePiSavedPlans::default(),
    ))
}

/// The request the Plan tab sends: the scenario with names, and the solve.
async fn save_request(name: &str) -> SavePlanRequestDto {
    let solution = solved().await;
    // `solved()`'s request, as the web sends it.
    let scenario = json!({
        "homeSystemId": HOME,
        "radius": 0,
        "characters": [
            { "interplanetaryConsolidation": 4, "commandCenterUpgrades": 4 },
            { "interplanetaryConsolidation": 4, "commandCenterUpgrades": 4 },
        ],
        "characterNames": ["Valka", "Alt"],
        "defaultCustomsRate": "0.1",
        "resetDays": 3,
        "haulDays": 3,
        "upliftAtLogin": true,
        "buyIntermediates": false,
        "maxColonies": null,
        "maxSystemsPerCharacter": null,
        "estimateUnscanned": true,
        "targetTypeId": null,
    });
    SavePlanRequestDto {
        name: name.to_string(),
        scenario,
        solution: serde_json::to_value(&solution).unwrap(),
    }
}

#[tokio::test]
async fn a_saved_plan_keeps_its_snapshot_unchanged() {
    let service = saved_plans();
    let request = save_request("  Q-3HS5 · first  ").await;
    let saved = service.save(workspace(), request.clone()).await.unwrap();

    assert_eq!(saved.summary.name, "Q-3HS5 · first");
    assert_eq!(saved.snapshot_version, SAVED_PLAN_SNAPSHOT_VERSION);
    assert_eq!(saved.scenario, request.scenario);
    assert_eq!(saved.solution, request.solution);
    assert_eq!(saved.summary.home_system_id, HOME);
    assert_eq!(saved.summary.home_system_name.as_deref(), Some("Q-3HS5"));
    let colonies = request.solution["plan"]["colonies"]
        .as_array()
        .unwrap()
        .len();
    assert_eq!(saved.summary.colonies as usize, colonies);
    assert_eq!(
        saved.summary.isk_per_month,
        request.solution["plan"]["iskPerMonth"].as_str().unwrap()
    );
    assert!(saved.set_up_colonies.is_empty());

    let reopened = service
        .saved_plan(workspace(), saved.summary.id)
        .await
        .unwrap();
    assert_eq!(reopened.solution, request.solution);
    assert_eq!(service.saved_plans(workspace()).await.unwrap().len(), 1);
}

#[tokio::test]
async fn saving_rejects_what_it_cannot_reopen() {
    let service = saved_plans();
    let valid = save_request("Plan").await;
    let mut cases = Vec::new();
    let mut junk = valid.clone();
    junk.solution = json!({ "plan": "nope" });
    cases.push(junk);
    let mut no_scenario = valid.clone();
    no_scenario.scenario = json!({ "characterNames": [] });
    cases.push(no_scenario);
    let mut names = valid.clone();
    names.scenario["characterNames"] = json!(["Only one"]);
    cases.push(names);
    let mut empty = valid.clone();
    empty.solution["plan"]["colonies"] = json!([]);
    cases.push(empty);
    let mut blank = valid.clone();
    blank.name = "   ".to_string();
    cases.push(blank);
    let mut long = valid.clone();
    long.name = "x".repeat(121);
    cases.push(long);

    for request in cases {
        assert!(
            matches!(
                service.save(workspace(), request.clone()).await,
                Err(StoreError::Validation(_))
            ),
            "should be invalid: {request:?}"
        );
    }
    assert!(service.saved_plans(workspace()).await.unwrap().is_empty());
}

#[tokio::test]
async fn ticks_and_renames_are_checked_against_the_plan() {
    let service = saved_plans();
    let saved = service
        .save(workspace(), save_request("Plan").await)
        .await
        .unwrap();
    let id = saved.summary.id;
    let colonies = saved.summary.colonies;

    let ticked = service
        .update(
            workspace(),
            id,
            SavedPlanUpdateDto {
                name: Some(" Renamed ".to_string()),
                set_up_colonies: Some(vec![colonies - 1, 0]),
            },
        )
        .await
        .unwrap();
    assert_eq!(ticked.summary.name, "Renamed");
    assert_eq!(ticked.set_up_colonies, vec![0, colonies - 1]);
    assert_eq!(ticked.summary.set_up, 2);
    assert!(ticked.summary.updated_at > saved.summary.updated_at);

    for update in [
        SavedPlanUpdateDto {
            name: None,
            set_up_colonies: Some(vec![colonies]),
        },
        SavedPlanUpdateDto {
            name: None,
            set_up_colonies: Some(vec![0, 0]),
        },
        SavedPlanUpdateDto {
            name: Some(String::new()),
            set_up_colonies: None,
        },
    ] {
        assert!(matches!(
            service.update(workspace(), id, update).await,
            Err(StoreError::Validation(_))
        ));
    }

    let elsewhere = WorkspaceId(uuid::Uuid::from_u128(2));
    assert_eq!(
        service.saved_plan(elsewhere, id).await.unwrap_err(),
        StoreError::NotFound
    );
    assert_eq!(
        service.delete(elsewhere, id).await.unwrap_err(),
        StoreError::NotFound
    );
    service.delete(workspace(), id).await.unwrap();
    assert_eq!(
        service.saved_plan(workspace(), id).await.unwrap_err(),
        StoreError::NotFound
    );
}

#[tokio::test]
async fn every_planned_colony_names_its_command_center() {
    let solution = solved().await;
    for colony in &solution.plan.colonies {
        let command_center = colony.command_center.as_ref().expect("a command center");
        let expected = match colony.planet_id {
            LAVA_I => (2549, "Lava Command Center"),
            BARREN_II => (2524, "Barren Command Center"),
            PLASMA_III => (2551, "Plasma Command Center"),
            other => panic!("unexpected planet {other}"),
        };
        assert_eq!(
            (command_center.type_id, command_center.name.as_str()),
            expected
        );
    }
}

#[tokio::test]
async fn a_plan_saved_before_command_centers_were_listed_gets_them_on_reading() {
    let service = saved_plans().with_command_centers(Arc::new(FakeSde::planner()));
    let mut request = save_request("Old").await;
    let fresh = request.solution.clone();
    for colony in request.solution["plan"]["colonies"].as_array_mut().unwrap() {
        colony.as_object_mut().unwrap().remove("commandCenter");
    }
    let saved = service.save(workspace(), request).await.unwrap();

    let reopened = service
        .saved_plan(workspace(), saved.summary.id)
        .await
        .unwrap();
    assert_eq!(reopened.solution, fresh);
    let ticked = service
        .update(
            workspace(),
            saved.summary.id,
            SavedPlanUpdateDto {
                name: None,
                set_up_colonies: Some(vec![0]),
            },
        )
        .await
        .unwrap();
    assert_eq!(ticked.solution, fresh);
}

fn target(type_id: i64, units_per_week: Option<&str>) -> PlannerTargetDto {
    PlannerTargetDto {
        type_id,
        units_per_week: units_per_week.map(d),
    }
}

#[test]
fn targets_come_per_hour_and_an_older_single_target_still_reads() {
    let catalogue = iskworks_core::pi_planner::fixtures::catalogue();
    let read = |targets_asked: Vec<PlannerTargetDto>, single: Option<i64>| {
        let mut request = scenario_request(0);
        request.targets = targets_asked;
        request.target_type_id = single;
        targets(&request, &catalogue).unwrap()
    };
    let one = |type_id, units_per_hour| PlannerTarget {
        type_id,
        units_per_hour,
    };
    assert_eq!(
        read(
            vec![target(ROBOTICS, Some("336")), target(WATER, None)],
            None
        ),
        [one(ROBOTICS, Some(2.0)), one(WATER, None)]
    );
    assert_eq!(read(Vec::new(), Some(ROBOTICS)), [one(ROBOTICS, None)]);
    assert_eq!(
        read(vec![target(WATER, None)], Some(ROBOTICS)),
        [one(WATER, None)]
    );
    assert!(read(Vec::new(), None).is_empty());
}

#[tokio::test]
async fn products_are_every_recipe_by_tier_then_name() {
    let (service, _) = service(FakeSde::planner());
    let products = service.products().await.unwrap();
    assert_eq!(products.len(), 8);
    assert_eq!(products.last().unwrap().type_id, ROBOTICS);
    let order = products
        .iter()
        .map(|product| (product.tier, product.name.clone()))
        .collect::<Vec<_>>();
    let mut sorted = order.clone();
    sorted.sort();
    assert_eq!(order, sorted);
}

#[tokio::test]
async fn a_plan_takes_one_target_without_an_amount_for_now() {
    let (service, _) = service(FakeSde::planner());
    for targets in [
        vec![target(ROBOTICS, None), target(WATER, None)],
        vec![target(ROBOTICS, Some("100"))],
    ] {
        let mut request = scenario_request(0);
        request.targets = targets;
        assert!(matches!(
            service.solve(workspace(), scope(), request).await,
            Err(PiPlannerError::Store(StoreError::Validation(_)))
        ));
    }
    let mut request = scenario_request(0);
    request.targets = vec![target(ROBOTICS, None)];
    service.solve(workspace(), scope(), request).await.unwrap();
}

#[tokio::test]
async fn recommendations_use_only_the_workspaces_own_readings() {
    let (service, _) = service(FakeSde::planner());
    enter_q3hs5(&service).await;
    let sources = |workspace_id| {
        let service = service.clone();
        async move {
            let mut request = scenario_request(0);
            request.targets = vec![target(ROBOTICS, None)];
            let found = service.recommend(workspace_id, request).await.unwrap();
            found
                .resources
                .into_iter()
                .flat_map(|resource| resource.planets)
                .map(|planet| planet.density_pct.is_some())
                .collect::<Vec<_>>()
        }
    };
    assert!(sources(workspace()).await.contains(&true));
    let other = WorkspaceId(uuid::Uuid::from_u128(999));
    assert!(!sources(other).await.contains(&true));
}
