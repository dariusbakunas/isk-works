//! `/api/invention/*`: product search and the decryptor comparison quote.
//!
//! The quote fixture is a job read from the in-game industry window on
//! 2026-11-23: Tristan Blueprint to Nemesis Blueprint, EIV 12,687,150,
//! invention index 7.60%, facility tax 1%, SCC surcharge 4%.

use std::collections::BTreeMap;
use std::str::FromStr;
use std::sync::Arc;

use async_trait::async_trait;
use axum::body::{to_bytes, Body};
use axum::http::{Request, StatusCode};
use chrono::{DateTime, Utc};
use iskworks_api::{build_router, AppState};
use iskworks_app::{FakeSkillsCharacters, SkillsCharacter};
use iskworks_core::{
    AdjustedPriceRepository, ConnectedCharacterId, FacilityError, FacilityKind, FacilityProfileId,
    FacilityRig, FacilityRole, IndustryActivity, IndustryError, IndustryFacilityProfile,
    IndustryRepository, MarketError, MarketOrderSide, MarketOrderView, Money, NewWorkspace,
    PriceSource, PriceSourceId, RigScienceBonuses, SecurityClass, StoreError, WorkspaceId,
    WorkspaceState,
};
use iskworks_sde::{
    ActiveSde, Decryptor, ImportCounts, InventableProduct, InventionProduct, InventionRecipe,
    InventionSkillRequirement, ManufacturingRecipe, RecipeLine, SdeError, SdeTypeClassification,
};
use rust_decimal::Decimal;
use serde_json::{json, Value};
use tower::ServiceExt;
use uuid::Uuid;

mod support;
use support::workspace::ConfiguredWorkspaceRepository;

const NEMESIS: i64 = 11_377;
const NEMESIS_BLUEPRINT: i64 = 11_378;
const TRISTAN: i64 = 593;
const TRISTAN_BLUEPRINT: i64 = 940;
const HULL: i64 = 100;
const DATACORE_STARSHIP: i64 = 20_410;
const DATACORE_MECHANICAL: i64 = 20_424;
const ENCRYPTION: i64 = 23_121;
const STARSHIP: i64 = 11_450;
const MECHANICAL: i64 = 11_452;
const PROCESS: i64 = 34_206;
const AUGMENTATION: i64 = 34_203;
const ADVANCED_INDUSTRY: i64 = 3_388;
const SYSTEM: i64 = 30_000_142;

struct FakeSde {
    invention_data: bool,
}

fn line(type_id: i64, name: &str, quantity: i64) -> RecipeLine {
    RecipeLine {
        type_id,
        type_name: name.to_string(),
        quantity,
    }
}

#[async_trait]
impl iskworks_sde::FakeSdeRead for FakeSde {
    async fn active_sde(&self) -> Result<Option<ActiveSde>, SdeError> {
        Ok(Some(ActiveSde {
            import_id: Uuid::nil(),
            source_version: "test".to_string(),
            source_label: "fixture.zip".to_string(),
            source_checksum: "checksum".to_string(),
            completed_at: Utc::now(),
            counts: ImportCounts::default(),
        }))
    }
    async fn has_invention_data(&self) -> Result<bool, SdeError> {
        Ok(self.invention_data)
    }
    async fn search_inventable_products(
        &self,
        query: &str,
        _: u32,
    ) -> Result<Vec<InventableProduct>, SdeError> {
        Ok(
            if "nemesis".contains(&query.to_lowercase()) && !query.is_empty() {
                vec![InventableProduct {
                    product_type_id: NEMESIS,
                    product_name: "Nemesis".to_string(),
                    group_name: Some("Stealth Bomber".to_string()),
                    blueprint_type_id: NEMESIS_BLUEPRINT,
                    source_blueprint_type_id: TRISTAN_BLUEPRINT,
                    source_blueprint_name: "Tristan Blueprint".to_string(),
                    source_output_count: 1,
                }]
            } else {
                Vec::new()
            },
        )
    }
    async fn manufacturing_blueprint_for_product(
        &self,
        product_type_id: i64,
    ) -> Result<Option<i64>, SdeError> {
        Ok(match product_type_id {
            NEMESIS => Some(NEMESIS_BLUEPRINT),
            TRISTAN => Some(TRISTAN_BLUEPRINT),
            _ => None,
        })
    }
    async fn manufacturing_recipe(
        &self,
        blueprint_type_id: i64,
    ) -> Result<Option<ManufacturingRecipe>, SdeError> {
        let recipe = |name: &str, product: RecipeLine| ManufacturingRecipe {
            blueprint_type_id,
            blueprint_name: name.to_string(),
            duration_seconds: Some(600),
            materials: vec![line(HULL, "Hull Section", 1)],
            products: vec![product],
        };
        Ok(match blueprint_type_id {
            NEMESIS_BLUEPRINT => Some(recipe("Nemesis Blueprint", line(NEMESIS, "Nemesis", 1))),
            TRISTAN_BLUEPRINT => Some(recipe("Tristan Blueprint", line(TRISTAN, "Tristan", 1))),
            _ => None,
        })
    }
    async fn invention_recipe(
        &self,
        product_blueprint_type_id: i64,
    ) -> Result<Option<InventionRecipe>, SdeError> {
        if product_blueprint_type_id != NEMESIS_BLUEPRINT {
            return Ok(None);
        }
        let skill = |skill_type_id, name: &str| InventionSkillRequirement {
            skill_type_id,
            skill_name: name.to_string(),
            level: 1,
        };
        Ok(Some(InventionRecipe {
            source_blueprint_type_id: TRISTAN_BLUEPRINT,
            source_blueprint_name: "Tristan Blueprint".to_string(),
            duration_seconds: Some(63_900),
            copying_duration_seconds: Some(4_800),
            materials: vec![
                line(
                    DATACORE_STARSHIP,
                    "Datacore - Gallentean Starship Engineering",
                    2,
                ),
                line(DATACORE_MECHANICAL, "Datacore - Mechanical Engineering", 2),
            ],
            products: vec![InventionProduct {
                blueprint_type_id: NEMESIS_BLUEPRINT,
                blueprint_name: "Nemesis Blueprint".to_string(),
                product_type_id: Some(NEMESIS),
                product_name: Some("Nemesis".to_string()),
                base_runs: 1,
                probability: Decimal::new(30, 2),
            }],
            skills: vec![
                skill(ENCRYPTION, "Gallente Encryption Methods"),
                skill(STARSHIP, "Gallentean Starship Engineering"),
                skill(MECHANICAL, "Mechanical Engineering"),
            ],
        }))
    }
    async fn decryptors(&self) -> Result<Vec<Decryptor>, SdeError> {
        Ok(vec![
            Decryptor {
                type_id: AUGMENTATION,
                name: "Augmentation Decryptor".to_string(),
                probability_multiplier: Decimal::new(6, 1),
                me_modifier: -2,
                te_modifier: 2,
                run_modifier: 9,
            },
            Decryptor {
                type_id: PROCESS,
                name: "Process Decryptor".to_string(),
                probability_multiplier: Decimal::new(11, 1),
                me_modifier: 3,
                te_modifier: 6,
                run_modifier: 0,
            },
        ])
    }
    async fn type_classifications(
        &self,
        _: &[i64],
    ) -> Result<BTreeMap<i64, SdeTypeClassification>, SdeError> {
        Ok(BTreeMap::new())
    }
}

struct FakeIndustry {
    facilities: Vec<IndustryFacilityProfile>,
}

#[async_trait]
impl IndustryRepository for FakeIndustry {
    async fn list_builds(
        &self,
        _: WorkspaceId,
    ) -> Result<Vec<iskworks_core::Build>, IndustryError> {
        unimplemented!("not used by invention")
    }
    async fn get_build(
        &self,
        _: WorkspaceId,
        _: iskworks_core::BuildId,
    ) -> Result<iskworks_core::Build, IndustryError> {
        unimplemented!("not used by invention")
    }
    async fn create_build(
        &self,
        _: iskworks_core::NewBuild,
    ) -> Result<iskworks_core::Build, IndustryError> {
        unimplemented!("not used by invention")
    }
    async fn update_draft(
        &self,
        _: WorkspaceId,
        _: iskworks_core::BuildId,
        _: iskworks_core::DraftUpdate,
    ) -> Result<iskworks_core::Build, IndustryError> {
        unimplemented!("not used by invention")
    }
    async fn rename_build(
        &self,
        _: WorkspaceId,
        _: iskworks_core::BuildId,
        _: String,
    ) -> Result<iskworks_core::Build, IndustryError> {
        unimplemented!("not used by invention")
    }
    async fn delete_build(
        &self,
        _: WorkspaceId,
        _: iskworks_core::BuildId,
        _: u64,
        _force: bool,
    ) -> Result<(), IndustryError> {
        unimplemented!("not used by invention")
    }
    async fn list_price_sources(&self, _: WorkspaceId) -> Result<Vec<PriceSource>, IndustryError> {
        unimplemented!("not used by invention")
    }
    async fn get_price_source(
        &self,
        workspace_id: WorkspaceId,
        source_id: PriceSourceId,
    ) -> Result<PriceSource, IndustryError> {
        let _ = (workspace_id, source_id);
        unimplemented!("not used by invention")
    }
    async fn create_price_source(&self, _: PriceSource) -> Result<PriceSource, IndustryError> {
        unimplemented!("not used by invention")
    }
    async fn update_price_source(
        &self,
        _: WorkspaceId,
        _: PriceSourceId,
        _: iskworks_core::UpdatePriceSourceCommand,
    ) -> Result<PriceSource, IndustryError> {
        unimplemented!("not used by invention")
    }
    async fn upsert_price_items(
        &self,
        _: WorkspaceId,
        _: PriceSourceId,
        _: u64,
        _: Vec<iskworks_core::PriceSourceItem>,
    ) -> Result<PriceSource, IndustryError> {
        unimplemented!("not used by invention")
    }
    async fn remove_price_item(
        &self,
        _: WorkspaceId,
        _: PriceSourceId,
        _: i64,
        _: u64,
    ) -> Result<PriceSource, IndustryError> {
        unimplemented!("not used by invention")
    }
    async fn delete_price_source(
        &self,
        _: WorkspaceId,
        _: PriceSourceId,
        _: u64,
    ) -> Result<(), IndustryError> {
        unimplemented!("not used by invention")
    }
    async fn get_facility_profile(
        &self,
        workspace_id: WorkspaceId,
        facility_id: FacilityProfileId,
    ) -> Result<IndustryFacilityProfile, IndustryError> {
        self.facilities
            .iter()
            .find(|profile| profile.id == facility_id && profile.workspace_id == workspace_id)
            .cloned()
            .ok_or(IndustryError::Facility(FacilityError::NotFound))
    }
}

/// Best sell prices by type; a type left out has no order book.
struct FakeMarket {
    prices: BTreeMap<i64, &'static str>,
}

#[async_trait]
impl iskworks_core::FakeMarketRepository for FakeMarket {
    async fn scoped_order_books(
        &self,
        _: WorkspaceId,
        _: iskworks_core::MarketScope,
        type_ids: &[i64],
    ) -> Result<BTreeMap<i64, Vec<MarketOrderView>>, MarketError> {
        let now = Utc::now();
        Ok(type_ids
            .iter()
            .filter_map(|type_id| {
                let price = self.prices.get(type_id)?;
                Some((
                    *type_id,
                    vec![MarketOrderView {
                        observation_id: None,
                        import_batch_id: None,
                        imported_file_id: None,
                        order_id: *type_id,
                        type_id: *type_id,
                        type_name: String::new(),
                        side: MarketOrderSide::Sell,
                        price: Money::parse(price).unwrap(),
                        remaining_volume: 1_000,
                        entered_volume: 1_000,
                        minimum_volume: 1,
                        order_range: -1,
                        issued_at: now,
                        duration_days: 90,
                        observed_at: now,
                        revalidated_at: None,
                        location_id: 60_003_760,
                        solar_system_id: SYSTEM,
                        region_id: 10_000_002,
                        jumps: 0,
                    }],
                ))
            })
            .collect())
    }
}

struct FakeAdjustedPrices;

#[async_trait]
impl AdjustedPriceRepository for FakeAdjustedPrices {
    async fn latest_adjusted_prices(
        &self,
        type_ids: &[i64],
        _: DateTime<Utc>,
    ) -> Result<BTreeMap<i64, Decimal>, StoreError> {
        // One hull section per run makes the EIV exactly this price.
        Ok(type_ids
            .iter()
            .filter(|type_id| **type_id == HULL)
            .map(|type_id| (*type_id, Decimal::from(12_687_150)))
            .collect())
    }
    async fn latest_system_cost_index_for(
        &self,
        solar_system_id: i64,
        activity: IndustryActivity,
    ) -> Result<Option<(Decimal, DateTime<Utc>)>, StoreError> {
        let index = match activity {
            IndustryActivity::Invention => "0.076016",
            IndustryActivity::Copying => "0.031",
            _ => return Ok(None),
        };
        Ok((solar_system_id == SYSTEM).then(|| (Decimal::from_str(index).unwrap(), Utc::now())))
    }
}

fn facility(workspace_id: WorkspaceId, role: FacilityRole) -> IndustryFacilityProfile {
    let now = Utc::now();
    IndustryFacilityProfile {
        id: FacilityProfileId(Uuid::new_v4()),
        workspace_id,
        name: "Q-3HS5 Raitaru".to_string(),
        kind: FacilityKind::Manual,
        role,
        structure_id: None,
        structure_type_id: None,
        structure_type_name: String::new(),
        solar_system_id: Some(SYSTEM),
        solar_system_name: "Q-3HS5".to_string(),
        security_class: SecurityClass::Unknown,
        material_reduction_percent: Decimal::ZERO,
        time_reduction_percent: Decimal::ZERO,
        job_cost_reduction_percent: Decimal::ZERO,
        facility_tax_percent: Decimal::ONE,
        scc_surcharge_percent: Decimal::from(4),
        alliance_surcharge_percent: Decimal::ZERO,
        fixed_supplemental_cost: Money::zero(),
        manual_system_cost_index: Some(Decimal::new(5, 2)),
        notes: String::new(),
        rigs: Vec::new(),
        archived_at: None,
        revision: 1,
        created_at: now,
        updated_at: now,
    }
}

fn character(levels: &[(i64, i64)]) -> SkillsCharacter {
    let skills = levels
        .iter()
        .map(|(skill_id, level)| {
            json!({
                "skill_id": skill_id,
                "active_skill_level": level,
                "trained_skill_level": level,
                "skillpoints_in_skill": 1,
            })
        })
        .collect::<Vec<_>>();
    SkillsCharacter {
        connection_id: ConnectedCharacterId(Uuid::new_v4()),
        name: "Ana Belle".to_string(),
        skills_scope_granted: true,
        observed_at: Some(Utc::now()),
        skills_summary: Some(json!({ "total_sp": 1, "skills": skills })),
    }
}

/// The structure the fixture job ran in: a nullsec Raitaru (3% job cost
/// and 15% time role bonus) with Standup M-Set Invention Cost Optimization
/// II (25.2%) and Standup M-Set Invention Accelerator II (50.4%).
fn rigged_raitaru(workspace_id: WorkspaceId) -> IndustryFacilityProfile {
    let rig =
        |slot_number: u8, type_id: i64, type_name: &str, science: RigScienceBonuses| FacilityRig {
            slot_number,
            type_id,
            type_name: type_name.to_string(),
            material_reduction_percent: Decimal::ZERO,
            time_reduction_percent: Decimal::ZERO,
            applicability: Default::default(),
            science,
        };
    IndustryFacilityProfile {
        kind: FacilityKind::UpwellStructure,
        structure_type_name: "Raitaru".to_string(),
        security_class: SecurityClass::NullSec,
        material_reduction_percent: Decimal::ONE,
        time_reduction_percent: Decimal::from(15),
        job_cost_reduction_percent: Decimal::from(3),
        rigs: vec![
            rig(
                1,
                43_878,
                "Standup M-Set Invention Cost Optimization II",
                RigScienceBonuses {
                    invention_cost_reduction_percent: Decimal::new(252, 1),
                    ..Default::default()
                },
            ),
            rig(
                2,
                43_881,
                "Standup M-Set Invention Accelerator II",
                RigScienceBonuses {
                    invention_time_reduction_percent: Decimal::new(504, 1),
                    ..Default::default()
                },
            ),
        ],
        ..facility(workspace_id, FacilityRole::Manufacturing)
    }
}

struct Fixture {
    app: axum::Router,
    /// A profile with no bonuses.
    facility_id: Uuid,
    raitaru_id: Uuid,
    /// Invention skills at 5, Advanced Industry untrained.
    character_id: Uuid,
    /// The same with Advanced Industry 5.
    expert_id: Uuid,
    workspace_id: Uuid,
    owner_id: Uuid,
}

fn all_prices() -> BTreeMap<i64, &'static str> {
    BTreeMap::from([
        (DATACORE_STARSHIP, "100000"),
        (DATACORE_MECHANICAL, "90000"),
        (PROCESS, "500000"),
        (AUGMENTATION, "250000"),
        (HULL, "20000000"),
    ])
}

fn fixture_with(invention_data: bool, prices: BTreeMap<i64, &'static str>) -> Fixture {
    let (state, fixture, _, _) = fixture_state(invention_data, prices);
    Fixture {
        app: build_router(state),
        ..fixture
    }
}

/// The app state before routing, so a test can add repositories, with the
/// configured workspace and owner ids. The returned fixture's `app` has no
/// routes yet.
fn fixture_state(
    invention_data: bool,
    prices: BTreeMap<i64, &'static str>,
) -> (AppState, Fixture, Uuid, Uuid) {
    let workspace = NewWorkspace::manual("Invention Test".to_string());
    let workspace_id = workspace.workspace.id;
    let owner_id = workspace.owner.id.0;
    let facility = facility(workspace_id, FacilityRole::Manufacturing);
    let pilot = character(&[(ENCRYPTION, 5), (STARSHIP, 5), (MECHANICAL, 5)]);
    let raitaru = rigged_raitaru(workspace_id);
    let expert = character(&[
        (ENCRYPTION, 5),
        (STARSHIP, 5),
        (MECHANICAL, 5),
        (ADVANCED_INDUSTRY, 5),
    ]);
    let facility_id = facility.id.0;
    let raitaru_id = raitaru.id.0;
    let character_id = pilot.connection_id.0;
    let expert_id = expert.connection_id.0;
    let state = AppState::new(Arc::new(ConfiguredWorkspaceRepository::new(
        WorkspaceState::configured(workspace.workspace, workspace.owner),
    )))
    .with_sde_repository(Arc::new(FakeSde { invention_data }))
    .with_industry_repository(Arc::new(FakeIndustry {
        facilities: vec![facility, raitaru],
    }))
    .with_market_repository(Arc::new(FakeMarket { prices }))
    .with_adjusted_price_repository(Arc::new(FakeAdjustedPrices))
    .with_skills_characters(Arc::new(FakeSkillsCharacters(vec![pilot, expert])));
    (
        state,
        Fixture {
            app: axum::Router::new(),
            facility_id,
            raitaru_id,
            character_id,
            expert_id,
            workspace_id: workspace_id.0,
            owner_id,
        },
        workspace_id.0,
        owner_id,
    )
}

/// The quote fixture with tickets stored in Postgres: the configured
/// workspace and owner exist there too.
async fn ticket_fixture(pool: &sqlx::PgPool) -> Fixture {
    let (state, fixture, workspace_id, owner_id) = fixture_state(true, all_prices());
    let now = Utc::now();
    // One transaction: workspace and owner reference each other.
    let mut tx = pool.begin().await.unwrap();
    sqlx::query(
        "INSERT INTO workspaces (id,display_name,owner_id,created_at,updated_at) \
         VALUES ($1,'Invention Test',$2,$3,$3)",
    )
    .bind(workspace_id)
    .bind(owner_id)
    .bind(now)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO owners (id,workspace_id,owner_kind,display_name,hidden,created_at,updated_at) \
         VALUES ($1,$2,'manual','Invention Test',true,$3,$3)",
    )
    .bind(owner_id)
    .bind(workspace_id)
    .bind(now)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    Fixture {
        app: build_router(
            state
                .with_order_repository(Arc::new(iskworks_storage::PgOrderRepository::new(
                    pool.clone(),
                )))
                .with_copy_cost_repository(Arc::new(iskworks_storage::PgOrderRepository::new(
                    pool.clone(),
                )))
                .with_blueprint_library_repository(Arc::new(
                    iskworks_storage::PgBlueprintLibraryRepository::new(pool.clone()),
                )),
        ),
        workspace_id,
        owner_id,
        ..fixture
    }
}

/// An active SDE import knowing the invention inputs, and `quantity` of
/// each in the fixture's inventory at `unit_cost`.
async fn seed_stock(pool: &sqlx::PgPool, fixture: &Fixture, stock: &[(i64, &str, i64, i64)]) {
    let import_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO sde_imports (id, source_version, source_label, source_checksum, status, \
         active, started_at, completed_at) VALUES ($1, 'test', 'fixture', 'invention', \
         'active', true, now(), now())",
    )
    .bind(import_id)
    .execute(pool)
    .await
    .unwrap();
    for (type_id, name, quantity, unit_cost) in stock {
        sqlx::query(
            "INSERT INTO sde_types (import_id, type_id, name_en, published) \
             VALUES ($1, $2, $3, true)",
        )
        .bind(import_id)
        .bind(type_id)
        .bind(name)
        .execute(pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO inventory_balances (workspace_id, owner_id, type_id, captured_name, \
             quantity, total_historical_cost, revision, last_activity_at) \
             VALUES ($1, $2, $3, $4, $5, $6, 1, now())",
        )
        .bind(fixture.workspace_id)
        .bind(fixture.owner_id)
        .bind(type_id)
        .bind(name)
        .bind(quantity)
        .bind(Decimal::from(quantity * unit_cost))
        .execute(pool)
        .await
        .unwrap();
    }
}

async fn post(app: &axum::Router, path: &str, body: Value) -> (StatusCode, Value) {
    send(
        app,
        Request::post(path)
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap(),
    )
    .await
}

async fn get(app: &axum::Router, path: &str) -> (StatusCode, Value) {
    send(app, Request::get(path).body(Body::empty()).unwrap()).await
}

async fn create_ticket(app: &axum::Router, body: Value) -> (StatusCode, Value) {
    send(
        app,
        Request::post("/api/invention/tickets")
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap(),
    )
    .await
}

fn fixture() -> Fixture {
    fixture_with(true, all_prices())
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

async fn quote(app: &axum::Router, body: Value) -> (StatusCode, Value) {
    send(
        app,
        Request::post("/api/invention/quote")
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap(),
    )
    .await
}

fn whole(value: &Value) -> Decimal {
    Decimal::from_str(
        value
            .as_str()
            .unwrap_or_else(|| panic!("not a money string: {value}")),
    )
    .unwrap()
    .round()
}

#[tokio::test]
async fn product_search_lists_inventable_items() {
    let fixture = fixture();

    let (status, body) = send(
        &fixture.app,
        Request::get("/api/invention/products?query=neme")
            .body(Body::empty())
            .unwrap(),
    )
    .await;

    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["inventionDataAvailable"], true);
    assert_eq!(body["products"][0]["productTypeId"], NEMESIS);
    assert_eq!(
        body["products"][0]["sourceBlueprintName"],
        "Tristan Blueprint"
    );
    assert_eq!(body["products"][0]["sourceOutputCount"], 1);
}

#[tokio::test]
async fn a_quote_matches_the_industry_window() {
    let fixture = fixture();

    let (status, body) = quote(
        &fixture.app,
        json!({
            "productTypeId": NEMESIS,
            "characterId": fixture.character_id,
            "inventionFacilityId": fixture.facility_id,
            "manufacturingFacilityId": fixture.facility_id,
            "targetRuns": 10,
        }),
    )
    .await;

    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["inventionDataAvailable"], true);
    let quote = &body["quote"];
    assert_eq!(quote["productName"], "Nemesis");
    assert_eq!(quote["sourceBlueprintName"], "Tristan Blueprint");
    assert_eq!(quote["baseChance"], "0.30");
    assert_eq!(quote["chanceWithSkills"], "0.4375");
    assert_eq!(quote["skillsDefaulted"], false);
    assert_eq!(quote["missingSkills"], json!([]));
    assert_eq!(quote["skills"][0]["role"], "encryption");
    assert_eq!(quote["skills"][1]["role"], "science");
    assert_eq!(quote["skills"][1]["level"], 5);
    // 63,900 s with Advanced Industry untrained on this character.
    assert_eq!(quote["inventionDurationSeconds"], 63_900);

    // The fee lines of the industry window, in a facility with no bonuses.
    let fee = &quote["jobFee"];
    assert_eq!(fee["indexCostReductionPercent"], "0");
    assert_eq!(fee["estimatedItemValue"], "12687150");
    assert_eq!(whole(&fee["jobCostBase"]), Decimal::from(253_743));
    assert_eq!(whole(&fee["systemIndexCost"]), Decimal::from(19_289));
    assert_eq!(whole(&fee["facilityTax"]), Decimal::from(2_537));
    assert_eq!(whole(&fee["sccSurcharge"]), Decimal::from(10_150));
    assert_eq!(whole(&fee["total"]), Decimal::from(31_976));
    assert_eq!(quote["copyFee"]["systemCostIndex"], "0.031");

    let options = quote["options"].as_array().unwrap();
    assert_eq!(options.len(), 3);
    let (none, augmentation, process) = (&options[0], &options[1], &options[2]);
    assert_eq!(none["decryptor"], Value::Null);
    assert_eq!(
        none["copy"],
        json!({ "materialEfficiency": 2, "timeEfficiency": 4, "runs": 1 })
    );
    assert_eq!(none["complete"], true);
    assert_eq!(none["copiesNeeded"], 10);
    assert_eq!(process["decryptor"]["name"], "Process Decryptor");
    assert_eq!(process["chance"], "0.48125");
    assert_eq!(
        process["copy"],
        json!({ "materialEfficiency": 5, "timeEfficiency": 10, "runs": 1 })
    );
    assert_eq!(augmentation["copy"]["runs"], 10);
    assert_eq!(augmentation["copy"]["materialEfficiency"], 0);
    assert_eq!(augmentation["copiesNeeded"], 1);
    // Exactly one option is marked best.
    assert_eq!(
        options
            .iter()
            .filter(|option| option["best"] == true)
            .count(),
        1
    );
    // Datacores 2 × 100,000 + 2 × 90,000.
    assert_eq!(whole(&quote["materialsCost"]), Decimal::from(380_000));
}

/// The job as the industry window showed it: 26,682 ISK and 06:21:39 in a
/// rigged nullsec Raitaru at Advanced Industry 5.
#[tokio::test]
async fn a_rigged_structure_reduces_the_fee_and_the_time() {
    let fixture = fixture();

    let (status, body) = quote(
        &fixture.app,
        json!({
            "productTypeId": NEMESIS,
            "characterId": fixture.expert_id,
            "inventionFacilityId": fixture.raitaru_id,
        }),
    )
    .await;

    assert_eq!(status, StatusCode::OK, "{body}");
    let quote = &body["quote"];
    let fee = &quote["jobFee"];
    // Role bonus 3% and rig 25.2% multiply: 1 − 0.97 × 0.748.
    assert_eq!(fee["indexCostReductionPercent"], "27.444");
    assert_eq!(
        whole(&fee["unmodifiedSystemIndexCost"]),
        Decimal::from(19_289)
    );
    assert_eq!(whole(&fee["systemIndexCost"]), Decimal::from(13_995));
    // Tax and surcharge are not reduced.
    assert_eq!(whole(&fee["facilityTax"]), Decimal::from(2_537));
    assert_eq!(whole(&fee["sccSurcharge"]), Decimal::from(10_150));
    assert_eq!(whole(&fee["total"]), Decimal::from(26_682));
    // 63,900 s × 0.85 (Advanced Industry 5) × 0.85 (role) × 0.496 (rig).
    assert_eq!(quote["inventionDurationSeconds"], 6 * 3_600 + 21 * 60 + 39);
    // The invention rigs do nothing for the copy; the role bonus does.
    assert_eq!(quote["copyFee"]["indexCostReductionPercent"], "3");
}

#[tokio::test]
async fn skill_overrides_change_the_chance() {
    let fixture = fixture();

    let (status, body) = quote(
        &fixture.app,
        json!({
            "productTypeId": NEMESIS,
            "characterId": fixture.character_id,
            "skillOverrides": { ENCRYPTION.to_string(): 0, STARSHIP.to_string(): 0, MECHANICAL.to_string(): 0 },
        }),
    )
    .await;

    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["quote"]["chanceWithSkills"], "0.3");
    assert_eq!(body["quote"]["skills"][0]["overridden"], true);
    assert_eq!(body["quote"]["skills"][0]["characterLevel"], 5);
    assert_eq!(
        body["quote"]["missingSkills"],
        json!([
            "Gallente Encryption Methods",
            "Gallentean Starship Engineering",
            "Mechanical Engineering"
        ])
    );
}

#[tokio::test]
async fn without_a_character_every_skill_is_four() {
    let fixture = fixture();

    let (status, body) = quote(&fixture.app, json!({ "productTypeId": NEMESIS })).await;

    assert_eq!(status, StatusCode::OK, "{body}");
    let quote = &body["quote"];
    assert_eq!(quote["skillsDefaulted"], true);
    assert_eq!(quote["skills"][0]["level"], 4);
    assert_eq!(quote["targetRuns"], 100);
    // No invention facility: the fee is unknown, so nothing is complete.
    assert_eq!(quote["jobFee"]["total"], Value::Null);
    assert_eq!(quote["manufacturingInstallationIncluded"], false);
    let none = &quote["options"][0];
    assert_eq!(none["complete"], false);
    assert_eq!(
        none["gaps"],
        json!([{ "kind": "jobFee" }, { "kind": "copyCost" }])
    );
    assert_eq!(none["best"], false);
}

#[tokio::test]
async fn a_decryptor_without_a_price_is_incomplete() {
    let mut prices = all_prices();
    prices.remove(&PROCESS);
    let fixture = fixture_with(true, prices);

    let (status, body) = quote(
        &fixture.app,
        json!({
            "productTypeId": NEMESIS,
            "inventionFacilityId": fixture.facility_id,
            "manufacturingFacilityId": fixture.facility_id,
        }),
    )
    .await;

    assert_eq!(status, StatusCode::OK, "{body}");
    let options = body["quote"]["options"].as_array().unwrap();
    assert_eq!(options[0]["complete"], true);
    assert_eq!(options[2]["complete"], false);
    assert_eq!(options[2]["unitCost"], Value::Null);
    assert_eq!(
        options[2]["gaps"],
        json!([{ "kind": "decryptorPrice", "typeId": PROCESS }])
    );
}

#[tokio::test]
async fn a_product_that_cannot_be_invented_is_not_found() {
    let fixture = fixture();

    // The Tristan is built from the source blueprint, not invented.
    let (status, _) = quote(&fixture.app, json!({ "productTypeId": TRISTAN })).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = quote(&fixture.app, json!({ "productTypeId": 1 })).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn an_unknown_facility_or_character_is_not_found() {
    let fixture = fixture();

    let (status, _) = quote(
        &fixture.app,
        json!({ "productTypeId": NEMESIS, "inventionFacilityId": Uuid::new_v4() }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = quote(
        &fixture.app,
        json!({ "productTypeId": NEMESIS, "characterId": Uuid::new_v4() }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn out_of_range_inputs_are_rejected() {
    let fixture = fixture();

    let (status, _) = quote(
        &fixture.app,
        json!({ "productTypeId": NEMESIS, "targetRuns": 0 }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = quote(
        &fixture.app,
        json!({ "productTypeId": NEMESIS, "skillOverrides": { ENCRYPTION.to_string(): 6 } }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn an_import_without_invention_data_says_so() {
    let fixture = fixture_with(false, all_prices());

    let (status, body) = quote(&fixture.app, json!({ "productTypeId": NEMESIS })).await;

    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["inventionDataAvailable"], false);
    assert_eq!(body["quote"], Value::Null);
}

/// The ticket freezes the option the quote shows, worked out here from
/// the quote's inputs.
#[ignore = "requires DATABASE_URL and a PostgreSQL test database"]
#[sqlx::test(migrations = "../../migrations")]
async fn a_ticket_freezes_the_chosen_option(pool: sqlx::PgPool) {
    let fixture = ticket_fixture(&pool).await;
    let inputs = json!({
        "productTypeId": NEMESIS,
        "characterId": fixture.character_id,
        "inventionFacilityId": fixture.facility_id,
        "manufacturingFacilityId": fixture.facility_id,
        "targetRuns": 10,
        "skillOverrides": { STARSHIP.to_string(): 5 },
    });
    let (status, quoted) = quote(&fixture.app, inputs.clone()).await;
    assert_eq!(status, StatusCode::OK, "{quoted}");
    let process = quoted["quote"]["options"]
        .as_array()
        .unwrap()
        .iter()
        .find(|option| option["decryptor"]["typeId"] == PROCESS)
        .unwrap()
        .clone();

    let (status, ticket) = create_ticket(
        &fixture.app,
        json!({
            "quote": inputs,
            "decryptorTypeId": PROCESS,
            "attempts": 12,
            "notes": "for the Nemesis run",
        }),
    )
    .await;

    assert_eq!(status, StatusCode::CREATED, "{ticket}");
    assert_eq!(ticket["kind"], "invention");
    assert_eq!(ticket["status"], "todo");
    assert_eq!(ticket["typeId"], NEMESIS_BLUEPRINT);
    assert_eq!(ticket["capturedName"], "Nemesis Blueprint");
    assert_eq!(ticket["quantity"], 12);
    assert_eq!(ticket["notes"], "for the Nemesis run");
    assert_eq!(ticket["orderId"], Value::Null);
    assert_eq!(ticket["sourceBuildId"], Value::Null);
    assert_eq!(ticket["executionSnapshot"], Value::Null);
    assert_eq!(ticket["estimatedUnitCost"], process["attemptCost"]);
    let attempt_cost = Decimal::from_str(process["attemptCost"].as_str().unwrap()).unwrap();
    assert_eq!(
        Decimal::from_str(ticket["estimatedLineTotal"].as_str().unwrap()).unwrap(),
        attempt_cost * Decimal::from(12)
    );

    let snapshot = &ticket["inventionSnapshot"];
    assert_eq!(snapshot["sourceBlueprintTypeId"], TRISTAN_BLUEPRINT);
    assert_eq!(snapshot["sourceBlueprintName"], "Tristan Blueprint");
    assert_eq!(snapshot["productTypeId"], NEMESIS);
    assert_eq!(snapshot["productName"], "Nemesis");
    assert_eq!(snapshot["decryptor"]["typeId"], PROCESS);
    assert_eq!(snapshot["decryptor"]["name"], "Process Decryptor");
    assert_eq!(snapshot["chance"], process["chance"]);
    assert_eq!(snapshot["copy"], process["copy"]);
    assert_eq!(snapshot["attemptCost"], process["attemptCost"]);
    assert_eq!(snapshot["costPerCopy"], process["costPerCopy"]);
    assert_eq!(snapshot["jobFee"], quoted["quote"]["jobFee"]["total"]);
    assert_eq!(snapshot["copyCost"], quoted["quote"]["copyFee"]["total"]);
    assert_eq!(
        snapshot["durationSeconds"],
        quoted["quote"]["inventionDurationSeconds"]
    );
    assert_eq!(
        snapshot["inventionFacilityId"],
        fixture.facility_id.to_string()
    );
    let materials = snapshot["materials"].as_array().unwrap();
    assert_eq!(materials.len(), 2);
    assert!(materials
        .iter()
        .all(|material| material["quantityPerAttempt"] == 2));

    // "No decryptor" is the option without a decryptor id.
    let (status, plain) = create_ticket(
        &fixture.app,
        json!({ "quote": { "productTypeId": NEMESIS }, "attempts": 1 }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{plain}");
    assert_eq!(plain["inventionSnapshot"]["decryptor"], Value::Null);
    assert_eq!(
        plain["inventionSnapshot"]["copy"],
        json!({ "materialEfficiency": 2, "timeEfficiency": 4, "runs": 1 })
    );
}

#[ignore = "requires DATABASE_URL and a PostgreSQL test database"]
#[sqlx::test(migrations = "../../migrations")]
async fn a_ticket_needs_valid_attempts_a_known_decryptor_and_an_inventable_product(
    pool: sqlx::PgPool,
) {
    let fixture = ticket_fixture(&pool).await;
    for attempts in [0, 10_001] {
        let (status, body) = create_ticket(
            &fixture.app,
            json!({ "quote": { "productTypeId": NEMESIS }, "attempts": attempts }),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{attempts}: {body}");
    }
    // A type that is not a decryptor of this quote.
    let (status, body) = create_ticket(
        &fixture.app,
        json!({ "quote": { "productTypeId": NEMESIS }, "decryptorTypeId": HULL, "attempts": 5 }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    let (status, body) = create_ticket(
        &fixture.app,
        json!({ "quote": { "productTypeId": TRISTAN }, "attempts": 5 }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");

    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tickets")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(count, 0);
}

/// Recording an outcome consumes the inputs actually used, costs each copy
/// that came out, and the cost shows on the copy once it is synced.
#[ignore = "requires DATABASE_URL and a PostgreSQL test database"]
#[sqlx::test(migrations = "../../migrations")]
async fn recording_an_outcome_costs_the_invented_copies(pool: sqlx::PgPool) {
    let fixture = ticket_fixture(&pool).await;
    seed_stock(
        &pool,
        &fixture,
        &[
            (
                DATACORE_STARSHIP,
                "Datacore - Gallentean Starship Engineering",
                100,
                1_000,
            ),
            (
                DATACORE_MECHANICAL,
                "Datacore - Mechanical Engineering",
                100,
                2_000,
            ),
            (AUGMENTATION, "Augmentation Decryptor", 10, 50_000),
        ],
    )
    .await;
    // Planned with a Process decryptor.
    let (status, ticket) = create_ticket(
        &fixture.app,
        json!({ "quote": { "productTypeId": NEMESIS }, "decryptorTypeId": PROCESS, "attempts": 4 }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{ticket}");
    let ticket_id = ticket["id"].as_str().unwrap().to_string();
    let record = format!("/api/tickets/{ticket_id}/record-invention");

    // Run with Augmentation instead: 4 attempts, 2 copies.
    let outcome = json!({
        "idempotencyKey": Uuid::new_v4(),
        "attempts": 4,
        "succeeded": 2,
        "decryptorTypeId": AUGMENTATION,
        "jobFees": "40000",
        "otherCost": "10000",
        "note": "first batch",
    });
    let (status, preview) = post(&fixture.app, &format!("{record}/preview"), outcome.clone()).await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    let lines = preview["lines"].as_array().unwrap();
    assert_eq!(lines.len(), 3);
    assert_eq!(lines[0]["typeId"], DATACORE_STARSHIP);
    assert_eq!(lines[0]["resulting"]["quantity"], 92);
    assert_eq!(lines[2]["typeId"], AUGMENTATION);
    assert_eq!(lines[2]["resulting"]["quantity"], 6);
    // The copy the decryptor actually used yields, not the planned one.
    assert_eq!(
        preview["copy"],
        json!({ "materialEfficiency": 0, "timeEfficiency": 6, "runs": 10 })
    );
    // 8 x 1,000 + 8 x 2,000 + 4 x 50,000 + 40,000 + 10,000.
    assert_eq!(whole(&preview["totalCost"]), Decimal::from(274_000));
    assert_eq!(whole(&preview["costPerCopy"]), Decimal::from(137_000));
    assert_eq!(whole(&preview["writtenOffCost"]), Decimal::ZERO);

    let (status, recorded) = post(&fixture.app, &record, outcome.clone()).await;
    assert_eq!(status, StatusCode::CREATED, "{recorded}");
    assert_eq!(recorded["recording"]["kind"], "invention");
    assert_eq!(recorded["recording"]["runsCompleted"], 4);
    let invention = &recorded["recording"]["invention"];
    assert_eq!(invention["successfulAttempts"], 2);
    assert_eq!(invention["decryptorTypeId"], AUGMENTATION);
    assert_eq!(whole(&invention["totalCost"]), Decimal::from(274_000));
    assert_eq!(recorded["summary"]["state"], "recorded");
    // The same key again records nothing more.
    let (status, replay) = post(&fixture.app, &record, outcome).await;
    assert_eq!(status, StatusCode::OK, "{replay}");

    // Nothing synced yet: the costs wait.
    let (_, tickets) = get(&fixture.app, "/api/tickets").await;
    let listed = &tickets.as_array().unwrap()[0];
    assert_eq!(listed["recording"]["state"], "recorded");
    assert_eq!(listed["recording"]["requestedQuantity"], 4);
    assert_eq!(listed["recordings"][0]["invention"]["copiesAttached"], 0);

    // The blueprints sync reports one of the two copies, three runs used.
    sqlx::query(
        "INSERT INTO blueprint_observations \
           (id, workspace_id, owner_id, eve_item_id, blueprint_type_id, captured_blueprint_name, \
            blueprint_kind, material_efficiency, time_efficiency, licensed_runs, location_id, \
            location_flag, observed_at, imported_at, source_checksum) \
         VALUES ($1, $2, $3, 555, $4, 'Nemesis Blueprint', 'copy', 0, 6, 7, 60003760, \
                 'Hangar', now(), now(), 'x')",
    )
    .bind(Uuid::new_v4())
    .bind(fixture.workspace_id)
    .bind(fixture.owner_id)
    .bind(NEMESIS_BLUEPRINT)
    .execute(&pool)
    .await
    .unwrap();
    let (status, library) = get(&fixture.app, "/api/industry/blueprints").await;
    assert_eq!(status, StatusCode::OK, "{library}");
    let cost = &library["rows"][0]["cost"];
    assert_eq!(whole(&cost["originalCost"]), Decimal::from(137_000));
    assert_eq!(cost["originalRuns"], 10);
    assert_eq!(whole(&cost["costPerRun"]), Decimal::from(13_700));
    assert_eq!(whole(&cost["remainingValue"]), Decimal::from(95_900));
    assert_eq!(cost["ticketId"], ticket["id"]);
    assert_eq!(cost["ticketDisplayId"], ticket["displayId"]);
    let (_, tickets) = get(&fixture.app, "/api/tickets").await;
    assert_eq!(
        tickets[0]["recordings"][0]["invention"]["copiesAttached"],
        1
    );
}

#[ignore = "requires DATABASE_URL and a PostgreSQL test database"]
#[sqlx::test(migrations = "../../migrations")]
async fn an_outcome_must_be_possible_and_name_a_real_decryptor(pool: sqlx::PgPool) {
    let fixture = ticket_fixture(&pool).await;
    let (_, ticket) = create_ticket(
        &fixture.app,
        json!({ "quote": { "productTypeId": NEMESIS }, "attempts": 4 }),
    )
    .await;
    let record = format!(
        "/api/tickets/{}/record-invention",
        ticket["id"].as_str().unwrap()
    );
    let outcome = |attempts: u64, succeeded: u64, decryptor: Value| {
        json!({
            "idempotencyKey": Uuid::new_v4(),
            "attempts": attempts,
            "succeeded": succeeded,
            "decryptorTypeId": decryptor,
            "jobFees": "0",
        })
    };

    let (status, body) = post(&fixture.app, &record, outcome(2, 3, Value::Null)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"]["code"], "invalid_invention_outcome");
    let (status, body) = post(&fixture.app, &record, outcome(0, 0, Value::Null)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    // A datacore is not a decryptor.
    let (status, body) = post(
        &fixture.app,
        &record,
        outcome(1, 1, json!(DATACORE_STARSHIP)),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    // Nothing in stock to consume.
    let (status, body) = post(&fixture.app, &record, outcome(1, 1, Value::Null)).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"]["code"], "insufficient_inventory");
}
