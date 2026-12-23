//! The optimiser: which planets each character colonises, in which role,
//! and how goods move between colonies, for the most ISK/month after customs
//! tax.
//!
//! A mixed-integer program over precomputed colony patterns:
//! - an extraction pattern is one character group's colony on one planet
//!   extracting one raw resource (one or two ECUs) and refining it to P1,
//!   sized for capacity and buffers like the ranking does;
//! - a factory site is a colony on one planet with its CPU and power left
//!   for processors after a launchpad; storage facilities are one more whole
//!   count, pooled across the sites like the factories;
//! - with a systems-per-character limit, a station counts how many of a
//!   group's characters have colonies in one solar system.
//!
//! Characters with the same skills form a group, so the solver never
//! branches on which of two identical characters gets a colony. Factory
//! capacity is pooled across sites and factories are counted in fractions;
//! the plan then deals whole factories out to the chosen sites, checking
//! each colony against its command center with the links a colony template
//! draws, and prices every transfer at its own planet's tax. When the whole
//! factories don't all fit, the plan is solved again with less room.
//!
//! With targets, only they are sold, and the objective adds a reward for the
//! share of each amount made that outweighs any ISK a plan gives up for it.
//! A reward rather than a minimum: amounts beyond reach then give the closest
//! plan instead of an infeasible one, and doing nothing is still worth 0.
//!
//! A factory colony's imports wait on its launchpad alone, so what it brings
//! in between visits is capped at a launchpad load; storage facilities hold
//! output only (see [`super::effort`]).

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::thread;

use good_lp::{default_solver, variable, Expression, ProblemVariables, SolverModel, Variable};

use super::capacity::{ColonyBudget, ColonyLayout};
use super::catalogue::{decimal_f64, PiCatalogue, Recipe};
use super::chain::expand;
use super::effort::{
    buffers, effort, storage_needed, ColonyVisit, Effort, LAUNCHPAD_M3, SKYHOOK_M3,
};
use super::rank::{
    customs_rate, size_extraction, CandidatePlanet, Prices, RankScenario, RankedInput,
    HOURS_PER_MONTH,
};
use super::yields::resolve_yield;

mod bnb;
mod picks;

use bnb::branch_and_bound;
pub use picks::{PlannedTarget, TargetOutcome};

/// Extraction planets kept per raw resource and group, best output first.
const EXTRACTION_CANDIDATES: usize = 5;
/// Factory planets kept per group, lowest tax and nearest first.
const FACTORY_CANDIDATES: usize = 6;
/// ISK/hour charged per colony or storage facility, so the solver leaves idle
/// ones out.
const COLONY_PENALTY: f64 = 1.0;
/// Upper bound on the storage count; CPU and power run out long before it.
const MAX_STORAGE: f64 = 1_000.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColonyRole {
    /// Extracts one raw resource and refines it to P1.
    Extraction,
    /// Builds P2 and above from imports.
    Factory,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlannedColony {
    pub character: usize,
    pub planet_id: i64,
    pub role: ColonyRole,
    pub layout: ColonyLayout,
    /// Raw resources extracted, units per hour each (one or two).
    pub extracts: Vec<(i64, f64)>,
    /// Units per hour by type id, crossing the customs office.
    pub imports: BTreeMap<i64, f64>,
    pub exports: BTreeMap<i64, f64>,
    /// Factories by output type id; fractional when shared.
    pub recipes: BTreeMap<i64, f64>,
    pub tax_per_month: f64,
    /// Share of the command center's CPU and power in use.
    pub cpu_used: f64,
    pub power_used: f64,
    /// m³ held on the planet between logins, and at the skyhook between hauls.
    pub on_planet_m3: f64,
    pub skyhook_m3: f64,
}

/// Where a flow starts or ends: a colony (by index) or the market.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlowEnd {
    Colony(usize),
    Market,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlannedFlow {
    pub from: FlowEnd,
    pub to: FlowEnd,
    pub type_id: i64,
    pub units_per_hour: f64,
    pub tax_per_month: f64,
    /// Between colonies of different characters, so it needs hauling
    /// between them.
    pub cross_character: bool,
}

/// Two or more characters extract the same resource on one planet: real
/// yields drop, since heads on the same hotspot deplete it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SharedHotspot {
    pub planet_id: i64,
    pub resource_type_id: i64,
    pub characters: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PiPlan {
    pub isk_per_month: f64,
    pub sales_per_month: f64,
    pub purchases_per_month: f64,
    pub customs_tax_per_month: f64,
    pub colonies: Vec<PlannedColony>,
    pub flows: Vec<PlannedFlow>,
    pub effort: Effort,
    /// Each (planet, resource) the plan extracts, with its reading's source.
    pub inputs: Vec<RankedInput>,
    pub shared_hotspots: Vec<SharedHotspot>,
    /// Distinct solar systems each scenario character has colonies in.
    pub systems_by_character: Vec<u32>,
    /// The handout had to put a character in more systems than the
    /// scenario's limit allows.
    pub systems_over_limit: bool,
    /// How each of the scenario's targets came out, in its order.
    pub targets: Vec<PlannedTarget>,
    /// The search that found it, which its what-ifs repeat.
    pub(super) attempt: Attempt,
}

impl PiPlan {
    /// Some target isn't met.
    #[must_use]
    pub fn falls_short(&self) -> bool {
        self.targets_met() < self.targets.len()
    }

    pub(super) fn targets_met(&self) -> usize {
        self.targets
            .iter()
            .filter(|target| target.outcome == TargetOutcome::Met)
            .count()
    }

    #[must_use]
    pub fn colonies_used(&self) -> u32 {
        self.colonies.len() as u32
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SolveError {
    #[error("the PI plan solver failed: {0}")]
    Solver(String),
}

/// Characters with the same skill levels, by index into the scenario.
struct Group {
    characters: Vec<usize>,
    colonies_each: u32,
    level: u8,
}

fn groups(scenario: &RankScenario) -> Vec<Group> {
    let mut by_skills: BTreeMap<(u8, u8), Vec<usize>> = BTreeMap::new();
    for (index, character) in scenario.characters.iter().enumerate() {
        by_skills
            .entry((
                character.interplanetary_consolidation.min(5),
                character.command_center_upgrades.min(5),
            ))
            .or_default()
            .push(index);
    }
    by_skills
        .into_iter()
        .map(|((ic, ccu), characters)| Group {
            characters,
            colonies_each: 1 + u32::from(ic),
            level: ccu,
        })
        .collect()
}

/// One raw resource of an extraction pattern and the P1 it refines into.
struct Extracted {
    resource: i64,
    p1: i64,
    /// P1 per hour of one colony.
    rate: f64,
}

struct ExtractionPattern {
    group: usize,
    planet: usize,
    /// One resource (on one or two ECUs) or two (one ECU each).
    outputs: Vec<Extracted>,
    layout: ColonyLayout,
}

impl ExtractionPattern {
    fn total(&self) -> f64 {
        self.outputs.iter().map(|output| output.rate).sum()
    }
}

struct FactorySite {
    group: usize,
    planet: usize,
    budget: ColonyBudget,
    /// CPU and power left after the launchpad.
    room: (f64, f64),
    /// One structure's link, averaged over a full colony: the most any
    /// structure's share of the links comes to.
    link: (f64, f64),
    high_tech: bool,
}

/// The P1 each raw resource refines into.
fn p1_by_resource(catalogue: &PiCatalogue) -> BTreeMap<i64, i64> {
    catalogue
        .recipes()
        .filter(|recipe| recipe.tier == 1)
        .filter_map(|recipe| {
            recipe
                .inputs
                .first()
                .map(|(resource, _)| (*resource, recipe.output_type_id))
        })
        .collect()
}

/// Sizes one colony extracting `spec` (P1, resource) per ECU; `None` when
/// it doesn't fit or its output overflows the skyhook.
fn sized(
    catalogue: &PiCatalogue,
    scenario: &RankScenario,
    planet: &CandidatePlanet,
    spec: &[(i64, i64)],
    level: u8,
    program_hours: f64,
) -> Option<(Vec<Extracted>, ColonyLayout)> {
    let colony = size_extraction(catalogue, scenario, planet, spec, level, program_hours).ok()?;
    let mut outputs: Vec<Extracted> = Vec::new();
    for ((p1, resource), (_, made)) in spec.iter().zip(&colony.output) {
        match outputs.iter_mut().find(|output| output.p1 == *p1) {
            Some(output) => output.rate += made,
            None => outputs.push(Extracted {
                resource: *resource,
                p1: *p1,
                rate: *made,
            }),
        }
    }
    let m3 = outputs
        .iter()
        .map(|output| output.rate * catalogue.volume(output.p1))
        .sum::<f64>();
    let fits = buffers(m3, scenario.effort.login_days(true), scenario.effort).skyhook_fits();
    (fits && outputs.iter().all(|output| output.rate > 0.0)).then_some((outputs, colony.layout))
}

fn extraction_patterns(
    catalogue: &PiCatalogue,
    scenario: &RankScenario,
    planets: &[CandidatePlanet],
    groups: &[Group],
    used: &dyn Fn(i64) -> bool,
) -> Vec<ExtractionPattern> {
    let program_hours = f64::from(scenario.effort.reset_days.max(1)) * 24.0;
    let mut p1s = p1_by_resource(catalogue);
    p1s.retain(|_, p1| used(*p1));
    let mut patterns = Vec::new();
    for (group_index, group) in groups.iter().enumerate() {
        let mut singles: BTreeMap<i64, Vec<ExtractionPattern>> = BTreeMap::new();
        let mut pairs = Vec::new();
        for (planet_index, planet) in planets.iter().enumerate() {
            if !catalogue.can_colonise(planet.type_id) {
                continue;
            }
            let available = catalogue
                .resources(planet.type_id)
                .filter(|resource| planet.yields(scenario, *resource))
                .filter_map(|resource| p1s.get(&resource).map(|p1| (*p1, resource)))
                .collect::<Vec<_>>();
            let pattern = |(outputs, layout): (Vec<Extracted>, ColonyLayout)| ExtractionPattern {
                group: group_index,
                planet: planet_index,
                outputs,
                layout,
            };
            for one in &available {
                // One ECU, or two on the same resource when that fits more.
                let best = [vec![*one], vec![*one, *one]]
                    .iter()
                    .filter_map(|spec| {
                        sized(
                            catalogue,
                            scenario,
                            planet,
                            spec,
                            group.level,
                            program_hours,
                        )
                    })
                    .map(pattern)
                    .max_by(|a, b| a.total().total_cmp(&b.total()));
                if let Some(best) = best {
                    singles.entry(one.1).or_default().push(best);
                }
            }
            for (index, first) in available.iter().enumerate() {
                for second in &available[index + 1..] {
                    if let Some(sized) = sized(
                        catalogue,
                        scenario,
                        planet,
                        &[*first, *second],
                        group.level,
                        program_hours,
                    ) {
                        pairs.push(pattern(sized));
                    }
                }
            }
        }
        // The best planets per resource, and pairs only on planets that are
        // among the best for both of their resources.
        let mut kept: BTreeMap<i64, BTreeSet<usize>> = BTreeMap::new();
        for (resource, mut candidates) in singles {
            candidates.sort_by(|a, b| {
                b.total()
                    .total_cmp(&a.total())
                    .then(planets[a.planet].jumps.cmp(&planets[b.planet].jumps))
                    .then(
                        planets[a.planet]
                            .planet_id
                            .cmp(&planets[b.planet].planet_id),
                    )
            });
            for candidate in candidates.into_iter().take(EXTRACTION_CANDIDATES) {
                kept.entry(resource).or_default().insert(candidate.planet);
                patterns.push(candidate);
            }
        }
        patterns.extend(pairs.into_iter().filter(|pair| {
            pair.outputs.iter().all(|output| {
                kept.get(&output.resource)
                    .is_some_and(|planets| planets.contains(&pair.planet))
            })
        }));
    }
    patterns
}

/// A structure's own CPU and power.
fn pin_load(catalogue: &PiCatalogue, pin_type_id: i64) -> (f64, f64) {
    catalogue.pin(pin_type_id).map_or((0.0, 0.0), |pin| {
        (decimal_f64(pin.cpu_load), decimal_f64(pin.power_load))
    })
}

fn factory_base() -> ColonyLayout {
    ColonyLayout {
        launchpads: 1,
        ..ColonyLayout::default()
    }
}

fn factory_sites(
    catalogue: &PiCatalogue,
    scenario: &RankScenario,
    planets: &[CandidatePlanet],
    groups: &[Group],
    upper: &[&Recipe],
) -> Vec<FactorySite> {
    let base = factory_base();
    let mut sites = Vec::new();
    for (group_index, group) in groups.iter().enumerate() {
        let mut candidates = planets
            .iter()
            .enumerate()
            .filter_map(|(index, planet)| {
                let budget =
                    ColonyBudget::new(catalogue, planet.type_id, planet.radius_m, group.level)?;
                let advanced = upper
                    .iter()
                    .filter(|recipe| recipe.tier < 4)
                    .any(|recipe| catalogue.processor_for(recipe, planet.type_id).is_some());
                if !advanced {
                    return None;
                }
                let (cpu, power) = budget.output();
                let (used_cpu, used_power) = budget.usage(catalogue, &base);
                let room = (cpu - used_cpu, power - used_power);
                // No colony holds more structures than its lightest ones
                // alone would, links aside.
                let lightest = upper
                    .iter()
                    .filter_map(|recipe| catalogue.processor_for(recipe, planet.type_id))
                    .map(|pin| pin_load(catalogue, pin.type_id))
                    .chain(std::iter::once(budget.storage_load()))
                    .fold((f64::INFINITY, f64::INFINITY), |a, b| {
                        (a.0.min(b.0), a.1.min(b.1))
                    });
                let most = (room.0 / lightest.0).min(room.1 / lightest.1);
                let link = budget.link_share(if most.is_finite() { most as u32 } else { 1 });
                let high_tech = upper
                    .iter()
                    .filter(|recipe| recipe.tier == 4)
                    .any(|recipe| catalogue.processor_for(recipe, planet.type_id).is_some());
                Some(FactorySite {
                    group: group_index,
                    planet: index,
                    budget,
                    room,
                    link,
                    high_tech,
                })
            })
            .collect::<Vec<_>>();
        let rate = |site: &FactorySite| customs_rate(scenario, &planets[site.planet]);
        candidates.sort_by(|a, b| {
            rate(a)
                .total_cmp(&rate(b))
                .then(planets[a.planet].jumps.cmp(&planets[b.planet].jumps))
                .then(
                    planets[a.planet]
                        .planet_id
                        .cmp(&planets[b.planet].planet_id),
                )
        });
        // The cheapest sites, plus the cheapest high-tech ones for P4.
        let mut kept = BTreeSet::new();
        for (position, site) in candidates.iter().enumerate() {
            if kept.len() < FACTORY_CANDIDATES {
                kept.insert(position);
            }
            if site.high_tech
                && kept
                    .iter()
                    .filter(|kept_position| candidates[**kept_position].high_tech)
                    .count()
                    < 2
            {
                kept.insert(position);
            }
        }
        sites.extend(
            candidates
                .into_iter()
                .enumerate()
                .filter(|(position, _)| kept.contains(position))
                .map(|(_, site)| site),
        );
    }
    sites
}

/// Per factory of `recipe`: the CPU and power it costs (the dearest across
/// the sites that can run it), or `None` when no site can.
fn recipe_cost(
    catalogue: &PiCatalogue,
    planets: &[CandidatePlanet],
    sites: &[FactorySite],
    recipe: &Recipe,
) -> Option<(f64, f64)> {
    sites
        .iter()
        .filter_map(|site| {
            let pin = catalogue.processor_for(recipe, planets[site.planet].type_id)?;
            let (cpu, power) = pin_load(catalogue, pin.type_id);
            Some((cpu + site.link.0, power + site.link.1))
        })
        .reduce(|a, b| (a.0.max(b.0), a.1.max(b.1)))
}

/// One more storage facility's CPU and power, link included: the dearest
/// across the sites.
fn storage_cost(sites: &[FactorySite]) -> (f64, f64) {
    sites
        .iter()
        .map(|site| {
            let (cpu, power) = site.budget.storage_load();
            (cpu + site.link.0, power + site.link.1)
        })
        .fold((0.0, 0.0), |a, b| (a.0.max(b.0), a.1.max(b.1)))
}

/// m³ per hour through a factory per unit of output per hour: the output
/// plus its inputs.
fn recipe_m3(catalogue: &PiCatalogue, recipe: &Recipe) -> f64 {
    catalogue.volume(recipe.output_type_id)
        + recipe
            .inputs
            .iter()
            .map(|(input, quantity)| quantity / recipe.output_quantity * catalogue.volume(*input))
            .sum::<f64>()
}

/// The colony patterns and recipes a solve chooses between.
struct Model<'a> {
    catalogue: &'a PiCatalogue,
    scenario: &'a RankScenario,
    planets: &'a [CandidatePlanet],
    prices: &'a Prices,
    groups: Vec<Group>,
    patterns: Vec<ExtractionPattern>,
    sites: Vec<FactorySite>,
    /// With a systems-per-character limit: each (group, system) the group can
    /// colonise, counting how many of its characters are stationed there.
    stations: Vec<(usize, i64)>,
    upper: Vec<&'a Recipe>,
    costs: BTreeMap<i64, (f64, f64)>,
    storage_cost: (f64, f64),
    traded: BTreeSet<i64>,
    /// The products to make and the least to sell of each per hour. Empty
    /// plans the best mix.
    targets: Vec<(i64, f64)>,
    /// ISK per hour for meeting every target; 0 leaves them out.
    reward: f64,
    /// Off, plans only for the targets, whatever they cost.
    counts_isk: bool,
    /// Share of the factory colonies' room the search may fill.
    room: f64,
}

/// One LP relaxation: whole counts (patterns, sites, stations, then factory
/// storage facilities) and flows.
#[derive(Clone)]
struct Relaxed {
    objective: f64,
    counts: Vec<f64>,
    extracted: Vec<Vec<f64>>,
    made: BTreeMap<i64, f64>,
    sold: BTreeMap<i64, f64>,
    bought: BTreeMap<i64, f64>,
}

/// Where each value sits among a relaxation's solver variables, which are
/// numbered in the order they were added.
struct Handles {
    vars: Vec<microlp::Variable>,
    /// The whole counts come first.
    counts: usize,
    extracted: Vec<Vec<usize>>,
    made: BTreeMap<i64, usize>,
    sold: BTreeMap<i64, usize>,
    bought: BTreeMap<i64, usize>,
}

/// One more bound on a whole count.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Bound {
    AtMost(f64),
    AtLeast(f64),
}

/// A solved LP relaxation, kept with its solver so a branch restarts from
/// this basis instead of building and solving its own LP.
struct Relaxation {
    solution: microlp::Solution,
    handles: Rc<Handles>,
}

impl Relaxation {
    /// This relaxation with whole count `index` held to `bound`; `None` when
    /// that leaves nothing feasible.
    fn branch(&self, index: usize, bound: Bound) -> Option<Self> {
        let (comparison, value) = match bound {
            Bound::AtMost(value) => (microlp::ComparisonOp::Le, value),
            Bound::AtLeast(value) => (microlp::ComparisonOp::Ge, value),
        };
        let solution = self
            .solution
            .clone()
            .add_constraint([(self.handles.vars[index], 1.0)], comparison, value)
            .ok()?;
        Some(Self {
            solution,
            handles: Rc::clone(&self.handles),
        })
    }
}

impl<'a> Model<'a> {
    fn new(
        catalogue: &'a PiCatalogue,
        scenario: &'a RankScenario,
        planets: &'a [CandidatePlanet],
        prices: &'a Prices,
    ) -> Self {
        let groups = groups(scenario);
        let targets = scenario
            .targets
            .iter()
            .map(|target| (target.type_id, picks::wanted(catalogue, target)))
            .collect::<Vec<_>>();
        // Only the targets are sold, so nothing outside their chains has a
        // use.
        let chains = targets
            .iter()
            .filter_map(|(target, wanted)| expand(catalogue, *target, *wanted))
            .flat_map(|chain| chain.per_hour.into_keys())
            .collect::<BTreeSet<_>>();
        let used = |type_id: i64| targets.is_empty() || chains.contains(&type_id);
        let upper = catalogue
            .recipes()
            .filter(|recipe| recipe.tier >= 2 && used(recipe.output_type_id))
            .collect::<Vec<_>>();
        let patterns = extraction_patterns(catalogue, scenario, planets, &groups, &used);
        let sites = factory_sites(catalogue, scenario, planets, &groups, &upper);
        let costs: BTreeMap<i64, (f64, f64)> = upper
            .iter()
            .filter_map(|recipe| {
                recipe_cost(catalogue, planets, &sites, recipe)
                    .map(|cost| (recipe.output_type_id, cost))
            })
            .collect();
        let upper = upper
            .into_iter()
            .filter(|recipe| costs.contains_key(&recipe.output_type_id))
            .collect::<Vec<_>>();
        let traded = catalogue
            .recipes()
            .map(|recipe| recipe.output_type_id)
            .filter(|type_id| used(*type_id))
            .collect::<BTreeSet<_>>();
        let storage_cost = storage_cost(&sites);
        let stations = if scenario.max_systems_per_character.is_some() {
            patterns
                .iter()
                .map(|pattern| (pattern.group, pattern.planet))
                .chain(sites.iter().map(|site| (site.group, site.planet)))
                .map(|(group, planet)| (group, planets[planet].system_id))
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect()
        } else {
            Vec::new()
        };
        Self {
            catalogue,
            scenario,
            planets,
            prices,
            groups,
            patterns,
            sites,
            stations,
            upper,
            costs,
            storage_cost,
            traded,
            targets,
            reward: 0.0,
            counts_isk: true,
            room: 1.0,
        }
    }

    /// Each whole count's bounds before branching: colonies and stationed
    /// characters from none up to the group's size, and the storage
    /// facilities.
    fn bounds(&self) -> Vec<(f64, f64)> {
        self.patterns
            .iter()
            .map(|pattern| pattern.group)
            .chain(self.sites.iter().map(|site| site.group))
            .chain(self.stations.iter().map(|(group, _)| *group))
            .map(|group| (0.0, self.groups[group].characters.len() as f64))
            .chain(std::iter::once((0.0, MAX_STORAGE)))
            .collect()
    }

    /// The LP relaxation with colony counts held to `bounds`; `None` when
    /// infeasible.
    fn relax(&self, bounds: &[(f64, f64)]) -> Option<Relaxed> {
        self.relaxation(bounds)
            .map(|relaxation| self.read(&relaxation))
    }

    /// A relaxation's counts and flows.
    fn read(&self, relaxation: &Relaxation) -> Relaxed {
        let Relaxation { solution, handles } = relaxation;
        let value = |index: usize| solution.var_value(handles.vars[index]).max(0.0);
        let rates = |vars: &BTreeMap<i64, usize>| {
            vars.iter()
                .map(|(type_id, index)| (*type_id, value(*index)))
                .filter(|(_, rate)| *rate > 1e-6)
                .collect::<BTreeMap<_, _>>()
        };
        let counts: Vec<f64> = (0..handles.counts).map(value).collect();
        let sold = rates(&handles.sold);
        let bought = rates(&handles.bought);
        let made = rates(&handles.made);
        let extracted: Vec<Vec<f64>> = handles
            .extracted
            .iter()
            .map(|indices| indices.iter().map(|index| value(*index)).collect())
            .collect();
        Relaxed {
            objective: self.objective(&counts, &extracted, &made, &sold, &bought),
            counts,
            extracted,
            made,
            sold,
            bought,
        }
    }

    /// Builds and solves the LP relaxation with colony counts held to
    /// `bounds`; `None` when infeasible.
    fn relaxation(&self, bounds: &[(f64, f64)]) -> Option<Relaxation> {
        self.relaxation_within(bounds, &BTreeMap::new(), 1.0)
    }

    /// The whole plan at `counts` again with only `share` of the factory
    /// colonies' CPU and power to fill.
    fn shrunk(&self, counts: &[f64], share: f64) -> Option<Relaxed> {
        self.relaxation_within(&fixed(counts), &BTreeMap::new(), share)
            .map(|relaxation| self.read(&relaxation))
    }

    /// The whole plan at `counts` again, making no more of each recipe per
    /// hour than `caps` (a recipe without a cap is not made).
    fn capped(&self, counts: &[f64], caps: &BTreeMap<i64, f64>) -> Option<Relaxed> {
        let caps = self
            .upper
            .iter()
            .map(|recipe| {
                let cap = caps.get(&recipe.output_type_id).copied().unwrap_or(0.0);
                (recipe.output_type_id, cap)
            })
            .collect();
        self.relaxation_within(&fixed(counts), &caps, 1.0)
            .map(|relaxation| self.read(&relaxation))
    }

    /// [`Self::relaxation`] with the recipes in `caps` held to at most that
    /// many units per hour, and `share` of the factory sites' room.
    fn relaxation_within(
        &self,
        bounds: &[(f64, f64)],
        caps: &BTreeMap<i64, f64>,
        share: f64,
    ) -> Option<Relaxation> {
        let Self {
            catalogue,
            scenario,
            planets,
            prices,
            groups,
            patterns,
            sites,
            stations,
            upper,
            costs,
            storage_cost,
            traded,
            targets,
            reward,
            counts_isk,
            room: allowed,
        } = self;
        let share = share * allowed;
        let mut vars = ProblemVariables::new();
        let mut bound = bounds.iter();
        let mut count_var = |vars: &mut ProblemVariables| {
            let (low, high) = bound.next().copied().unwrap_or((0.0, 0.0));
            vars.add(variable().min(low).max(high))
        };
        let x: Vec<Variable> = patterns.iter().map(|_| count_var(&mut vars)).collect();
        let y: Vec<Variable> = sites.iter().map(|_| count_var(&mut vars)).collect();
        let z: Vec<Variable> = stations.iter().map(|_| count_var(&mut vars)).collect();
        let stationed: BTreeMap<(usize, i64), Variable> =
            stations.iter().copied().zip(z.iter().copied()).collect();
        let storage = count_var(&mut vars);
        let extracted: Vec<Vec<Variable>> = patterns
            .iter()
            .map(|pattern| {
                pattern
                    .outputs
                    .iter()
                    .map(|_| vars.add(variable().min(0)))
                    .collect()
            })
            .collect();
        let made: BTreeMap<i64, Variable> = upper
            .iter()
            .map(|recipe| (recipe.output_type_id, vars.add(variable().min(0))))
            .collect();
        let sold: BTreeMap<i64, Variable> = traded
            .iter()
            .filter(|type_id| prices.best_buy.contains_key(type_id))
            .map(|type_id| (*type_id, vars.add(variable().min(0))))
            .collect();
        let bought: BTreeMap<i64, Variable> = if scenario.buy_intermediates {
            traded
                .iter()
                .filter(|type_id| catalogue.tier(**type_id).is_some_and(|tier| tier <= 3))
                .filter(|type_id| prices.best_sell.contains_key(type_id))
                .filter(|type_id| !targets.iter().any(|(target, _)| target == *type_id))
                .map(|type_id| (*type_id, vars.add(variable().min(0))))
                .collect()
        } else {
            BTreeMap::new()
        };
        // The share of each target made, and the smallest of them.
        let shares: Vec<Variable> = targets
            .iter()
            .map(|_| vars.add(variable().min(0).max(1)))
            .collect();
        let least = vars.add(variable().min(0).max(1));
        // The solver numbers variables in the order added above: the whole
        // counts, then each group of flows.
        let counts = x.len() + y.len() + z.len() + 1;
        let mut next = counts;
        let mut number = |len: usize| {
            let indices = next..next + len;
            next += len;
            indices
        };
        let extracted_at: Vec<Vec<usize>> = extracted
            .iter()
            .map(|vars| number(vars.len()).collect())
            .collect();
        let made_at: BTreeMap<i64, usize> = made.keys().copied().zip(number(made.len())).collect();
        let sold_at: BTreeMap<i64, usize> = sold.keys().copied().zip(number(sold.len())).collect();
        let bought_at: BTreeMap<i64, usize> =
            bought.keys().copied().zip(number(bought.len())).collect();
        // Objective, per hour, with factory-side tax at the default rate; the
        // plan reprices every transfer at its own planet afterwards.
        let default_rate = scenario.default_customs_rate;
        let mut objective = Expression::from(0.0);
        for (type_id, var) in &sold {
            let mut value = prices.best_buy[type_id];
            if catalogue.tier(*type_id).is_some_and(|tier| tier >= 2) {
                value -= catalogue.export_tax(*type_id, default_rate);
            }
            objective += value * *var;
        }
        for (type_id, var) in &bought {
            objective -=
                (prices.best_sell[type_id] + catalogue.import_tax(*type_id, default_rate)) * *var;
        }
        for (pattern, vars) in patterns.iter().zip(&extracted) {
            let rate = customs_rate(scenario, &planets[pattern.planet]);
            for (output, var) in pattern.outputs.iter().zip(vars) {
                objective -= catalogue.export_tax(output.p1, rate) * *var;
            }
        }
        for recipe in upper.iter() {
            let per_unit_tax = recipe
                .inputs
                .iter()
                .filter(|(input, _)| catalogue.tier(*input) == Some(1))
                .map(|(input, quantity)| {
                    quantity / recipe.output_quantity * catalogue.import_tax(*input, default_rate)
                })
                .sum::<f64>();
            objective -= per_unit_tax * made[&recipe.output_type_id];
        }
        if !counts_isk {
            objective = Expression::from(0.0);
        }
        if *reward > 0.0 {
            // As `picks::served` scores a finished plan.
            let count = targets.len() as f64;
            let each = reward / ((picks::EVENNESS + 1.0) * count);
            objective += each * picks::EVENNESS * count * least;
            for share in &shares {
                objective += each * *share;
            }
        }
        // Stationed characters cost like colonies, so none sit idle.
        for var in x
            .iter()
            .chain(&y)
            .chain(&z)
            .chain(std::iter::once(&storage))
        {
            objective -= COLONY_PENALTY * *var;
        }

        let mut problem = vars.maximise(objective).using(default_solver);

        for ((type_id, wanted), made) in targets.iter().zip(&shares) {
            problem = problem.with((*wanted * *made - sold[type_id]).leq(0.0));
            problem = problem.with((least - *made).leq(0.0));
        }
        for (type_id, cap) in caps {
            if let Some(var) = made.get(type_id) {
                problem = problem.with(Expression::from(*var).leq(*cap));
            }
        }
        // Extraction up to the colonies' output.
        for ((pattern, count), vars) in patterns.iter().zip(&x).zip(&extracted) {
            for (output, var) in pattern.outputs.iter().zip(vars) {
                problem = problem.with((Expression::from(*var) - output.rate * *count).leq(0.0));
            }
        }
        // Colonies per group, one per character per planet, and the cap. With
        // a systems limit, a planet's colonies need that many characters
        // stationed in its system, a system's colonies fit their stationed
        // characters, and each character is stationed in at most the limit.
        for (group_index, group) in groups.iter().enumerate() {
            let mut total = Expression::from(0.0);
            let mut per_planet: BTreeMap<usize, Expression> = BTreeMap::new();
            for (pattern, var) in patterns.iter().zip(&x) {
                if pattern.group == group_index {
                    total += *var;
                    *per_planet.entry(pattern.planet).or_default() += *var;
                }
            }
            for (site, var) in sites.iter().zip(&y) {
                if site.group == group_index {
                    total += *var;
                    *per_planet.entry(site.planet).or_default() += *var;
                }
            }
            let characters = group.characters.len() as f64;
            let each = f64::from(group.colonies_each);
            problem = problem.with(total.leq(characters * each));
            let Some(limit) = scenario.max_systems_per_character else {
                for expression in per_planet.into_values() {
                    problem = problem.with(expression.leq(characters));
                }
                continue;
            };
            let mut per_system: BTreeMap<i64, Expression> = BTreeMap::new();
            for (planet, expression) in per_planet {
                let system = planets[planet].system_id;
                let station = stationed[&(group_index, system)];
                *per_system.entry(system).or_default() += expression.clone();
                problem = problem.with((expression - station).leq(0.0));
            }
            for (system, expression) in per_system {
                let station = stationed[&(group_index, system)];
                problem = problem.with((expression - each * station).leq(0.0));
            }
            let stations = stationed
                .range((group_index, i64::MIN)..=(group_index, i64::MAX))
                .fold(Expression::from(0.0), |sum, (_, var)| sum + *var);
            problem = problem.with(stations.leq(f64::from(limit) * characters));
        }
        // One character per hotspot: a planet's resource is extracted by at
        // most one colony, whichever group holds it.
        if scenario.exclusive_hotspots {
            let mut per_hotspot: BTreeMap<(usize, i64), Expression> = BTreeMap::new();
            for (pattern, var) in patterns.iter().zip(&x) {
                let resources = pattern
                    .outputs
                    .iter()
                    .map(|output| output.resource)
                    .collect::<BTreeSet<_>>();
                for resource in resources {
                    *per_hotspot.entry((pattern.planet, resource)).or_default() += *var;
                }
            }
            for expression in per_hotspot.into_values() {
                problem = problem.with(expression.leq(1.0));
            }
        }
        if let Some(cap) = scenario.max_colonies {
            let total = x
                .iter()
                .chain(&y)
                .fold(Expression::from(0.0), |sum, var| sum + *var);
            problem = problem.with(total.leq(f64::from(cap)));
        }
        // Recipe balance for every traded commodity.
        for type_id in traded.iter() {
            let mut balance = Expression::from(0.0);
            for (pattern, vars) in patterns.iter().zip(&extracted) {
                for (output, var) in pattern.outputs.iter().zip(vars) {
                    if output.p1 == *type_id {
                        balance += *var;
                    }
                }
            }
            if let Some(var) = made.get(type_id) {
                balance += *var;
            }
            if let Some(var) = bought.get(type_id) {
                balance += *var;
            }
            for recipe in upper.iter() {
                if let Some((_, quantity)) =
                    recipe.inputs.iter().find(|(input, _)| input == type_id)
                {
                    balance -= quantity / recipe.output_quantity * made[&recipe.output_type_id];
                }
            }
            if let Some(var) = sold.get(type_id) {
                balance -= *var;
            }
            problem = problem.with(balance.eq(0.0));
        }
        // Factory capacity: all upper recipes on every site, P4 on high-tech ones.
        for (pool_high_tech, axis) in [(false, 0), (false, 1), (true, 0), (true, 1)] {
            let mut used = Expression::from(0.0);
            for recipe in upper.iter() {
                if pool_high_tech && recipe.tier < 4 {
                    continue;
                }
                let cost = costs[&recipe.output_type_id];
                let per_factory = if axis == 0 { cost.0 } else { cost.1 };
                used += per_factory / recipe.output_per_hour() * made[&recipe.output_type_id];
            }
            let mut room = Expression::from(0.0);
            for (site, var) in sites.iter().zip(&y) {
                if pool_high_tech && !site.high_tech {
                    continue;
                }
                room += share * (if axis == 0 { site.room.0 } else { site.room.1 }) * *var;
            }
            // Storage is paid from the general pool; P4 only needs its own sites.
            if !pool_high_tech {
                used += (if axis == 0 {
                    storage_cost.0
                } else {
                    storage_cost.1
                }) * storage;
            }
            problem = problem.with((used - room).leq(0.0));
        }
        // Factory buffers: the launchpad and storage between logins, the skyhook
        // between hauls. Imports wait on the launchpads alone: the P1 the
        // recipes use and whatever is bought, taking every intermediate made
        // here as used where it is made. The placement checks each colony.
        let held = buffers(1.0, scenario.effort.login_days(false), scenario.effort);
        let mut through = Expression::from(0.0);
        for recipe in upper.iter() {
            through += recipe_m3(catalogue, recipe) * made[&recipe.output_type_id];
        }
        let factories = y.iter().fold(Expression::from(0.0), |sum, var| sum + *var);
        problem = problem.with(
            (held.on_planet_m3 * through.clone()
                - LAUNCHPAD_M3 * factories.clone()
                - LAUNCHPAD_M3 * storage)
                .leq(0.0),
        );
        let mut inward = Expression::from(0.0);
        for recipe in upper.iter() {
            let p1_m3 = recipe
                .inputs
                .iter()
                .filter(|(input, _)| catalogue.tier(*input) == Some(1))
                .map(|(input, quantity)| {
                    quantity / recipe.output_quantity * catalogue.volume(*input)
                })
                .sum::<f64>();
            inward += p1_m3 * made[&recipe.output_type_id];
        }
        for (type_id, var) in &bought {
            if catalogue.tier(*type_id) != Some(1) {
                inward += catalogue.volume(*type_id) * *var;
            }
        }
        problem = problem
            .with((held.on_planet_m3 * inward - share * LAUNCHPAD_M3 * factories.clone()).leq(0.0));
        if held.skyhook_m3 > 0.0 {
            problem = problem.with((held.skyhook_m3 * through - SKYHOOK_M3 * factories).leq(0.0));
        }

        let solution = problem.solve().ok()?.into_inner();
        let vars: Vec<microlp::Variable> = solution.iter().map(|(var, _)| var).collect();
        Some(Relaxation {
            solution,
            handles: Rc::new(Handles {
                vars,
                counts,
                extracted: extracted_at,
                made: made_at,
                sold: sold_at,
                bought: bought_at,
            }),
        })
    }

    /// ISK per hour the reward adds to a plan that sells this much.
    fn reward_for(&self, sold: &BTreeMap<i64, f64>) -> f64 {
        if self.targets.is_empty() {
            return 0.0;
        }
        let shares = self
            .targets
            .iter()
            .map(|(type_id, wanted)| (sold.get(type_id).copied().unwrap_or(0.0) / wanted).min(1.0))
            .collect::<Vec<_>>();
        self.reward * picks::served(&shares)
    }

    /// Planning for the targets alone, nothing beats selling this much.
    fn is_done(&self, sold: &BTreeMap<i64, f64>) -> bool {
        !self.counts_isk && self.reward_for(sold) >= self.reward * (1.0 - 1e-9)
    }

    /// A reward no plan gives up for ISK: twice what the characters could
    /// earn without it plus what the targets cost to make, for every point
    /// `picks::served` divides by.
    fn sized_reward(&self) -> f64 {
        let earned = self
            .relax(&self.bounds())
            .map_or(0.0, |relaxed| relaxed.objective.max(0.0));
        let rate = self.scenario.default_customs_rate;
        let cost = self
            .targets
            .iter()
            .filter_map(|(target, wanted)| expand(self.catalogue, *target, *wanted))
            .flat_map(|chain| {
                let product = chain.product;
                chain
                    .per_hour
                    .into_iter()
                    .map(move |(type_id, units)| (type_id, units, type_id == product))
            })
            .filter(|(type_id, _, _)| self.catalogue.tier(*type_id) != Some(0))
            .map(|(type_id, units, is_target)| {
                let mut each = self.catalogue.export_tax(type_id, rate);
                if !is_target {
                    each += self.catalogue.import_tax(type_id, rate);
                    if self.scenario.buy_intermediates {
                        each += self.prices.best_sell.get(&type_id).copied().unwrap_or(0.0);
                    }
                }
                each * units
            })
            .sum::<f64>();
        let points = (picks::EVENNESS + 1.0) * self.targets.len() as f64;
        2.0 * (earned + cost).max(1.0) * points
    }

    /// The best plan for the targets, looked for as `attempt` says.
    fn search_targets(&mut self, attempt: Attempt) -> Result<Relaxed, SolveError> {
        self.reward = self.sized_reward();
        self.room = attempt.room;
        let mut best = if attempt.targets_first {
            // Plan for the targets alone, then look for one that earns more.
            self.counts_isk = false;
            let mut start = branch_and_bound(self)?;
            self.counts_isk = true;
            start.objective = self.objective(
                &start.counts,
                &start.extracted,
                &start.made,
                &start.sold,
                &start.bought,
            );
            bnb::search(self, self.bounds(), Some(start))?
        } else {
            branch_and_bound(self)?
        };
        self.room = 1.0;
        if attempt.room < 1.0 && best.objective > 0.0 {
            // The colonies are chosen; let them fill the room held back.
            if let Some(filled) = self.shrunk(&best.counts, 1.0) {
                best = filled;
            }
        }
        Ok(best)
    }

    /// The objective at these values, recomputed so it doesn't depend on the
    /// solver's own rounding.
    fn objective(
        &self,
        counts: &[f64],
        extracted: &[Vec<f64>],
        made: &BTreeMap<i64, f64>,
        sold: &BTreeMap<i64, f64>,
        bought: &BTreeMap<i64, f64>,
    ) -> f64 {
        let catalogue = self.catalogue;
        let rate = self.scenario.default_customs_rate;
        let mut total = 0.0;
        for (type_id, units) in sold {
            let mut value = self.prices.best_buy[type_id];
            if catalogue.tier(*type_id).is_some_and(|tier| tier >= 2) {
                value -= catalogue.export_tax(*type_id, rate);
            }
            total += value * units;
        }
        for (type_id, units) in bought {
            total -=
                (self.prices.best_sell[type_id] + catalogue.import_tax(*type_id, rate)) * units;
        }
        for (pattern, units) in self.patterns.iter().zip(extracted) {
            let planet_rate = customs_rate(self.scenario, &self.planets[pattern.planet]);
            for (output, made) in pattern.outputs.iter().zip(units) {
                total -= catalogue.export_tax(output.p1, planet_rate) * made;
            }
        }
        for recipe in &self.upper {
            let Some(units) = made.get(&recipe.output_type_id) else {
                continue;
            };
            let per_unit_tax = recipe
                .inputs
                .iter()
                .filter(|(input, _)| catalogue.tier(*input) == Some(1))
                .map(|(input, quantity)| {
                    quantity / recipe.output_quantity * catalogue.import_tax(*input, rate)
                })
                .sum::<f64>();
            total -= per_unit_tax * units;
        }
        let isk = if self.counts_isk { total } else { 0.0 };
        isk + self.reward_for(sold) - COLONY_PENALTY * counts.iter().sum::<f64>()
    }
}

/// Bounds holding every whole count to its value in `counts`.
fn fixed(counts: &[f64]) -> Vec<(f64, f64)> {
    counts
        .iter()
        .map(|count| (count.round(), count.round()))
        .collect()
}

/// How much of the factory colonies' room is given up per step while
/// looking for a plan whose whole factories fit, and the most steps taken.
const SHRINK_STEP: f64 = 0.015;
const SHRINK_STEPS: u32 = 16;
/// How many times a plan capped to the factories that fit is dealt again
/// before it gives up on factories.
const CAP_STEPS: u32 = 8;

/// A plan this far below what the relaxation promised is checked against
/// the plan that buys nothing.
const BUYING_SHORTFALL: f64 = 0.9;

/// One way to look for a plan with targets.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Attempt {
    /// Share of the factory colonies' room the search may fill; what is held
    /// back makes up for rounding to whole factories.
    room: f64,
    /// Start from the best plan for the targets alone.
    targets_first: bool,
}

impl Attempt {
    pub(super) const FIRST: Self = Self {
        room: 1.0,
        targets_first: false,
    };

    const fn targets_first(room: f64) -> Self {
        Self {
            room,
            targets_first: true,
        }
    }
}

/// The search stops at a node limit and can miss a plan that meets every
/// target, and rounding many recipes to whole factories can take more room
/// than the relaxation counts on. How much varies with the targets, so a plan
/// that falls short is looked for again with each of these.
const RETRIES: [Attempt; 6] = [
    Attempt::targets_first(1.0),
    Attempt::targets_first(0.9),
    Attempt::targets_first(0.85),
    Attempt::targets_first(0.8),
    Attempt::targets_first(0.7),
    Attempt::targets_first(0.6),
];
/// Close enough to the most the relaxation can make of the targets to stop
/// looking.
const NEAR_REACH: f64 = 0.97;

/// Solves the scenario. Without targets, a plan with no colonies means
/// nothing pays; with them, that none can be made.
///
/// The relaxation pools the factory colonies, so it counts no customs tax on
/// what one colony makes for another. Bought goods worked up on thin margins
/// can then plan for more than they earn; when such a plan falls well short
/// of its promise, the scenario is solved again buying nothing, and the
/// better plan wins.
pub fn solve(
    catalogue: &PiCatalogue,
    scenario: &RankScenario,
    planets: &[CandidatePlanet],
    prices: &Prices,
) -> Result<PiPlan, SolveError> {
    if !scenario.targets.is_empty() {
        return solve_targets(
            catalogue,
            scenario,
            planets,
            prices,
            Attempt::FIRST,
            &RETRIES,
        );
    }
    let Solved { plan, promised, .. } =
        solve_once(catalogue, scenario, planets, prices, Attempt::FIRST)?;
    if !scenario.buy_intermediates || plan.isk_per_month >= promised * BUYING_SHORTFALL {
        return Ok(plan);
    }
    let frugal = RankScenario {
        buy_intermediates: false,
        ..scenario.clone()
    };
    let unbought = solve_once(catalogue, &frugal, planets, prices, Attempt::FIRST)?.plan;
    Ok(if unbought.isk_per_month > plan.isk_per_month {
        unbought
    } else {
        plan
    })
}

/// [`solve`] looking for its targets the way `plan` was found, so the two
/// compare.
pub(super) fn solve_like(
    plan: &PiPlan,
    catalogue: &PiCatalogue,
    scenario: &RankScenario,
    planets: &[CandidatePlanet],
    prices: &Prices,
) -> Result<PiPlan, SolveError> {
    if scenario.targets.is_empty() {
        solve(catalogue, scenario, planets, prices)
    } else {
        solve_targets(catalogue, scenario, planets, prices, plan.attempt, &[])
    }
}

/// Plans the targets that can be made as `first` says. When that makes much
/// less of them than there is to make, also tries `retries`, side by side,
/// and keeps the best finished plan.
fn solve_targets(
    catalogue: &PiCatalogue,
    scenario: &RankScenario,
    planets: &[CandidatePlanet],
    prices: &Prices,
    first: Attempt,
    retries: &[Attempt],
) -> Result<PiPlan, SolveError> {
    let blocked = picks::blocked(catalogue, scenario, planets, prices);
    let within_reach = &RankScenario {
        targets: scenario
            .targets
            .iter()
            .zip(&blocked)
            .filter(|(_, blocked)| blocked.is_none())
            .map(|(target, _)| *target)
            .collect(),
        ..scenario.clone()
    };
    let shares = |plan: &PiPlan| {
        picks::made(plan, &within_reach.targets)
            .into_iter()
            .zip(&within_reach.targets)
            .map(|(made, target)| (made / picks::wanted(catalogue, target)).min(1.0))
            .collect::<Vec<_>>()
    };
    let best = if within_reach.targets.is_empty() {
        None
    } else {
        let Solved { plan, reward, .. } =
            solve_once(catalogue, within_reach, planets, prices, first)?;
        let made = shares(&plan);
        let enough = retries.is_empty()
            || made.iter().all(|share| *share >= picks::MET)
            || picks::served(&made)
                >= NEAR_REACH * most_served(catalogue, within_reach, planets, prices);
        let retries = if enough { &[] } else { retries };
        let again = thread::scope(|scope| {
            let handles = retries
                .iter()
                .map(|attempt| {
                    scope.spawn(|| solve_once(catalogue, within_reach, planets, prices, *attempt))
                })
                .collect::<Vec<_>>();
            handles
                .into_iter()
                .filter_map(|handle| handle.join().ok()?.ok())
                .map(|solved| solved.plan)
                .collect::<Vec<_>>()
        });
        let value = |plan: &PiPlan| {
            plan.isk_per_month / HOURS_PER_MONTH + reward * picks::served(&shares(plan))
        };
        // The earliest of equals, so the same scenario gives the same plan.
        Some(again.into_iter().fold(plan, |best, plan| {
            if value(&plan) > value(&best) {
                plan
            } else {
                best
            }
        }))
    };
    let mut plan = best.unwrap_or_else(|| {
        build_plan(
            catalogue,
            scenario,
            planets,
            prices,
            &groups(scenario),
            PlanValues::default(),
        )
    });
    plan.targets = picks::results(catalogue, scenario, prices, &blocked, &plan);
    Ok(plan)
}

/// The most [`picks::served`] can come to with fractional colonies.
fn most_served(
    catalogue: &PiCatalogue,
    scenario: &RankScenario,
    planets: &[CandidatePlanet],
    prices: &Prices,
) -> f64 {
    let prices = prices.for_targets(&scenario.targets);
    let mut model = Model::new(catalogue, scenario, planets, &prices);
    model.reward = model.sized_reward();
    model.counts_isk = false;
    model.relax(&model.bounds()).map_or(1.0, |relaxed| {
        model.reward_for(&relaxed.sold) / model.reward
    })
}

struct Solved {
    plan: PiPlan,
    /// ISK/month the relaxation promised, without the reward.
    promised: f64,
    reward: f64,
}

/// One solve.
fn solve_once(
    catalogue: &PiCatalogue,
    scenario: &RankScenario,
    planets: &[CandidatePlanet],
    prices: &Prices,
    attempt: Attempt,
) -> Result<Solved, SolveError> {
    let targeted;
    let prices = if scenario.targets.is_empty() {
        prices
    } else {
        targeted = prices.for_targets(&scenario.targets);
        &targeted
    };
    let mut model = Model::new(catalogue, scenario, planets, prices);
    let best = if model.targets.is_empty() {
        branch_and_bound(&model)?
    } else {
        model.search_targets(attempt)?
    };
    let model = model;
    let reward = model.reward;
    if best.objective <= 0.0 {
        let plan = build_plan(
            catalogue,
            scenario,
            planets,
            prices,
            &model.groups,
            PlanValues::default(),
        );
        return Ok(Solved {
            plan,
            promised: 0.0,
            reward,
        });
    }
    let promised = (best.objective - model.reward_for(&best.sold)) * HOURS_PER_MONTH;
    let count = |value: f64| value.round() as u32;
    let factories = |counts: &[f64]| {
        model
            .sites
            .iter()
            .zip(&counts[model.patterns.len()..])
            .filter(|(_, value)| count(**value) > 0)
            .map(|(site, value)| (site, count(*value)))
            .collect::<Vec<_>>()
    };
    // Whole factories, colony by colony. The relaxation pools the colonies'
    // room and counts factories in fractions, so its whole factories may not
    // all fit: then the plan is solved again with a little less room until
    // they do, or failing that making no more than the ones that fit.
    let colonies = factories(&best.counts)
        .into_iter()
        .flat_map(|(site, count)| std::iter::repeat_n(site, count as usize))
        .collect::<Vec<_>>();
    let counts = best.counts.clone();
    let mut best = best;
    let mut step = 0;
    let mut capping = false;
    let placed = loop {
        // Every colony running the same mix keeps what one recipe makes for
        // another on the planet that uses it, as the relaxation counts on:
        // nothing crosses a customs office twice or waits on two launchpads.
        // Where the rounding that takes doesn't fit, whole factories are
        // dealt one by one instead.
        if let Some(even) = place_evenly(catalogue, scenario, planets, &colonies, &best.made) {
            break even;
        }
        let placed = place_factories(catalogue, scenario, planets, &colonies, &best.made);
        let dealt = dealt(&placed);
        let wanted = |type_id: &i64, rate: &f64| {
            catalogue
                .recipe(*type_id)
                .map_or(0, |recipe| whole(rate / recipe.output_per_hour()))
        };
        let short = best.made.iter().any(|(type_id, rate)| {
            dealt.get(type_id).copied().unwrap_or(0) < wanted(type_id, rate)
        });
        if !short {
            break placed;
        }
        step += 1;
        let again = if !capping && step <= SHRINK_STEPS {
            model.shrunk(&counts, 1.0 - SHRINK_STEP * f64::from(step))
        } else {
            None
        };
        best = match again {
            Some(again) => again,
            None => {
                // No more than the factories that fit make at the rate they
                // were dealt; the smaller plan is dealt afresh, and after a
                // few rounds of that nothing is made at all.
                if !capping {
                    capping = true;
                    step = 0;
                }
                let caps = best
                    .made
                    .iter()
                    .map(|(type_id, rate)| {
                        let fits = dealt.get(type_id).copied().unwrap_or(0);
                        let share = match wanted(type_id, rate) {
                            0 => 0.0,
                            _ if step > CAP_STEPS => 0.0,
                            wanted => f64::from(fits.min(wanted)) / f64::from(wanted),
                        };
                        (*type_id, rate * share)
                    })
                    .collect::<BTreeMap<_, _>>();
                model.capped(&counts, &caps).ok_or_else(|| {
                    SolveError::Solver("no plan fits the factory colonies".to_owned())
                })?
            }
        };
    };
    let pattern_counts = &best.counts[..model.patterns.len()];
    let mut plan = build_plan(
        catalogue,
        scenario,
        planets,
        prices,
        &model.groups,
        PlanValues {
            extraction: model
                .patterns
                .iter()
                .zip(pattern_counts)
                .zip(&best.extracted)
                .filter(|((_, value), _)| count(**value) > 0)
                .map(|((pattern, value), made)| (pattern, count(*value), made.clone()))
                .collect(),
            factories: factories(&best.counts),
            placed,
            made: best.made.clone(),
            sold: best.sold.clone(),
            bought: best.bought.clone(),
        },
    );
    plan.attempt = attempt;
    Ok(Solved {
        plan,
        promised,
        reward,
    })
}

#[derive(Default)]
struct PlanValues<'a> {
    /// Each pattern used, its colony count, and P1 per hour per output.
    extraction: Vec<(&'a ExtractionPattern, u32, Vec<f64>)>,
    factories: Vec<(&'a FactorySite, u32)>,
    /// Whole factories per recipe on each factory colony, in the order
    /// `factories` lists them.
    placed: Placement,
    made: BTreeMap<i64, f64>,
    sold: BTreeMap<i64, f64>,
    bought: BTreeMap<i64, f64>,
}

/// Whole factories per recipe, one entry per factory colony.
type Placement = Vec<BTreeMap<i64, u32>>;

/// m³ per hour a colony's whole factories bring in and send out when each
/// makes `each` of its output per hour: what every recipe uses or makes
/// beyond the colony's own.
fn crossing(
    catalogue: &PiCatalogue,
    placed: &BTreeMap<i64, u32>,
    each: &BTreeMap<i64, f64>,
) -> (f64, f64) {
    let mut net: BTreeMap<i64, f64> = BTreeMap::new();
    for (type_id, factories) in placed {
        let Some(recipe) = catalogue.recipe(*type_id) else {
            continue;
        };
        let rate = f64::from(*factories) * each.get(type_id).copied().unwrap_or(0.0);
        *net.entry(*type_id).or_default() += rate;
        for (input, quantity) in &recipe.inputs {
            *net.entry(*input).or_default() -= rate * quantity / recipe.output_quantity;
        }
    }
    net.iter()
        .fold((0.0, 0.0), |(inward, outward), (type_id, rate)| {
            let m3 = rate * catalogue.volume(*type_id);
            if m3 < 0.0 {
                (inward - m3, outward)
            } else {
                (inward, outward + m3)
            }
        })
}

/// The whole factories a fractional count needs.
fn whole(factories: f64) -> u32 {
    (factories - 1e-6).ceil().max(0.0) as u32
}

/// Deals whole factories to the factory colonies, each recipe spread by the
/// CPU the colonies have left (P4 only on high-tech sites), and only where
/// the colony still fits with the storage its throughput needs and its
/// imports fit the launchpad. A factory no
/// colony has room for is left out: the relaxation pools capacity and counts
/// factories in fractions, so its totals can ask for more than fits.
fn place_factories(
    catalogue: &PiCatalogue,
    scenario: &RankScenario,
    planets: &[CandidatePlanet],
    sites: &[&FactorySite],
    made: &BTreeMap<i64, f64>,
) -> Placement {
    let held = buffers(1.0, scenario.effort.login_days(false), scenario.effort).on_planet_m3;
    let mut layouts = vec![factory_base(); sites.len()];
    let mut placed: Placement = vec![BTreeMap::new(); sites.len()];
    let mut recipes = made
        .iter()
        .filter_map(|(type_id, rate)| {
            let recipe = catalogue.recipe(*type_id)?;
            let count = whole(rate / recipe.output_per_hour());
            Some((
                recipe,
                count.max(launchpad_loads(catalogue, recipe, *rate, held)),
            ))
        })
        .filter(|(_, count)| *count > 0)
        .collect::<Vec<_>>();
    recipes.sort_by_key(|(recipe, _)| (std::cmp::Reverse(recipe.tier), recipe.output_type_id));
    // Every factory of a recipe makes an equal share of it, as the plan
    // splits it.
    let each = recipes
        .iter()
        .map(|(recipe, count)| {
            let rate = made.get(&recipe.output_type_id).copied().unwrap_or(0.0);
            (recipe.output_type_id, rate / f64::from(*count))
        })
        .collect::<BTreeMap<_, _>>();
    for (recipe, count) in recipes {
        let eligible = |index: usize| recipe.tier < 4 || sites[index].high_tech;
        let free = (0..sites.len())
            .map(|index| {
                if !eligible(index) {
                    return 0.0;
                }
                let budget = &sites[index].budget;
                (budget.output().0 - budget.usage(catalogue, &layouts[index]).0).max(0.0)
            })
            .collect::<Vec<_>>();
        let total = free.iter().sum::<f64>();
        if total <= 0.0 {
            continue;
        }
        let quotas = free
            .iter()
            .map(|room| f64::from(count) * room / total)
            .collect::<Vec<_>>();
        let mut add = |index: usize| {
            let site = sites[index];
            let Some(pin) = catalogue.processor_for(recipe, planets[site.planet].type_id) else {
                return false;
            };
            if !eligible(index) {
                return false;
            }
            let mut layout = layouts[index].clone();
            *layout.processors.entry(pin.type_id).or_default() += 1;
            let mut with = placed[index].clone();
            *with.entry(recipe.output_type_id).or_default() += 1;
            let (inward, outward) = crossing(catalogue, &with, &each);
            if held * inward > LAUNCHPAD_M3 + 1e-6 {
                return false;
            }
            layout.extra_storage = storage_needed(held * (inward + outward));
            if !site.budget.fits(catalogue, &layout) {
                return false;
            }
            layouts[index] = layout;
            placed[index] = with;
            true
        };
        // Whole shares first, then the rest by largest remainder, then
        // wherever one still fits.
        let mut left = count;
        for (index, quota) in quotas.iter().enumerate() {
            for _ in 0..quota.floor() as u32 {
                if left > 0 && add(index) {
                    left -= 1;
                }
            }
        }
        let mut order = (0..sites.len()).collect::<Vec<_>>();
        order.sort_by(|a, b| {
            (quotas[*b] - quotas[*b].floor())
                .total_cmp(&(quotas[*a] - quotas[*a].floor()))
                .then(a.cmp(b))
        });
        while left > 0 {
            let before = left;
            for index in &order {
                if left > 0 && add(*index) {
                    left -= 1;
                }
            }
            if left == before {
                break;
            }
        }
    }
    placed
}

/// The factories a recipe is spread over so that none takes in more than a
/// launchpad holds: a factory fed from one launchpad runs no faster than
/// that, so making `rate` per hour may take more factories than flat out.
fn launchpad_loads(catalogue: &PiCatalogue, recipe: &Recipe, rate: f64, held: f64) -> u32 {
    let inputs_m3 = recipe
        .inputs
        .iter()
        .map(|(input, quantity)| quantity / recipe.output_quantity * catalogue.volume(*input))
        .sum::<f64>();
    whole(held * rate * inputs_m3 / LAUNCHPAD_M3)
}

/// Every colony making an equal share of every recipe it can build (P4 only
/// on high-tech sites), each with the whole factories that takes; `None`
/// when a colony doesn't fit.
fn place_evenly(
    catalogue: &PiCatalogue,
    scenario: &RankScenario,
    planets: &[CandidatePlanet],
    sites: &[&FactorySite],
    made: &BTreeMap<i64, f64>,
) -> Option<Placement> {
    let held = buffers(1.0, scenario.effort.login_days(false), scenario.effort).on_planet_m3;
    let high_tech = sites.iter().filter(|site| site.high_tech).count();
    let mut placed = Vec::new();
    for site in sites {
        let mut mix = BTreeMap::new();
        let mut each = BTreeMap::new();
        let mut layout = factory_base();
        for (type_id, rate) in made {
            let recipe = catalogue.recipe(*type_id)?;
            if whole(rate / recipe.output_per_hour()) == 0 {
                continue;
            }
            let hosts = if recipe.tier >= 4 {
                if !site.high_tech {
                    continue;
                }
                high_tech
            } else {
                sites.len()
            };
            let share = rate / hosts as f64;
            let factories = whole(share / recipe.output_per_hour()).max(1);
            let pin = catalogue.processor_for(recipe, planets[site.planet].type_id)?;
            *layout.processors.entry(pin.type_id).or_default() += factories;
            mix.insert(*type_id, factories);
            each.insert(*type_id, share / f64::from(factories));
        }
        let (inward, outward) = crossing(catalogue, &mix, &each);
        if held * inward > LAUNCHPAD_M3 + 1e-6 {
            return None;
        }
        layout.extra_storage = storage_needed(held * (inward + outward));
        if !site.budget.fits(catalogue, &layout) {
            return None;
        }
        placed.push(mix);
    }
    // A P4 recipe with no high-tech site to run on is not placed at all.
    let dealt = dealt(&placed);
    made.iter()
        .all(|(type_id, rate)| {
            catalogue.recipe(*type_id).is_some_and(|recipe| {
                whole(rate / recipe.output_per_hour()) == 0 || dealt.contains_key(type_id)
            })
        })
        .then_some(placed)
}

/// The factories of each recipe a placement dealt, over all colonies.
fn dealt(placed: &Placement) -> BTreeMap<i64, u32> {
    let mut dealt = BTreeMap::new();
    for (type_id, factories) in placed.iter().flatten() {
        *dealt.entry(*type_id).or_default() += factories;
    }
    dealt
}

/// Deals each group's colonies to its characters one system at a time, so
/// each character visits as few systems as the plan allows: the system with
/// the most colonies first, each colony to a character already there, else
/// the one in the fewest systems, preferring one still under `limit`. A
/// character never takes more than its colonies, nor two on one planet.
/// Returns a character per `wanted` entry.
fn assign(
    groups: &[Group],
    planets: &[CandidatePlanet],
    wanted: &[(usize, usize)],
    limit: Option<u32>,
) -> Vec<usize> {
    let system = |planet: usize| planets[planet].system_id;
    let mut per_system: BTreeMap<(usize, i64), usize> = BTreeMap::new();
    for (group, planet) in wanted {
        *per_system.entry((*group, system(*planet))).or_default() += 1;
    }
    let mut order = (0..wanted.len()).collect::<Vec<_>>();
    order.sort_by_key(|&index| {
        let (group, planet) = wanted[index];
        let system = system(planet);
        (
            group,
            std::cmp::Reverse(per_system[&(group, system)]),
            system,
            planets[planet].planet_id,
            index,
        )
    });

    let mut held: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    let mut owners = vec![0; wanted.len()];
    for index in order {
        let (group, planet) = wanted[index];
        let group = &groups[group];
        let here = system(planet);
        let colonies = |character: &usize| held.get(character).map_or(&[][..], Vec::as_slice);
        let free = group.characters.iter().copied().filter(|character| {
            let mine = colonies(character);
            mine.len() < group.colonies_each as usize && !mine.contains(&planet)
        });
        let character = free
            .min_by_key(|character| {
                let mine = colonies(character);
                let systems = mine
                    .iter()
                    .map(|planet| system(*planet))
                    .collect::<BTreeSet<_>>();
                let elsewhere = !systems.contains(&here);
                let over = elsewhere && limit.is_some_and(|limit| systems.len() as u32 >= limit);
                (elsewhere, over, systems.len(), mine.len(), *character)
            })
            .or_else(|| {
                // The solver's totals rule this out; keep every colony owned.
                group
                    .characters
                    .iter()
                    .copied()
                    .min_by_key(|character| (colonies(character).len(), *character))
            })
            .unwrap_or(0);
        held.entry(character).or_default().push(planet);
        owners[index] = character;
    }
    owners
}

fn build_plan(
    catalogue: &PiCatalogue,
    scenario: &RankScenario,
    planets: &[CandidatePlanet],
    prices: &Prices,
    groups: &[Group],
    values: PlanValues<'_>,
) -> PiPlan {
    // Concrete colonies.
    let mut wanted = Vec::new();
    for (pattern, count, _) in &values.extraction {
        for _ in 0..*count {
            wanted.push((pattern.group, pattern.planet));
        }
    }
    for (site, count) in &values.factories {
        for _ in 0..*count {
            wanted.push((site.group, site.planet));
        }
    }
    let characters = assign(groups, planets, &wanted, scenario.max_systems_per_character);
    let mut colonies = Vec::new();
    let mut slot = characters.into_iter();
    for (pattern, count, made) in &values.extraction {
        let planet = &planets[pattern.planet];
        let mut extracts = Vec::new();
        let mut exports = BTreeMap::new();
        let mut recipes = BTreeMap::new();
        for (output, total) in pattern.outputs.iter().zip(made) {
            let each = total / f64::from(*count);
            let Some(recipe) = catalogue.recipe(output.p1) else {
                continue;
            };
            let ratio = recipe
                .inputs
                .first()
                .map_or(1.0, |(_, quantity)| recipe.output_quantity / quantity);
            extracts.push((output.resource, each / ratio));
            *exports.entry(output.p1).or_default() += each;
            *recipes.entry(output.p1).or_default() += each / recipe.output_per_hour();
        }
        for _ in 0..*count {
            colonies.push(PlannedColony {
                character: slot.next().unwrap_or(0),
                planet_id: planet.planet_id,
                role: ColonyRole::Extraction,
                layout: pattern.layout.clone(),
                extracts: extracts.clone(),
                imports: BTreeMap::new(),
                exports: exports.clone(),
                recipes: recipes.clone(),
                tax_per_month: 0.0,
                cpu_used: 0.0,
                power_used: 0.0,
                on_planet_m3: 0.0,
                skyhook_m3: 0.0,
            });
        }
    }
    let factory_start = colonies.len();
    let mut factory_sites = Vec::new();
    for (site, count) in &values.factories {
        for _ in 0..*count {
            factory_sites.push(*site);
            colonies.push(PlannedColony {
                character: slot.next().unwrap_or(0),
                planet_id: planets[site.planet].planet_id,
                role: ColonyRole::Factory,
                layout: factory_base(),
                extracts: Vec::new(),
                imports: BTreeMap::new(),
                exports: BTreeMap::new(),
                recipes: BTreeMap::new(),
                tax_per_month: 0.0,
                cpu_used: 0.0,
                power_used: 0.0,
                on_planet_m3: 0.0,
                skyhook_m3: 0.0,
            });
        }
    }

    // Each recipe's output is split by the whole factories every colony got.
    let placed_total = |type_id: i64| {
        values
            .placed
            .iter()
            .filter_map(|colony| colony.get(&type_id))
            .sum::<u32>()
    };
    // Per-colony production and consumption of every upper recipe.
    let mut produced: Vec<BTreeMap<i64, f64>> = vec![BTreeMap::new(); colonies.len()];
    let mut consumed: Vec<BTreeMap<i64, f64>> = vec![BTreeMap::new(); colonies.len()];
    for (offset, _) in factory_sites.iter().enumerate() {
        let index = factory_start + offset;
        for (type_id, rate) in &values.made {
            let factories = values
                .placed
                .get(offset)
                .and_then(|colony| colony.get(type_id))
                .copied()
                .unwrap_or(0);
            if factories == 0 {
                continue;
            }
            let mine = rate * f64::from(factories) / f64::from(placed_total(*type_id));
            let Some(recipe) = catalogue.recipe(*type_id) else {
                continue;
            };
            *produced[index].entry(*type_id).or_default() += mine;
            for (input, quantity) in &recipe.inputs {
                *consumed[index].entry(*input).or_default() +=
                    mine * quantity / recipe.output_quantity;
            }
            colonies[index]
                .recipes
                .insert(*type_id, mine / recipe.output_per_hour());
            if let Some(pin) =
                catalogue.processor_for(recipe, planets[factory_sites[offset].planet].type_id)
            {
                *colonies[index]
                    .layout
                    .processors
                    .entry(pin.type_id)
                    .or_default() += whole(mine / recipe.output_per_hour()).clamp(1, factories);
            }
        }
    }
    for (index, colony) in colonies.iter().enumerate() {
        for (type_id, rate) in &colony.exports {
            *produced[index].entry(*type_id).or_default() += rate;
        }
    }
    for colony in &mut colonies {
        colony.exports.clear();
    }

    // Net each colony's own use, then match supply to demand by share.
    let mut flows = Vec::new();
    let types = produced
        .iter()
        .chain(&consumed)
        .flat_map(BTreeMap::keys)
        .chain(values.sold.keys())
        .chain(values.bought.keys())
        .copied()
        .collect::<BTreeSet<_>>();
    for type_id in types {
        let mut supply: Vec<(FlowEnd, f64)> = Vec::new();
        let mut demand: Vec<(FlowEnd, f64)> = Vec::new();
        for index in 0..colonies.len() {
            let made = produced[index].get(&type_id).copied().unwrap_or(0.0);
            let used = consumed[index].get(&type_id).copied().unwrap_or(0.0);
            if made > used + 1e-9 {
                supply.push((FlowEnd::Colony(index), made - used));
            } else if used > made + 1e-9 {
                demand.push((FlowEnd::Colony(index), used - made));
            }
        }
        if let Some(rate) = values.bought.get(&type_id) {
            supply.push((FlowEnd::Market, *rate));
        }
        if let Some(rate) = values.sold.get(&type_id) {
            demand.push((FlowEnd::Market, *rate));
        }
        let total_supply = supply.iter().map(|(_, rate)| rate).sum::<f64>();
        let total_demand = demand.iter().map(|(_, rate)| rate).sum::<f64>();
        let total = total_supply.max(total_demand);
        if total <= 1e-9 {
            continue;
        }
        for (from, offered) in &supply {
            for (to, wanted) in &demand {
                let rate = offered * wanted / total;
                if rate <= 1e-9 || from == to {
                    continue;
                }
                flows.push(PlannedFlow {
                    from: *from,
                    to: *to,
                    type_id,
                    units_per_hour: rate,
                    tax_per_month: 0.0,
                    cross_character: matches!(
                        (from, to),
                        (FlowEnd::Colony(a), FlowEnd::Colony(b))
                            if colonies[*a].character != colonies[*b].character
                    ),
                });
            }
        }
    }

    // Tax every transfer at its own planet, and tally each colony.
    let rate_of = |index: usize| {
        let planet_id = colonies[index].planet_id;
        planets
            .iter()
            .find(|planet| planet.planet_id == planet_id)
            .map_or(scenario.default_customs_rate, |planet| {
                customs_rate(scenario, planet)
            })
    };
    let mut customs_tax = 0.0;
    let mut tax_by_colony = vec![0.0; colonies.len()];
    for flow in &mut flows {
        let mut tax = 0.0;
        if let FlowEnd::Colony(from) = flow.from {
            let export = flow.units_per_hour * catalogue.export_tax(flow.type_id, rate_of(from));
            tax_by_colony[from] += export;
            tax += export;
        }
        if let FlowEnd::Colony(to) = flow.to {
            let import = flow.units_per_hour * catalogue.import_tax(flow.type_id, rate_of(to));
            tax_by_colony[to] += import;
            tax += import;
        }
        flow.tax_per_month = tax * HOURS_PER_MONTH;
        customs_tax += tax;
    }
    for flow in &flows {
        if let FlowEnd::Colony(from) = flow.from {
            *colonies[from].exports.entry(flow.type_id).or_default() += flow.units_per_hour;
        }
        if let FlowEnd::Colony(to) = flow.to {
            *colonies[to].imports.entry(flow.type_id).or_default() += flow.units_per_hour;
        }
    }

    // Buffers, capacity and effort per colony.
    let mut visits = Vec::new();
    for (index, colony) in colonies.iter_mut().enumerate() {
        colony.tax_per_month = tax_by_colony[index] * HOURS_PER_MONTH;
        let m3_per_hour = colony
            .imports
            .iter()
            .chain(&colony.exports)
            .map(|(type_id, rate)| rate * catalogue.volume(*type_id))
            .sum::<f64>();
        let extracts = colony.role == ColonyRole::Extraction;
        let held = buffers(
            m3_per_hour,
            scenario.effort.login_days(extracts),
            scenario.effort,
        );
        colony.on_planet_m3 = held.on_planet_m3;
        colony.skyhook_m3 = held.skyhook_m3;
        if !extracts {
            colony.layout.extra_storage = storage_needed(held.on_planet_m3);
        }
        let planet = planets
            .iter()
            .find(|planet| planet.planet_id == colony.planet_id);
        let level = scenario
            .characters
            .get(colony.character)
            .map_or(0, |character| character.command_center_upgrades);
        if let Some(budget) = planet
            .and_then(|planet| ColonyBudget::new(catalogue, planet.type_id, planet.radius_m, level))
        {
            let (cpu, power) = budget.output();
            let (used_cpu, used_power) = budget.usage(catalogue, &colony.layout);
            colony.cpu_used = used_cpu / cpu;
            colony.power_used = used_power / power;
        }
        visits.push(ColonyVisit {
            character: colony.character,
            extracts,
            m3_per_hour,
        });
    }
    let effort = effort(&visits, scenario.characters.len(), scenario.effort);

    let sales = values
        .sold
        .iter()
        .map(|(type_id, rate)| rate * prices.best_buy[type_id])
        .sum::<f64>();
    let purchases = values
        .bought
        .iter()
        .map(|(type_id, rate)| rate * prices.best_sell[type_id])
        .sum::<f64>();

    // The readings the plan rests on, and hotspots shared between characters.
    let program_hours = f64::from(scenario.effort.reset_days.max(1)) * 24.0;
    let mut inputs = Vec::new();
    let mut extractors: BTreeMap<(i64, i64), BTreeSet<usize>> = BTreeMap::new();
    for (colony, (resource, _)) in colonies.iter().flat_map(|colony| {
        colony
            .extracts
            .iter()
            .map(move |extract| (colony, *extract))
    }) {
        extractors
            .entry((colony.planet_id, resource))
            .or_default()
            .insert(colony.character);
        if inputs.iter().any(|input: &RankedInput| {
            input.planet_id == colony.planet_id && input.resource_type_id == resource
        }) {
            continue;
        }
        if let Some(planet) = planets
            .iter()
            .find(|planet| planet.planet_id == colony.planet_id)
        {
            inputs.push(RankedInput {
                resource_type_id: resource,
                planet_id: planet.planet_id,
                source: resolve_yield(planet.densities.get(&resource), planet.band, program_hours)
                    .source,
                contested: planet.contested,
            });
        }
    }
    let shared_hotspots = extractors
        .into_iter()
        .filter(|(_, characters)| characters.len() > 1)
        .map(
            |((planet_id, resource_type_id), characters)| SharedHotspot {
                planet_id,
                resource_type_id,
                characters: characters.len() as u32,
            },
        )
        .collect();
    let mut systems: Vec<BTreeSet<i64>> = vec![BTreeSet::new(); scenario.characters.len()];
    for colony in &colonies {
        let system = planets
            .iter()
            .find(|planet| planet.planet_id == colony.planet_id)
            .map(|planet| planet.system_id);
        if let (Some(held), Some(system)) = (systems.get_mut(colony.character), system) {
            held.insert(system);
        }
    }
    let systems_by_character: Vec<u32> = systems.iter().map(|held| held.len() as u32).collect();
    let systems_over_limit = over_limit(&systems_by_character, scenario.max_systems_per_character);

    PiPlan {
        isk_per_month: (sales - purchases - customs_tax) * HOURS_PER_MONTH,
        sales_per_month: sales * HOURS_PER_MONTH,
        purchases_per_month: purchases * HOURS_PER_MONTH,
        customs_tax_per_month: customs_tax * HOURS_PER_MONTH,
        colonies,
        flows,
        effort,
        inputs,
        shared_hotspots,
        systems_by_character,
        systems_over_limit,
        targets: Vec::new(),
        attempt: Attempt::FIRST,
    }
}

/// Some character visits more systems than `limit`.
fn over_limit(systems_by_character: &[u32], limit: Option<u32>) -> bool {
    limit.is_some_and(|limit| systems_by_character.iter().any(|count| *count > limit))
}

#[cfg(test)]
mod tests;
