//! Which planets suit the products a player picked: the best ones for each
//! raw resource, where to put factories, and what to scan first. No prices
//! and no solver, so it answers before anything is scanned.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

use super::catalogue::PiCatalogue;
use super::rank::{customs_rate, CandidatePlanet, OutOfReach, RankScenario};
use super::yields::{resolve_yield, YieldEstimate, HEAD_VALUE_PER_DENSITY_PCT};

/// Planets listed per raw resource, per factory list, and to scan first.
const LISTED: usize = 5;

/// A planet that has a needed raw resource.
#[derive(Debug, Clone, PartialEq)]
pub struct RecommendedPlanet {
    pub planet_id: i64,
    pub estimate: YieldEstimate,
    /// Scanned, and worse than what an unscanned planet is assumed to yield.
    pub below_default: bool,
    /// The other needed resources it has.
    pub also_has: Vec<i64>,
}

/// One needed raw resource and the planets to extract it on, best first.
#[derive(Debug, Clone, PartialEq)]
pub struct ResourcePlanets {
    pub resource_type_id: i64,
    /// The targets that need it.
    pub needed_by: Vec<i64>,
    pub planets: Vec<RecommendedPlanet>,
}

/// A planet for a factory colony.
#[derive(Debug, Clone, PartialEq)]
pub struct RecommendedFactory {
    pub planet_id: i64,
    pub customs_rate: f64,
}

/// A planet worth scanning, and the needed resources that settles.
#[derive(Debug, Clone, PartialEq)]
pub struct ScanPlanet {
    pub planet_id: i64,
    pub resources: Vec<i64>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Recommendations {
    /// In the order the targets' recipes use them.
    pub resources: Vec<ResourcePlanets>,
    /// For P2 and P3; empty when every target is a P1.
    pub factories: Vec<RecommendedFactory>,
    /// For P4; empty when no target is one.
    pub high_tech_factories: Vec<RecommendedFactory>,
    pub scan_first: Vec<ScanPlanet>,
    /// Targets nothing in range can make, and why.
    pub unreachable: Vec<(i64, OutOfReach)>,
}

/// Everything one target is made from, itself included, in recipe order.
fn chain(catalogue: &PiCatalogue, target: i64) -> Vec<i64> {
    fn walk(catalogue: &PiCatalogue, type_id: i64, chain: &mut Vec<i64>) {
        if chain.contains(&type_id) {
            return;
        }
        chain.push(type_id);
        for (input, _) in catalogue
            .recipe(type_id)
            .into_iter()
            .flat_map(|recipe| &recipe.inputs)
        {
            walk(catalogue, *input, chain);
        }
    }
    let mut chain = Vec::new();
    walk(catalogue, target, &mut chain);
    chain
}

/// How good a reading is, best first: at least what an unscanned planet is
/// assumed to yield, not scanned, or worse than that.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Reading {
    Good,
    Unscanned,
    Poor,
}

/// A planet in range that can be colonised, with the needed resources it
/// has, in the order they are needed.
struct Candidate<'a> {
    planet: &'a CandidatePlanet,
    resources: Vec<i64>,
}

impl Candidate<'_> {
    fn estimate(&self, resource: i64, program_hours: f64) -> YieldEstimate {
        resolve_yield(
            self.planet.densities.get(&resource),
            self.planet.band,
            program_hours,
        )
    }

    fn reading(&self, resource: i64, program_hours: f64) -> Reading {
        let assumed = self.planet.band.default_density_pct() * HEAD_VALUE_PER_DENSITY_PCT;
        if !self.planet.scanned(resource) {
            Reading::Unscanned
        } else if self.estimate(resource, program_hours).head_value >= assumed {
            Reading::Good
        } else {
            Reading::Poor
        }
    }
}

/// The best planets for `resource`: good readings by yield, then unscanned
/// planets, then poor readings. Unscanned planets of one security band all
/// have the same estimate, so what else they offer orders them.
fn planets_for(
    resource: i64,
    candidates: &[Candidate<'_>],
    program_hours: f64,
) -> Vec<RecommendedPlanet> {
    let mut found = candidates
        .iter()
        .filter(|candidate| candidate.resources.contains(&resource))
        .map(|candidate| {
            (
                candidate,
                candidate.reading(resource, program_hours),
                candidate.estimate(resource, program_hours),
            )
        })
        .collect::<Vec<_>>();
    found.sort_by(|(a, a_reading, a_yield), (b, b_reading, b_yield)| {
        let offer = |candidate: &Candidate<'_>| {
            (
                candidate.planet.contested,
                Reverse(candidate.resources.len()),
            )
        };
        let within = if *a_reading == Reading::Unscanned {
            offer(a).cmp(&offer(b))
        } else {
            b_yield
                .units_per_hour_per_head
                .total_cmp(&a_yield.units_per_hour_per_head)
        };
        a_reading
            .cmp(b_reading)
            .then(within)
            .then(a.planet.jumps.cmp(&b.planet.jumps))
            .then(a.planet.planet_id.cmp(&b.planet.planet_id))
    });
    found
        .into_iter()
        .take(LISTED)
        .map(|(candidate, reading, estimate)| RecommendedPlanet {
            planet_id: candidate.planet.planet_id,
            estimate,
            below_default: reading == Reading::Poor,
            also_has: candidate
                .resources
                .iter()
                .copied()
                .filter(|other| *other != resource)
                .collect(),
        })
        .collect()
}

/// The cheapest, then nearest planets with a factory for any of `outputs`.
fn factory_planets(
    catalogue: &PiCatalogue,
    scenario: &RankScenario,
    candidates: &[Candidate<'_>],
    outputs: &[i64],
) -> Vec<RecommendedFactory> {
    let mut found = candidates
        .iter()
        .map(|candidate| candidate.planet)
        .filter(|planet| {
            outputs
                .iter()
                .any(|output| hosts(catalogue, planet, *output))
        })
        .map(|planet| (customs_rate(scenario, planet), planet))
        .collect::<Vec<_>>();
    found.sort_by(|(a_rate, a), (b_rate, b)| {
        a_rate
            .total_cmp(b_rate)
            .then(a.jumps.cmp(&b.jumps))
            .then(a.planet_id.cmp(&b.planet_id))
    });
    found
        .into_iter()
        .take(LISTED)
        .map(|(customs_rate, planet)| RecommendedFactory {
            planet_id: planet.planet_id,
            customs_rate,
        })
        .collect()
}

/// The planet type has a factory that makes `output`.
fn hosts(catalogue: &PiCatalogue, planet: &CandidatePlanet, output: i64) -> bool {
    catalogue
        .recipe(output)
        .is_some_and(|recipe| catalogue.processor_for(recipe, planet.type_id).is_some())
}

/// Planets, picked greedily, whose scans settle every resource without a good
/// reading yet: a short list, though not always the shortest.
fn scan_first(needed: &[i64], candidates: &[Candidate<'_>], program_hours: f64) -> Vec<ScanPlanet> {
    let mut unsettled = needed
        .iter()
        .copied()
        .filter(|resource| {
            !candidates.iter().any(|candidate| {
                candidate.resources.contains(resource)
                    && candidate.reading(*resource, program_hours) == Reading::Good
            })
        })
        .collect::<BTreeSet<_>>();
    let mut systems = BTreeSet::new();
    let mut scans = Vec::new();
    while scans.len() < LISTED {
        let best = candidates
            .iter()
            .map(|candidate| {
                let settles = candidate
                    .resources
                    .iter()
                    .copied()
                    .filter(|resource| {
                        unsettled.contains(resource) && !candidate.planet.scanned(*resource)
                    })
                    .collect::<Vec<_>>();
                (candidate.planet, settles)
            })
            .filter(|(_, settles)| !settles.is_empty())
            .min_by_key(|(planet, settles)| {
                (
                    Reverse(settles.len()),
                    planet.contested,
                    !systems.contains(&planet.system_id),
                    planet.jumps,
                    planet.planet_id,
                )
            });
        let Some((planet, resources)) = best else {
            break;
        };
        for resource in &resources {
            unsettled.remove(resource);
        }
        systems.insert(planet.system_id);
        scans.push(ScanPlanet {
            planet_id: planet.planet_id,
            resources,
        });
    }
    scans
}

/// Why nothing in range can make `target`, if so. An input the scenario may
/// buy never stands in the way; whether the market has it isn't known here.
fn unreachable(
    catalogue: &PiCatalogue,
    scenario: &RankScenario,
    target: i64,
    candidates: &[Candidate<'_>],
) -> Option<OutOfReach> {
    let recipe = catalogue.recipe(target)?;
    for (input, _) in &recipe.inputs {
        let raw = catalogue.tier(*input) == Some(0);
        let picked = scenario
            .targets
            .iter()
            .any(|target| target.type_id == *input);
        let reason = if raw {
            let found = candidates
                .iter()
                .any(|candidate| candidate.resources.contains(input));
            (!found).then_some(OutOfReach::MissingResource { type_id: *input })
        } else if scenario.buy_intermediates && !picked {
            None
        } else {
            unreachable(catalogue, scenario, *input, candidates)
        };
        if reason.is_some() {
            return reason;
        }
    }
    // A P1 is refined where its resource is extracted.
    let hosted = recipe.tier < 2
        || candidates
            .iter()
            .any(|candidate| hosts(catalogue, candidate.planet, target));
    (!hosted).then_some(OutOfReach::NoFactoryPlanet)
}

/// The planets in range to use for the scenario's targets.
///
/// Unscanned planets are listed whether or not the scenario estimates them:
/// the lists are there to say where to look.
#[must_use]
pub fn recommend(
    catalogue: &PiCatalogue,
    scenario: &RankScenario,
    planets: &[CandidatePlanet],
) -> Recommendations {
    let program_hours = f64::from(scenario.effort.reset_days.max(1)) * 24.0;
    let chains = scenario
        .targets
        .iter()
        .map(|target| (target.type_id, chain(catalogue, target.type_id)))
        .collect::<Vec<_>>();
    let mut needed: Vec<i64> = Vec::new();
    let mut needed_by: BTreeMap<i64, Vec<i64>> = BTreeMap::new();
    let mut lower = BTreeSet::new();
    let mut high_tech = BTreeSet::new();
    for (target, chain) in &chains {
        for type_id in chain {
            match catalogue.tier(*type_id) {
                Some(0) => {
                    let targets = needed_by.entry(*type_id).or_default();
                    if targets.is_empty() {
                        needed.push(*type_id);
                    }
                    targets.push(*target);
                }
                Some(2 | 3) => {
                    lower.insert(*type_id);
                }
                Some(4) => {
                    high_tech.insert(*type_id);
                }
                _ => {}
            }
        }
    }
    let candidates = planets
        .iter()
        .filter(|planet| catalogue.can_colonise(planet.type_id))
        .map(|planet| {
            let yields = catalogue.resources(planet.type_id).collect::<BTreeSet<_>>();
            Candidate {
                planet,
                resources: needed
                    .iter()
                    .copied()
                    .filter(|resource| yields.contains(resource))
                    .collect(),
            }
        })
        .collect::<Vec<_>>();
    let factories = |outputs: BTreeSet<i64>| {
        let outputs = outputs.into_iter().collect::<Vec<_>>();
        factory_planets(catalogue, scenario, &candidates, &outputs)
    };
    Recommendations {
        factories: factories(lower),
        high_tech_factories: factories(high_tech),
        scan_first: scan_first(&needed, &candidates, program_hours),
        unreachable: chains
            .iter()
            .filter_map(|(target, _)| {
                unreachable(catalogue, scenario, *target, &candidates)
                    .map(|reason| (*target, reason))
            })
            .collect(),
        resources: needed
            .into_iter()
            .map(|resource| ResourcePlanets {
                resource_type_id: resource,
                planets: planets_for(resource, &candidates, program_hours),
                needed_by: needed_by.remove(&resource).unwrap_or_default(),
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests;
