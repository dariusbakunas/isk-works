//! The products a player picked, and how a finished plan did on each.

use std::collections::BTreeMap;

use super::super::catalogue::PiCatalogue;
use super::super::chain::expand;
use super::super::rank::{
    CandidatePlanet, OutOfReach, PlannerTarget, Prices, RankScenario, HOURS_PER_MONTH,
};
use super::super::reach::Reach;
use super::{FlowEnd, PiPlan};

/// How much more the worst-served target counts than the sum of them all.
/// Low values drop the dearest target instead of sharing out a shortfall.
pub(super) const EVENNESS: f64 = 10.0;

/// A plan that makes this share of an amount or more meets it: whole
/// factories round what they make.
pub(super) const MET: f64 = 0.995;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetOutcome {
    Met,
    /// The best plan found makes less than wanted.
    Short,
    /// Nothing in range can make it, so the plan leaves it out.
    Unreachable(OutOfReach),
}

/// How the plan does on one of the scenario's targets.
#[derive(Debug, Clone, PartialEq)]
pub struct PlannedTarget {
    pub type_id: i64,
    pub wanted_per_hour: f64,
    /// The scenario named the amount; else it is one factory's output.
    pub explicit: bool,
    /// Sold to the market; what other targets use isn't counted.
    pub made_per_hour: f64,
    /// Its sales less its share of purchases and customs tax.
    pub isk_per_month: f64,
    /// It has no best buy price, so its sales count as nothing.
    pub unpriced: bool,
    pub outcome: TargetOutcome,
}

pub(super) fn outcome(made: f64, wanted: f64) -> TargetOutcome {
    if made >= wanted * MET {
        TargetOutcome::Met
    } else {
        TargetOutcome::Short
    }
}

/// The least to make of a target per hour.
pub(super) fn wanted(catalogue: &PiCatalogue, target: &PlannerTarget) -> f64 {
    target.units_per_hour.unwrap_or_else(|| {
        catalogue
            .recipe(target.type_id)
            .map_or(0.0, |recipe| recipe.output_per_hour())
    })
}

/// How well a plan serves its targets, from the share it makes of each: 1
/// when all are met, 0 when none is made.
pub(super) fn served(shares: &[f64]) -> f64 {
    let count = shares.len().max(1) as f64;
    let least = shares.iter().copied().fold(1.0, f64::min);
    (EVENNESS * count * least + shares.iter().sum::<f64>()) / ((EVENNESS + 1.0) * count)
}

/// Units per hour of each target the plan sells to the market.
pub(super) fn made(plan: &PiPlan, targets: &[PlannerTarget]) -> Vec<f64> {
    targets
        .iter()
        .map(|target| {
            plan.flows
                .iter()
                .filter(|flow| flow.to == FlowEnd::Market && flow.type_id == target.type_id)
                .map(|flow| flow.units_per_hour)
                .sum()
        })
        .collect()
}

/// Why each of the scenario's targets can't be made at all, if so.
pub(super) fn blocked(
    catalogue: &PiCatalogue,
    scenario: &RankScenario,
    planets: &[CandidatePlanet],
    prices: &Prices,
) -> Vec<Option<OutOfReach>> {
    let colonisable = planets
        .iter()
        .filter(|planet| catalogue.can_colonise(planet.type_id))
        .collect::<Vec<_>>();
    let reach = Reach {
        catalogue,
        picked: scenario
            .targets
            .iter()
            .map(|target| target.type_id)
            .collect(),
        resource: &|resource| {
            let mut found = colonisable
                .iter()
                .filter(|planet| {
                    catalogue
                        .resources(planet.type_id)
                        .any(|yielded| yielded == resource)
                })
                .peekable();
            if found.peek().is_none() {
                Some(OutOfReach::MissingResource { type_id: resource })
            } else if found.any(|planet| planet.yields(scenario, resource)) {
                None
            } else {
                Some(OutOfReach::NotScanned { type_id: resource })
            }
        },
        hosts: &|recipe| {
            colonisable
                .iter()
                .any(|planet| catalogue.processor_for(recipe, planet.type_id).is_some())
        },
        buyable: &|input| scenario.buy_intermediates && prices.best_sell.contains_key(&input),
    };
    scenario
        .targets
        .iter()
        .map(|target| reach.blocked(target.type_id))
        .collect()
}

/// How the finished plan did on every target of the scenario. Each target
/// keeps its own sales; what a commodity costs in customs tax and purchases
/// is split by how much of it each target's chain needs.
pub(super) fn results(
    catalogue: &PiCatalogue,
    scenario: &RankScenario,
    prices: &Prices,
    blocked: &[Option<OutOfReach>],
    plan: &PiPlan,
) -> Vec<PlannedTarget> {
    let made = made(plan, &scenario.targets);
    let needs = scenario
        .targets
        .iter()
        .zip(&made)
        .map(|(target, made)| {
            expand(catalogue, target.type_id, *made)
                .map(|chain| chain.per_hour)
                .unwrap_or_default()
        })
        .collect::<Vec<_>>();
    let mut costs: BTreeMap<i64, f64> = BTreeMap::new();
    for flow in &plan.flows {
        let mut cost = flow.tax_per_month;
        if flow.from == FlowEnd::Market {
            let price = prices.best_sell.get(&flow.type_id).copied().unwrap_or(0.0);
            cost += flow.units_per_hour * price * HOURS_PER_MONTH;
        }
        *costs.entry(flow.type_id).or_default() += cost;
    }
    let share = |index: usize, type_id: i64| {
        let need = |needs: &BTreeMap<i64, f64>| needs.get(&type_id).copied().unwrap_or(0.0);
        let total = needs.iter().map(need).sum::<f64>();
        if total > 0.0 {
            need(&needs[index]) / total
        } else {
            1.0 / needs.len() as f64
        }
    };
    scenario
        .targets
        .iter()
        .enumerate()
        .map(|(index, target)| {
            let wanted = wanted(catalogue, target);
            let price = prices.best_buy.get(&target.type_id).copied();
            let cost = costs
                .iter()
                .map(|(type_id, cost)| cost * share(index, *type_id))
                .sum::<f64>();
            PlannedTarget {
                type_id: target.type_id,
                wanted_per_hour: wanted,
                explicit: target.units_per_hour.is_some(),
                made_per_hour: made[index],
                isk_per_month: made[index] * price.unwrap_or(0.0) * HOURS_PER_MONTH - cost,
                unpriced: price.is_none(),
                outcome: match blocked[index] {
                    Some(reason) => TargetOutcome::Unreachable(reason),
                    None => outcome(made[index], wanted),
                },
            }
        })
        .collect()
}
