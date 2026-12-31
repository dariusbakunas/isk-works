//! `get_build_plan`: the user's plans, or what one of them costs today.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, Utc};
use iskworks_core::{
    Build, BuildCostProjection, BuildId, BuildPlanRevision, CostWarning, IndustryError, Money,
    PlannedMaterialLine,
};
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::mcp::response::{isk, limit, shortened, Answer, Page, ToolFailure};
use crate::mcp::McpServer;
use crate::{workspace_context, ApiError};

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct GetBuildPlanArgs {
    /// The plan to cost: its id, or its name in any case. Leave it out to
    /// list the plans.
    pub(crate) build: Option<String>,
    /// How many plans to list, 1 to 50. Default 20. No effect with `build`.
    pub(crate) limit: Option<u32>,
}

#[derive(Debug, Default, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BuildPlans {
    /// Last changed first. Null when `build` was given.
    plans: Option<Page<PlanSummary>>,
    /// Null unless `build` was given.
    plan: Option<Plan>,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct PlanSummary {
    /// Pass this as `build` to see the cost.
    id: String,
    name: String,
    product: String,
    runs: u64,
    /// False when nothing was planned yet, so there is no cost to show.
    has_saved_plan: bool,
    updated_at: DateTime<Utc>,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct Plan {
    id: String,
    name: String,
    product: String,
    runs: u64,
    produced_quantity: u64,
    /// The plan this build makes a component for. Null when it is a plan of
    /// its own.
    part_of_plan: Option<String>,
    /// False when a price or cost is unknown. Never present the amounts as
    /// the full cost then; the notes say what is missing.
    complete: bool,
    /// What the products cost to make: materials, components and
    /// installation, with stock at what the user paid for it.
    total_cost: Option<String>,
    unit_cost: Option<String>,
    /// The part of the cost still to be paid: purchases and installation.
    cash_to_spend: String,
    /// What the stock used by the plan cost the user.
    stock_used_at_cost: String,
    /// Fees for installing all jobs of the plan.
    installation_cost: String,
    /// The cost of components made beyond what is needed. Not part of
    /// `totalCost`.
    surplus_cost: String,
    /// What the products sell for, before market fees.
    expected_revenue: Option<String>,
    /// `expectedRevenue` minus `totalCost`.
    margin: Option<String>,
    /// Direct materials only, not those of components the plan makes.
    materials: Vec<Material>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
enum Sourcing {
    Buy,
    Produce,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct Material {
    item: String,
    sourcing: Sourcing,
    quantity: u64,
    /// How much of `quantity` comes out of stock.
    from_stock: u64,
    /// ISK per unit. For `buy` the average over stock and purchases, for
    /// `produce` what making one costs.
    unit_cost: Option<String>,
    cost: Option<String>,
}

#[tool_router(router = build_plan_router, vis = "pub(crate)")]
impl McpServer {
    #[tool(
        name = "get_build_plan",
        description = "The user's build plans, or the current cost, revenue and materials of one \
                       plan. Prices follow the settings saved in the plan. Costing a plan is \
                       limited to a few calls a minute.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn get_build_plan(
        &self,
        Parameters(args): Parameters<GetBuildPlanArgs>,
    ) -> Result<Json<Answer<BuildPlans>>, ToolFailure> {
        let now = Utc::now();
        let (workspace_id, _) = workspace_context(&self.state).await?;
        let builds = self.state.industry_repository()?;
        let Some(wanted) = args.build.as_deref().map(str::trim) else {
            let roots = builds.list_builds(workspace_id).await?;
            return Ok(Json(list_answer(roots, &args, now)?));
        };
        let build = match Uuid::parse_str(wanted) {
            Ok(id) => match builds.get_build(workspace_id, BuildId(id)).await {
                Err(IndustryError::BuildNotFound) => return Err(no_such_build()),
                found => found?,
            },
            Err(_) => pick_build(wanted, builds.list_builds(workspace_id).await?)?,
        };
        let root = self
            .state
            .industry_service()?
            .plan_root_of(workspace_id, build.id)
            .await?;
        let part_of = match root {
            Some(root) if root != build.id => {
                Some(builds.get_build(workspace_id, root).await?.name)
            }
            _ => None,
        };
        let cost = self
            .state
            .build_materials_coordinator()?
            .saved_plan_cost(workspace_id, &build)
            .await
            .map_err(ApiError::from)?;
        let Some((revision, cost)) = cost else {
            return Err(ToolFailure::invalid(format!(
                "\"{}\" has no saved plan yet, so its cost is unknown. The user can plan it on \
                 its Build page.",
                build.name
            )));
        };
        Ok(Json(plan_answer(build, part_of, &revision, &cost, now)))
    }
}

fn no_such_build() -> ToolFailure {
    ToolFailure::invalid("No such build. Call get_build_plan without arguments to list the plans.")
}

fn product(build: &Build) -> &str {
    &build.recipe.primary_product().type_name
}

fn pick_build(wanted: &str, roots: Vec<Build>) -> Result<Build, ToolFailure> {
    let folded = wanted.to_lowercase();
    let mut named: Vec<Build> = roots
        .into_iter()
        .filter(|build| build.name.trim().to_lowercase() == folded)
        .collect();
    match named.len() {
        0 => Err(no_such_build()),
        1 => Ok(named.remove(0)),
        count => {
            let choices: Vec<String> = named
                .iter()
                .map(|build| format!("{} ({}, {} runs)", build.id.0, product(build), build.runs))
                .collect();
            Err(ToolFailure::invalid(format!(
                "{count} plans have that name. Pass one of these ids: {}.",
                shortened(choices.iter().map(String::as_str))
            )))
        }
    }
}

fn list_answer(
    roots: Vec<Build>,
    args: &GetBuildPlanArgs,
    now: DateTime<Utc>,
) -> Result<Answer<BuildPlans>, ToolFailure> {
    let limit = limit(args.limit)?;
    let plans = roots
        .into_iter()
        .map(|build| PlanSummary {
            id: build.id.0.to_string(),
            product: product(&build).to_string(),
            runs: build.runs,
            has_saved_plan: build.draft_planning.is_some(),
            updated_at: build.updated_at,
            name: build.name,
        })
        .collect();
    Ok(Answer {
        as_of: now,
        data: BuildPlans {
            plans: Some(Page::first(plans, limit)),
            plan: None,
        },
        notes: Vec::new(),
    })
}

fn plan_answer(
    build: Build,
    part_of_plan: Option<String>,
    revision: &BuildPlanRevision,
    cost: &BuildCostProjection,
    now: DateTime<Utc>,
) -> Answer<BuildPlans> {
    let money = |value: Money| isk(value.0);
    let root = &cost.root;
    let plan = Plan {
        id: build.id.0.to_string(),
        product: product(&build).to_string(),
        runs: revision.runs,
        produced_quantity: root.produced_quantity,
        part_of_plan,
        complete: cost.complete,
        total_cost: root.planning_total_production_cost.map(money),
        unit_cost: root.unit_production_cost.map(money),
        cash_to_spend: money(root.total_fresh_outlay),
        stock_used_at_cost: money(root.total_inventory_basis_consumed),
        installation_cost: money(root.total_own_installation_paid),
        surplus_cost: money(root.total_surplus_retained_basis),
        expected_revenue: revision.expected_revenue.map(money),
        margin: revision.estimated_margin.map(money),
        materials: revision.material_lines.iter().map(material).collect(),
        name: build.name,
    };
    let mut notes = Vec::new();
    if !cost.complete {
        notes.push(
            "The cost is incomplete: an amount that is null is unknown, and the others leave out \
             what is missing."
                .to_string(),
        );
    }
    notes.extend(warning_notes(cost));
    if revision.expected_revenue.is_none() {
        notes.push(
            "The product has no price in the plan's market, so revenue and margin are unknown."
                .to_string(),
        );
    }
    Answer {
        as_of: now,
        data: BuildPlans {
            plans: None,
            plan: Some(plan),
        },
        notes,
    }
}

fn material(line: &PlannedMaterialLine) -> Material {
    let produced = line.planning_evidence.as_ref();
    let unit_cost = match produced {
        Some(evidence) => evidence.child_unit_production_cost,
        None => line.unit_price,
    };
    Material {
        item: line.type_name.clone(),
        sourcing: if produced.is_some() || line.is_build_resolved {
            Sourcing::Produce
        } else {
            Sourcing::Buy
        },
        quantity: line.total_quantity,
        from_stock: line.reused_quantity.unwrap_or(0),
        unit_cost: unit_cost.map(|cost| isk(cost.0)),
        cost: line.line_total.map(|cost| isk(cost.0)),
    }
}

/// One note per kind of problem, naming the items it affects anywhere in
/// the plan.
fn warning_notes(cost: &BuildCostProjection) -> Vec<String> {
    let names: BTreeMap<i64, &str> = cost
        .boundaries
        .iter()
        .map(|boundary| (boundary.type_id, boundary.type_name.as_str()))
        .collect();
    let mut unpriced = BTreeSet::new();
    let mut uncosted = BTreeSet::new();
    let mut unresolved = BTreeSet::new();
    let mut stale = BTreeSet::new();
    let (mut fees_unknown, mut no_facility, mut overflow) = (false, false, false);
    for warning in &cost.warnings {
        let name = |type_id: &i64| names.get(type_id).copied().unwrap_or("an unknown item");
        match warning {
            CostWarning::MissingFreshPrice { type_id, .. } => {
                unpriced.insert(name(type_id));
            }
            CostWarning::MissingInventoryBasis { type_id, .. } => {
                uncosted.insert(name(type_id));
            }
            CostWarning::UnresolvedBuild { type_id, .. } => {
                unresolved.insert(name(type_id));
            }
            CostWarning::StaleFreshPrice { type_id, .. } => {
                stale.insert(name(type_id));
            }
            CostWarning::MissingAdjustedPrice { .. }
            | CostWarning::MissingSystemCostIndex { .. } => fees_unknown = true,
            CostWarning::NoFacilitySelected { .. } => no_facility = true,
            CostWarning::ArithmeticOverflow { .. } => overflow = true,
            // Its own cause is in the list too.
            CostWarning::ChildCostIncomplete { .. } => {}
        }
    }
    let mut notes = Vec::new();
    for (items, text) in [
        (unpriced, "No market price for"),
        (uncosted, "Stock without a known cost is used for"),
        (unresolved, "Set to be made, but nothing in the plan makes"),
        (stale, "Prices are out of date for"),
    ] {
        if !items.is_empty() {
            notes.push(format!("{text}: {}.", shortened(items)));
        }
    }
    if no_facility {
        notes.push("Some jobs have no facility yet, so their fees are unknown.".to_string());
    }
    if fees_unknown {
        notes.push(
            "Some job fees are unknown: EVE's cost index or adjusted prices are missing."
                .to_string(),
        );
    }
    if overflow {
        notes.push("Some amounts were too large to calculate.".to_string());
    }
    notes
}

#[cfg(test)]
mod tests {
    use iskworks_core::{BuildRecipe, RootCostSummary};
    use serde_json::{json, Value};

    use super::*;

    fn now() -> DateTime<Utc> {
        "2026-12-31T12:00:00Z".parse().unwrap()
    }

    fn build(id: u128, name: &str) -> Build {
        let line = |type_id: i64, name: &str| json!({"typeId": type_id, "typeName": name, "quantityPerRun": 1, "sortOrder": 0});
        let recipe: BuildRecipe = serde_json::from_value(json!({
            "kind": "manufacturing", "sourceSdeDatasetId": Uuid::from_u128(9),
            "sourceSdeVersion": "1", "blueprintTypeId": 691, "blueprintName": "Rifter Blueprint",
            "durationSecondsPerRun": 60, "materials": [line(34, "Tritanium")],
            "products": [line(587, "Rifter")], "fingerprint": "fp",
        }))
        .unwrap();
        serde_json::from_value(json!({
            "id": Uuid::from_u128(id), "workspaceId": Uuid::from_u128(1),
            "ownerId": Uuid::from_u128(2), "name": name, "recipe": recipe, "runs": 10,
            "notes": "", "revision": 1, "createdAt": now(), "updatedAt": now(),
            "draftPlanning": null, "recipeCurrency": "current", "activeSdeVersion": null,
        }))
        .unwrap()
    }

    fn revision(complete: bool) -> BuildPlanRevision {
        let line = |name: &str, unit: Value, total: Value, evidence: Value| {
            json!({
                "typeId": 34, "typeName": name, "quantityPerRun": 1, "totalQuantity": 10,
                "unitPrice": unit, "lineTotal": total, "missing": total.is_null(),
                "reusedQuantity": 4, "planningEvidence": evidence,
            })
        };
        let made = json!({
            "childOpIndex": 1, "childProducedQuantity": 12, "childConsumedQuantity": 6,
            "childUnitProductionCost": "20", "childConsumedCost": "120",
            "childSurplusQuantity": 6, "childSurplusRetainedBasis": "120",
        });
        let price = if complete { json!("5") } else { Value::Null };
        let total = if complete { json!("50") } else { Value::Null };
        serde_json::from_value(json!({
            "id": Uuid::from_u128(5), "revision": 1, "runs": 10, "recipeFingerprint": "fp",
            "snapshot": {
                "id": Uuid::from_u128(6), "priceSourceId": null, "sourceName": "Jita",
                "sourceRevision": 1, "createdAt": now(), "items": [],
            },
            "pricingComplete": complete, "estimatedMaterialCost": "170",
            "expectedRevenue": complete.then_some("1000"),
            "estimatedMargin": complete.then_some("780"),
            "missingPriceCount": 0, "active": true, "plannedAt": now(), "supersededAt": null,
            "materialLines": [
                line("Tritanium", price, total, Value::Null),
                line("Hull Section", Value::Null, json!("180"), made),
            ],
            "manufacturingFacility": null, "reactionFacility": null, "blueprint": null,
        }))
        .unwrap()
    }

    fn cost(warnings: Vec<CostWarning>) -> BuildCostProjection {
        let complete = warnings.is_empty();
        let money = |value: &str| Money::parse(value).unwrap();
        BuildCostProjection {
            operations: Vec::new(),
            boundaries: Vec::new(),
            root: RootCostSummary {
                root_op_index: 0,
                planning_total_production_cost: complete.then(|| money("220")),
                produced_quantity: 10,
                unit_production_cost: complete.then(|| money("22")),
                total_fresh_outlay: money("150"),
                total_inventory_basis_consumed: money("70"),
                total_own_installation_paid: money("50.125"),
                total_surplus_retained_basis: money("120"),
                adjusted_price_observed_at: None,
                complete,
            },
            complete,
            warnings,
        }
    }

    #[test]
    fn a_plan_shows_its_cost_and_how_each_material_is_sourced() {
        let answer = plan_answer(
            build(3, "My Rifters"),
            None,
            &revision(true),
            &cost(vec![]),
            now(),
        );
        assert!(answer.notes.is_empty());
        assert_eq!(
            serde_json::to_value(&answer.data).unwrap(),
            json!({"plans": null, "plan": {
                "id": Uuid::from_u128(3), "name": "My Rifters", "product": "Rifter", "runs": 10,
                "producedQuantity": 10, "partOfPlan": null, "complete": true,
                "totalCost": "220.00", "unitCost": "22.00", "cashToSpend": "150.00",
                "stockUsedAtCost": "70.00", "installationCost": "50.13",
                "surplusCost": "120.00", "expectedRevenue": "1000.00", "margin": "780.00",
                "materials": [
                    {"item": "Tritanium", "sourcing": "buy", "quantity": 10, "fromStock": 4,
                     "unitCost": "5.00", "cost": "50.00"},
                    {"item": "Hull Section", "sourcing": "produce", "quantity": 10,
                     "fromStock": 4, "unitCost": "20.00", "cost": "180.00"},
                ],
            }})
        );
    }

    #[test]
    fn an_incomplete_cost_says_so_and_what_is_missing() {
        let price = |type_id| CostWarning::MissingFreshPrice {
            op_index: 0,
            traversal_index: 0,
            type_id,
        };
        let warnings = vec![
            price(34),
            price(35),
            CostWarning::NoFacilitySelected { op_index: 0 },
        ];
        let part_of = Some("Big plan".to_string());
        let answer = plan_answer(
            build(3, "Hulls"),
            part_of,
            &revision(false),
            &cost(warnings),
            now(),
        );
        let plan = answer.data.plan.unwrap();
        assert!(!plan.complete);
        assert_eq!(plan.part_of_plan.as_deref(), Some("Big plan"));
        assert!(plan.total_cost.is_none() && plan.margin.is_none());
        assert!(plan.materials[0].cost.is_none());
        assert_eq!(answer.notes.len(), 4);
        assert!(answer.notes[0].starts_with("The cost is incomplete"));
        assert!(answer.notes[1].starts_with("No market price for:"));
        assert!(answer.notes[2].contains("no facility"));
        assert!(answer.notes[3].contains("revenue and margin are unknown"));
    }

    #[test]
    fn a_name_finds_one_plan_and_a_shared_name_lists_the_ids() {
        let roots = || vec![build(1, "Rifters"), build(2, "Twin"), build(3, "TWIN")];
        assert_eq!(pick_build("rifters", roots()).unwrap().id, build(1, "").id);
        let shared = pick_build("twin", roots()).unwrap_err();
        for id in [2, 3] {
            assert!(shared.message.contains(&Uuid::from_u128(id).to_string()));
        }
        assert!(shared.message.contains("(Rifter, 10 runs)"));
        assert_eq!(pick_build("Rift", roots()).unwrap_err(), no_such_build());
    }

    #[test]
    fn the_list_says_which_plans_can_be_costed() {
        let args = GetBuildPlanArgs {
            limit: Some(1),
            ..Default::default()
        };
        let answer = list_answer(vec![build(1, "A"), build(2, "B")], &args, now()).unwrap();
        let page = answer.data.plans.unwrap();
        assert_eq!((page.total, page.returned), (2, 1));
        assert_eq!(page.items[0].id, Uuid::from_u128(1).to_string());
        assert_eq!(page.items[0].product, "Rifter");
        assert!(!page.items[0].has_saved_plan);
    }
}
