//! `find_opportunities`: what is worth building at today's prices.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Duration, Utc};
use iskworks_core::{
    profitability_scope, EvaluateOpportunitiesCommand, FacilityRole, IndustryFacilityProfile,
    OpportunityCandidate, OpportunityCompleteness, OpportunityEvaluation,
    OpportunityEvidenceQuality, OpportunitySystemIndexSource, OpportunityWarningDetails,
    OpportunityWarningKind, ProfitabilityScopeId,
};
use iskworks_sde::CandidateRecipeKind;
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::default_market;
use crate::mcp::response::{isk, limit, percent, shortened, Answer, Page, ToolFailure};
use crate::mcp::McpServer;
use crate::workspace_context;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Scope {
    T1Frigates,
    T1Destroyers,
    T1Cruisers,
    T1Battlecruisers,
    T1Battleships,
    T1IndustrialShips,
    T1Rigs,
    Reactions,
}

impl From<Scope> for ProfitabilityScopeId {
    fn from(scope: Scope) -> Self {
        match scope {
            Scope::T1Frigates => Self::T1Frigates,
            Scope::T1Destroyers => Self::T1Destroyers,
            Scope::T1Cruisers => Self::T1Cruisers,
            Scope::T1Battlecruisers => Self::T1Battlecruisers,
            Scope::T1Battleships => Self::T1Battleships,
            Scope::T1IndustrialShips => Self::T1IndustrialShips,
            Scope::T1Rigs => Self::T1Rigs,
            Scope::Reactions => Self::Reactions,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RankBy {
    #[default]
    ProfitPerHour,
    Profit,
    Margin,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct FindOpportunitiesArgs {
    /// What to compare.
    pub(crate) scope: Scope,
    /// Where to build: a facility of the user, by name or id. Can be left
    /// out when only one fits; otherwise the error lists them.
    pub(crate) facility: Option<String>,
    /// Blueprint material efficiency, 0 to 10. Default 10. Not for
    /// `reactions`.
    pub(crate) material_efficiency: Option<u8>,
    /// Blueprint time efficiency, 0 to 20. Default 20. Not for `reactions`.
    pub(crate) time_efficiency: Option<u8>,
    /// Default `profit_per_hour`. All three assume selling with sell orders.
    pub(crate) rank_by: Option<RankBy>,
    /// How many products to return, 1 to 50. Default 20.
    pub(crate) limit: Option<u32>,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Opportunities {
    scope: Scope,
    facility: String,
    /// Null for reactions.
    material_efficiency: Option<u8>,
    time_efficiency: Option<u8>,
    /// Every amount is for this many runs.
    runs: u64,
    /// Where materials are bought and products sold.
    market: Option<String>,
    oldest_price_at: Option<DateTime<Utc>>,
    newest_price_at: Option<DateTime<Utc>>,
    /// Best first.
    products: Page<Opportunity>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
enum Evidence {
    Strong,
    Qualified,
    Weak,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Opportunity {
    product: String,
    quantity: u64,
    /// Materials bought from sell orders, plus the job fee.
    cost: Option<String>,
    /// At the lowest sell order's price.
    sell_value: Option<String>,
    /// `sellValue` minus `cost`.
    profit: Option<String>,
    /// Profit in percent of `sellValue`.
    margin_percent: Option<f64>,
    profit_per_hour: Option<String>,
    /// Profit when sold to buy orders right away. Null when they don't
    /// cover the quantity.
    immediate_sale_profit: Option<String>,
    duration_seconds: Option<u64>,
    /// Sell orders to compete with, and the units in them. Few of them make
    /// the price unreliable.
    sell_orders: Option<u64>,
    sell_order_quantity: Option<u64>,
    /// How far to trust the prices behind it. Warn the user about `weak`.
    evidence: Evidence,
    /// Null when every price behind it is up to date.
    old_prices: Option<OldPrices>,
}

/// Out-of-date prices a product's profit relies on.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OldPrices {
    /// The product's own price, so its `sellValue` may be off.
    product: bool,
    /// How many of its materials, so its `cost` may be off.
    materials: usize,
    /// When the oldest of them was last checked.
    oldest_checked_at: Option<DateTime<Utc>>,
}

#[tool_router(router = opportunities_router, vis = "pub(crate)")]
impl McpServer {
    #[tool(
        name = "find_opportunities",
        description = "Ranks products by what one run would earn at current market prices, \
                       buying all materials. Assumes fully researched blueprints unless told \
                       otherwise; list_blueprints has the real ME and TE. Limited to a few calls \
                       a minute.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn find_opportunities(
        &self,
        Parameters(args): Parameters<FindOpportunitiesArgs>,
    ) -> Result<Json<Answer<Opportunities>>, ToolFailure> {
        let now = Utc::now();
        limit(args.limit)?;
        let kind = recipe_kind(args.scope)?;
        let (material_efficiency, time_efficiency) = efficiencies(&args, kind)?;
        let (workspace_id, owner_id) = workspace_context(&self.state).await?;
        let facility = pick_facility(
            self.state.facility_repository()?.list(workspace_id).await?,
            args.facility.as_deref(),
            kind,
        )?;
        let (market_scope, market) = default_market(&self.state, workspace_id).await?;
        let evaluation = self
            .state
            .opportunity_service()?
            .evaluate(
                workspace_id,
                owner_id,
                EvaluateOpportunitiesCommand {
                    scope_id: args.scope.into(),
                    facility_profile_id: facility.id,
                    material_efficiency,
                    time_efficiency,
                    market_scope,
                },
                now,
            )
            .await?;
        Ok(Json(opportunities_answer(
            evaluation,
            facility.name,
            market,
            &args,
            now,
        )?))
    }
}

fn recipe_kind(scope: Scope) -> Result<CandidateRecipeKind, ToolFailure> {
    profitability_scope(scope.into())
        .map(|scope| scope.recipe_kind)
        .ok_or_else(|| ToolFailure::invalid("That scope isn't available."))
}

fn efficiencies(
    args: &FindOpportunitiesArgs,
    kind: CandidateRecipeKind,
) -> Result<(Option<u8>, Option<u8>), ToolFailure> {
    let (material, time) = (args.material_efficiency, args.time_efficiency);
    match kind {
        CandidateRecipeKind::Reaction if material.is_some() || time.is_some() => Err(
            ToolFailure::invalid("Reactions have no material or time efficiency. Leave both out."),
        ),
        CandidateRecipeKind::Reaction => Ok((None, None)),
        CandidateRecipeKind::Manufacturing => {
            let (material, time) = (material.unwrap_or(10), time.unwrap_or(20));
            if material > 10 || time > 20 {
                return Err(ToolFailure::invalid(
                    "materialEfficiency goes up to 10 and timeEfficiency up to 20.",
                ));
            }
            Ok((Some(material), Some(time)))
        }
    }
}

fn pick_facility(
    facilities: Vec<IndustryFacilityProfile>,
    wanted: Option<&str>,
    kind: CandidateRecipeKind,
) -> Result<IndustryFacilityProfile, ToolFailure> {
    let (role, purpose) = match kind {
        CandidateRecipeKind::Manufacturing => (FacilityRole::Manufacturing, "manufacturing"),
        CandidateRecipeKind::Reaction => (FacilityRole::Reaction, "reactions"),
    };
    let fitting: Vec<IndustryFacilityProfile> = facilities
        .into_iter()
        .filter(|facility| facility.archived_at.is_none() && facility.role == role)
        .collect();
    if fitting.is_empty() {
        return Err(ToolFailure::invalid(format!(
            "The user has no facility for {purpose}. They can add one on the Facilities page."
        )));
    }
    let names = || {
        let quoted: Vec<String> = fitting.iter().map(|f| format!("\"{}\"", f.name)).collect();
        shortened(quoted.iter().map(String::as_str))
    };
    let Some(wanted) = wanted.map(str::trim) else {
        if fitting.len() > 1 {
            return Err(ToolFailure::invalid(format!(
                "Several facilities fit. Pass one as facility: {}.",
                names()
            )));
        }
        return Ok(fitting.into_iter().next().expect("one facility"));
    };
    let id = Uuid::parse_str(wanted).ok();
    let folded = wanted.to_lowercase();
    let matching: Vec<&IndustryFacilityProfile> = fitting
        .iter()
        .filter(|facility| match id {
            Some(id) => facility.id.0 == id,
            None => facility.name.trim().to_lowercase() == folded,
        })
        .collect();
    match matching.as_slice() {
        [one] => Ok((*one).clone()),
        [] => Err(ToolFailure::invalid(format!(
            "No such facility for {purpose}. Available: {}.",
            names()
        ))),
        several => {
            let ids: Vec<String> = several.iter().map(|f| f.id.0.to_string()).collect();
            Err(ToolFailure::invalid(format!(
                "Several facilities have that name. Pass one of these ids: {}.",
                shortened(ids.iter().map(String::as_str))
            )))
        }
    }
}

fn opportunities_answer(
    evaluation: OpportunityEvaluation,
    facility: String,
    market: Option<String>,
    args: &FindOpportunitiesArgs,
    now: DateTime<Utc>,
) -> Result<Answer<Opportunities>, ToolFailure> {
    let limit = limit(args.limit)?;
    let rankings = &evaluation.rankings;
    let ranking = match args.rank_by.unwrap_or_default() {
        RankBy::ProfitPerHour => &rankings.sell_side_gross_profit_per_manufacturing_hour,
        RankBy::Profit => &rankings.sell_side_gross_profit,
        RankBy::Margin => &rankings.sell_side_gross_margin,
    };
    let candidates: HashMap<i64, &OpportunityCandidate> = evaluation
        .candidates
        .iter()
        .map(|candidate| (candidate.product_type_id, candidate))
        .collect();
    let products: Vec<Opportunity> = ranking
        .iter()
        .filter_map(|entry| candidates.get(&entry.product_type_id))
        .filter(|candidate| {
            candidate.valuations.sell_side.completeness == OpportunityCompleteness::Complete
        })
        .map(|candidate| opportunity(candidate, evaluation.calculated_at))
        .collect();

    let notes = notes(&evaluation, ranking.len() - products.len(), &products);
    let context = &evaluation.context;
    Ok(Answer {
        as_of: now,
        data: Opportunities {
            scope: args.scope,
            facility,
            material_efficiency: context.material_efficiency,
            time_efficiency: context.time_efficiency,
            runs: context.runs,
            market,
            oldest_price_at: evaluation.readiness.oldest_market_observed_at,
            newest_price_at: evaluation.readiness.newest_market_observed_at,
            products: Page::first(products, limit),
        },
        notes,
    })
}

fn opportunity(candidate: &OpportunityCandidate, calculated_at: DateTime<Utc>) -> Opportunity {
    let sell = &candidate.valuations.sell_side;
    let book = candidate.output_market_evidence.as_ref();
    let decimal = |text: &Option<String>| text.as_ref()?.parse::<Decimal>().ok();
    Opportunity {
        product: candidate.product_name.clone(),
        quantity: candidate.output_quantity,
        cost: candidate
            .metrics
            .total_estimated_manufacturing_cost
            .map(|cost| isk(cost.0)),
        sell_value: sell.revenue.map(|value| isk(value.0)),
        profit: sell.gross_profit.map(|profit| isk(profit.0)),
        margin_percent: decimal(&sell.gross_margin_percent).and_then(percent),
        profit_per_hour: decimal(&sell.gross_profit_per_manufacturing_hour).map(isk),
        immediate_sale_profit: candidate
            .valuations
            .immediate_liquidation
            .gross_profit
            .map(|profit| isk(profit.0)),
        duration_seconds: candidate.effective_duration_seconds,
        sell_orders: book.map(|book| book.sell_order_count),
        sell_order_quantity: book.map(|book| book.total_visible_sell_quantity),
        evidence: match candidate.quality.evidence_quality {
            OpportunityEvidenceQuality::Strong => Evidence::Strong,
            OpportunityEvidenceQuality::Qualified => Evidence::Qualified,
            OpportunityEvidenceQuality::Weak => Evidence::Weak,
        },
        old_prices: old_prices(candidate, calculated_at),
    }
}

fn old_prices(candidate: &OpportunityCandidate, calculated_at: DateTime<Utc>) -> Option<OldPrices> {
    let (mut old, mut oldest_age) = (HashSet::new(), None);
    for warning in &candidate.warnings {
        if warning.kind != OpportunityWarningKind::StaleMarketEvidence {
            continue;
        }
        old.extend(warning.type_ids.iter().copied());
        // The age, not `observed_at`: a price confirmed since it was fetched
        // is only as old as that check.
        if let Some(OpportunityWarningDetails::StaleMarketEvidence { age_seconds, .. }) =
            &warning.details
        {
            oldest_age = oldest_age.max(Some(*age_seconds));
        }
    }
    if old.is_empty() {
        return None;
    }
    let product = old.remove(&candidate.product_type_id);
    Some(OldPrices {
        product,
        materials: old.len(),
        oldest_checked_at: oldest_age
            .and_then(|seconds| Duration::try_seconds(i64::try_from(seconds).ok()?))
            .and_then(|age| calculated_at.checked_sub_signed(age)),
    })
}

fn notes(
    evaluation: &OpportunityEvaluation,
    incomplete: usize,
    products: &[Opportunity],
) -> Vec<String> {
    let readiness = &evaluation.readiness;
    let mut notes = vec![
        "Profit is before sales tax, broker fees, hauling and the cost of the blueprint."
            .to_string(),
    ];
    if incomplete > 0 {
        notes.push(format!(
            "{incomplete} products are left out because a price or the job fee is unknown."
        ));
    }
    if evaluation.excluded_count > 0 {
        notes.push(format!(
            "{} special-edition products are left out.",
            evaluation.excluded_count
        ));
    }
    if readiness.system_index_source == OpportunitySystemIndexSource::Missing {
        notes.push("The facility's system cost index is unknown, so job fees are too.".to_string());
    }
    if readiness.market_missing_count > 0 {
        notes.push(format!(
            "{} items have no prices yet. ISK Works is fetching them; try again in a few minutes.",
            readiness.market_missing_count
        ));
    }
    if readiness.market_stale_count > 0 {
        notes.push(format!(
            "Prices of {} items are out of date. They affect {} of {} products; see oldPrices.",
            readiness.market_stale_count,
            products.iter().filter(|p| p.old_prices.is_some()).count(),
            products.len()
        ));
    }
    notes
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn args(value: serde_json::Value) -> FindOpportunitiesArgs {
        serde_json::from_value(value).unwrap()
    }

    fn facility(id: u128, name: &str, role: &str, archived: bool) -> IndustryFacilityProfile {
        let now = "2026-12-31T12:00:00Z";
        serde_json::from_value(json!({
            "id": Uuid::from_u128(id), "workspaceId": Uuid::from_u128(1), "name": name,
            "kind": "npcStation", "role": role, "structureId": null, "structureTypeId": null,
            "structureTypeName": "", "solarSystemId": null, "solarSystemName": "Jita",
            "securityClass": "highSec", "materialReductionPercent": "0",
            "timeReductionPercent": "0", "jobCostReductionPercent": "0",
            "facilityTaxPercent": "0", "sccSurchargePercent": "4",
            "allianceSurchargePercent": "0", "fixedSupplementalCost": "0",
            "manualSystemCostIndex": null, "notes": "", "rigs": [],
            "archivedAt": archived.then_some(now), "revision": 1,
            "createdAt": now, "updatedAt": now,
        }))
        .unwrap()
    }

    #[test]
    fn a_facility_is_only_guessed_when_there_is_one_choice() {
        use CandidateRecipeKind::{Manufacturing, Reaction};
        let all = || {
            vec![
                facility(1, "Forge", "manufacturing", false),
                facility(2, "Mill", "manufacturing", false),
                facility(3, "Old forge", "manufacturing", true),
                facility(4, "Forge", "manufacturing", true),
                facility(5, "Reactor", "reaction", false),
            ]
        };
        let pick = |wanted, kind| pick_facility(all(), wanted, kind).map(|f| f.id.0.as_u128());
        assert_eq!(pick(None, Reaction), Ok(5));
        assert_eq!(pick(Some(" forge"), Manufacturing), Ok(1));
        let id = Uuid::from_u128(2).to_string();
        assert_eq!(pick(Some(&id), Manufacturing), Ok(2));

        let several = pick(None, Manufacturing).unwrap_err().message;
        assert!(several.contains("\"Forge\", \"Mill\"") && !several.contains("Old"));
        let miss = pick(Some("Reactor"), Manufacturing).unwrap_err().message;
        assert!(miss.contains("\"Mill\""));

        let none = pick_facility(vec![], None, Reaction).unwrap_err().message;
        assert!(none.contains("no facility for reactions"));
        let twins = vec![
            facility(6, "Twin", "reaction", false),
            facility(7, "twin", "reaction", false),
        ];
        let shared = pick_facility(twins, Some("Twin"), Reaction).unwrap_err();
        assert!(shared.message.contains(&Uuid::from_u128(7).to_string()));
    }

    #[test]
    fn blueprints_default_to_fully_researched_and_reactions_have_none() {
        let of = |value| {
            let args = args(value);
            efficiencies(&args, recipe_kind(args.scope).unwrap())
        };
        assert_eq!(of(json!({"scope": "t1-rigs"})), Ok((Some(10), Some(20))));
        assert_eq!(
            of(json!({"scope": "t1-frigates", "materialEfficiency": 0})),
            Ok((Some(0), Some(20)))
        );
        assert_eq!(of(json!({"scope": "reactions"})), Ok((None, None)));
        for bad in [
            json!({"scope": "reactions", "timeEfficiency": 0}),
            json!({"scope": "t1-rigs", "materialEfficiency": 11}),
        ] {
            assert!(!of(bad).unwrap_err().internal);
        }
    }

    #[test]
    fn every_scope_of_the_app_has_its_own() {
        for scope in iskworks_core::supported_profitability_scopes() {
            let ours: Scope = serde_json::from_value(json!(scope.id.as_str())).unwrap();
            assert_eq!(ProfitabilityScopeId::from(ours), scope.id);
        }
    }

    fn candidate(id: i64, profit: Option<&str>) -> OpportunityCandidate {
        use iskworks_core::{
            FacilityProfileId, Money, OpportunityEivBasis, OpportunityEligibility,
            OpportunityEligibilityStatus, OpportunityMetrics, OpportunityQuality,
            OpportunityRecipeIdentity, OpportunityValuation, OpportunityValuations,
        };
        let money = |value: &str| Money::parse(value).unwrap();
        let valuation = |profit: Option<&str>| OpportunityValuation {
            revenue: profit.map(|_| money("1000")),
            gross_profit: profit.map(money),
            gross_margin_percent: profit.map(|_| "85.84892390459".into()),
            gross_profit_per_manufacturing_hour: profit.map(|_| "1300.7212".into()),
            completeness: if profit.is_some() {
                OpportunityCompleteness::Complete
            } else {
                OpportunityCompleteness::Incomplete
            },
        };
        OpportunityCandidate {
            scope_id: ProfitabilityScopeId::T1Frigates,
            product_type_id: id,
            product_name: format!("Item {id}"),
            recipe: OpportunityRecipeIdentity::Manufacturing {
                blueprint_type_id: id,
                blueprint_name: String::new(),
            },
            sde_version: String::new(),
            recipe_fingerprint: String::new(),
            runs: 1,
            output_quantity: 1,
            base_duration_seconds: Some(60),
            effective_duration_seconds: Some(50),
            material_efficiency: Some(10),
            time_efficiency: Some(20),
            facility_profile_id: FacilityProfileId(Uuid::from_u128(1)),
            facility_revision: 1,
            metrics: OpportunityMetrics {
                material_cost: None,
                installation_cost: None,
                total_estimated_manufacturing_cost: Some(money("141.5")),
                estimated_output_value: None,
                estimated_gross_profit: None,
                gross_margin_percent: None,
                estimated_gross_profit_per_unit: None,
                estimated_gross_profit_per_run: None,
                estimated_gross_profit_per_manufacturing_hour: None,
                capital_required: None,
            },
            completeness: OpportunityCompleteness::Complete,
            warnings: vec![],
            missing_price_type_ids: vec![],
            valuations: OpportunityValuations {
                sell_side: valuation(profit),
                immediate_liquidation: valuation(None),
            },
            output_market_evidence: None,
            eiv_basis: OpportunityEivBasis {
                complete: true,
                required_material_count: 0,
                observed_material_count: 0,
                missing_materials: vec![],
            },
            eligibility: OpportunityEligibility {
                status: OpportunityEligibilityStatus::Eligible,
                exclusion_reasons: vec![],
            },
            quality: OpportunityQuality {
                evidence_quality: OpportunityEvidenceQuality::Weak,
            },
        }
    }

    fn evaluation() -> OpportunityEvaluation {
        use iskworks_core::{
            FacilityProfileId, MarketPricingPolicy, OpportunityEvaluationContext,
            OpportunityEvidenceState, OpportunityEvidenceStatus, OpportunityRankingEntry,
            OpportunityRankings, OpportunityReadiness,
        };
        let now: DateTime<Utc> = "2026-12-31T12:00:00Z".parse().unwrap();
        let status = || OpportunityEvidenceStatus {
            state: OpportunityEvidenceState::Fresh,
            usable: true,
            observed_at: Some(now),
            age_seconds: Some(0),
            refresh_pending: false,
            last_refresh_error: None,
        };
        let ranked = |ids: [i64; 3]| {
            ids.map(|id| OpportunityRankingEntry {
                product_type_id: id,
                recipe_type_id: id,
            })
            .to_vec()
        };
        OpportunityEvaluation {
            context: OpportunityEvaluationContext {
                scope_id: ProfitabilityScopeId::T1Frigates,
                facility_profile_id: FacilityProfileId(Uuid::from_u128(1)),
                facility_revision: 1,
                market_region_id: 10_000_002,
                market_location_id: Some(60_003_760),
                material_efficiency: Some(10),
                time_efficiency: Some(20),
                runs: 1,
                material_pricing_policy: MarketPricingPolicy::AcquireQuantityFromSellOrders,
                output_pricing_policy: MarketPricingPolicy::LowestSell,
                inventory_reuse_enabled: false,
                recursive_component_expansion_enabled: false,
            },
            calculated_at: now,
            elapsed_milliseconds: 1,
            candidate_count: 3,
            complete_count: 2,
            incomplete_count: 1,
            default_ranking_eligible_count: 3,
            excluded_count: 2,
            strong_evidence_count: 0,
            qualified_evidence_count: 0,
            weak_evidence_count: 3,
            required_market_type_ids: vec![],
            readiness: OpportunityReadiness {
                registered_at: now,
                local_read_at: now,
                required_material_type_count: 1,
                required_output_type_count: 3,
                market_fresh_count: 1,
                market_stale_count: 4,
                market_missing_count: 1,
                market_pending_count: 0,
                market_failed_count: 0,
                oldest_market_observed_at: Some(now),
                newest_market_observed_at: Some(now),
                adjusted_prices: status(),
                system_index_source: OpportunitySystemIndexSource::Observed,
                system_index: status(),
                stale_but_complete_count: 0,
                refresh_pending: false,
            },
            candidates: vec![
                candidate(1, Some("858.5")),
                candidate(2, Some("100")),
                candidate(3, None),
            ],
            rankings: OpportunityRankings {
                sell_side_gross_profit: ranked([1, 2, 3]),
                immediate_liquidation_gross_profit: vec![],
                sell_side_gross_margin: ranked([2, 1, 3]),
                immediate_liquidation_gross_margin: vec![],
                sell_side_gross_profit_per_manufacturing_hour: ranked([2, 1, 3]),
                immediate_liquidation_gross_profit_per_manufacturing_hour: vec![],
            },
            excluded_costs: vec![],
            warnings: vec![],
            assumptions: vec![],
            exclusions: vec![],
        }
    }

    fn run(value: serde_json::Value) -> serde_json::Value {
        let market = Some("Jita 4-4".to_string());
        let now = "2026-12-31T12:00:00Z".parse().unwrap();
        let answer = opportunities_answer(evaluation(), "Forge".into(), market, &args(value), now);
        serde_json::to_value(answer.unwrap()).unwrap()
    }

    #[test]
    fn products_follow_the_chosen_ranking_without_incomplete_ones() {
        for (rank_by, order) in [
            ("profit", ["Item 1", "Item 2"]),
            ("margin", ["Item 2", "Item 1"]),
            ("profit_per_hour", ["Item 2", "Item 1"]),
        ] {
            let shown = run(json!({"scope": "t1-frigates", "rankBy": rank_by}));
            let products = &shown["data"]["products"];
            assert_eq!(products["total"], 2);
            for (index, name) in order.iter().enumerate() {
                assert_eq!(products["items"][index]["product"], *name, "{rank_by}");
            }
        }
    }

    #[test]
    fn a_product_says_which_of_its_prices_are_old() {
        use iskworks_core::{OpportunityEvidenceState, OpportunityWarning};
        let mut evaluation = evaluation();
        let calculated_at = evaluation.calculated_at;
        let old = |type_id, hours: u64| OpportunityWarning {
            kind: OpportunityWarningKind::StaleMarketEvidence,
            message: String::new(),
            type_ids: vec![type_id],
            details: Some(OpportunityWarningDetails::StaleMarketEvidence {
                // Fetched long ago but confirmed since: the age counts.
                observed_at: calculated_at - Duration::days(60),
                age_seconds: hours * 3600,
                freshness_target_seconds: 3600,
                refresh_state: OpportunityEvidenceState::Stale,
            }),
        };
        let thin = OpportunityWarning {
            kind: OpportunityWarningKind::ThinOutputBook,
            message: String::new(),
            type_ids: vec![2],
            details: None,
        };
        // Its own price and two materials.
        evaluation.candidates[0].warnings = vec![old(1, 5), old(34, 48), old(35, 7)];
        evaluation.candidates[1].warnings = vec![thin];
        // Incomplete, so it isn't listed and doesn't count.
        evaluation.candidates[2].warnings = vec![old(34, 48)];

        let args = args(json!({"scope": "t1-frigates", "rankBy": "profit", "limit": 2}));
        let answer =
            opportunities_answer(evaluation, "Forge".into(), None, &args, calculated_at).unwrap();
        let shown = serde_json::to_value(answer).unwrap();
        let items = &shown["data"]["products"]["items"];
        assert_eq!(
            items[0]["oldPrices"],
            json!({
                "product": true, "materials": 2, "oldestCheckedAt": "2026-12-29T12:00:00Z",
            })
        );
        assert!(items[1]["oldPrices"].is_null());
        let notes = shown["notes"].to_string();
        assert!(notes.contains("They affect 1 of 2 products"), "{notes}");
    }

    #[test]
    fn an_answer_carries_its_assumptions_and_what_is_missing() {
        let shown = run(json!({"scope": "t1-frigates", "rankBy": "profit", "limit": 1}));
        let data = &shown["data"];
        assert_eq!(data["facility"], "Forge");
        assert_eq!(data["market"], "Jita 4-4");
        assert_eq!(data["scope"], "t1-frigates");
        assert_eq!(
            data["products"]["items"],
            json!([{
                "product": "Item 1", "quantity": 1, "cost": "141.50", "sellValue": "1000.00",
                "profit": "858.50", "marginPercent": 85.85, "profitPerHour": "1300.72",
                "immediateSaleProfit": null, "durationSeconds": 50, "sellOrders": null,
                "sellOrderQuantity": null, "evidence": "weak", "oldPrices": null,
            }])
        );
        let notes = shown["notes"].to_string();
        for text in [
            "before sales tax",
            "1 products are left out",
            "2 special-edition",
            "1 items have no prices yet",
            "Prices of 4 items are out of date. They affect 0 of 2 products",
        ] {
            assert!(notes.contains(text), "{text}: {notes}");
        }
    }
}
