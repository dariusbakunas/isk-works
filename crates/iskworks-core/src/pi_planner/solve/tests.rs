use std::collections::BTreeMap;

use super::super::effort::storage_needed;
use super::super::effort::EffortSettings;
use super::super::fixtures::*;
use super::super::rank::{rank, OutOfReach, PlannerCharacter, PlannerTarget};
use super::super::yields::YieldSource;
use super::*;

fn character(interplanetary_consolidation: u8) -> PlannerCharacter {
    PlannerCharacter {
        interplanetary_consolidation,
        command_center_upgrades: 4,
    }
}

fn scenario(characters: Vec<PlannerCharacter>) -> RankScenario {
    RankScenario {
        characters,
        effort: EffortSettings {
            reset_days: 3,
            haul_days: 3,
            uplift_at_login: true,
        },
        default_customs_rate: 0.1,
        buy_intermediates: false,
        max_colonies: None,
        max_systems_per_character: None,
        exclusive_hotspots: false,
        estimate_unscanned: true,
        targets: Vec::new(),
    }
}

fn any_amount(type_id: i64) -> PlannerTarget {
    PlannerTarget {
        type_id,
        units_per_hour: None,
    }
}

fn amount(type_id: i64, units_per_hour: f64) -> PlannerTarget {
    PlannerTarget {
        type_id,
        units_per_hour: Some(units_per_hour),
    }
}

fn plan(scenario: &RankScenario, planets: &[CandidatePlanet], prices: &Prices) -> PiPlan {
    solve(&catalogue(), scenario, planets, prices).expect("solves")
}

fn sold(plan: &PiPlan, type_id: i64) -> f64 {
    plan.flows
        .iter()
        .filter(|flow| flow.to == FlowEnd::Market && flow.type_id == type_id)
        .map(|flow| flow.units_per_hour)
        .sum()
}

#[test]
fn one_colony_matches_the_best_reference_chain() {
    // The ranking stacks every chain on the best planet; with one colony
    // both models build the same single chain.
    let scenario = scenario(vec![character(0)]);
    let result = plan(&scenario, &q3hs5(), &market());
    let ranking = rank(&catalogue(), &scenario, &q3hs5(), &market());
    let best = ranking.ranked.first().expect("something ranks");

    assert!(
        result.isk_per_month >= best.isk_per_month * 0.97,
        "plan {} vs ranked {} {}",
        result.isk_per_month,
        best.type_id,
        best.isk_per_month
    );
    assert_eq!(result.colonies_used(), 1);
    assert!(result.customs_tax_per_month > 0.0);
    // Every colony fits its command center.
    for colony in &result.colonies {
        assert!(colony.cpu_used <= 1.0 + 1e-6, "{colony:?}");
        assert!(colony.power_used <= 1.0 + 1e-6, "{colony:?}");
    }
}

#[test]
fn without_estimates_only_entered_readings_are_planned() {
    // A Barren next door that nobody has scanned.
    let mut planets = q3hs5();
    planets.push(planet(40_000_101, BARREN, &[]));
    let scanned_only = RankScenario {
        estimate_unscanned: false,
        ..scenario(vec![character(5), character(5)])
    };
    let result = plan(&scanned_only, &planets, &market());
    assert!(result.isk_per_month > 0.0);
    assert!(result
        .inputs
        .iter()
        .all(|input| input.source != YieldSource::Default));
    assert!(result
        .colonies
        .iter()
        .filter(|colony| colony.planet_id == 40_000_101)
        .all(|colony| colony.extracts.is_empty()));
}

#[test]
fn a_target_is_made_even_when_its_intermediates_would_sell_for_more() {
    // Precious Metals alone out-earn Robotics; a plan for Robotics still
    // builds Robotics instead of selling the P1 it would have used.
    let dear_p1 = prices(&[
        (REACTIVE_METALS, 500.0),
        (PRECIOUS_METALS, 50_000.0),
        (TOXIC_METALS, 450.0),
        (CHIRAL_STRUCTURES, 520.0),
        (MECHANICAL_PARTS, 9_000.0),
        (CONSUMER_ELECTRONICS, 9_500.0),
        (ROBOTICS, 90_000.0),
    ]);
    let targeted = RankScenario {
        targets: vec![any_amount(ROBOTICS)],
        ..scenario(vec![character(5), character(5)])
    };
    let result = plan(&targeted, &q3hs5(), &dear_p1);

    assert!(sold(&result, ROBOTICS) > 0.0, "{:#?}", result.flows);
    assert!(result
        .flows
        .iter()
        .filter(|flow| flow.to == FlowEnd::Market)
        .all(|flow| flow.type_id == ROBOTICS));
}

#[test]
fn a_target_sells_only_that_product() {
    let targeted = |product: i64| RankScenario {
        targets: vec![any_amount(product)],
        ..scenario(vec![character(5), character(5)])
    };
    let market_types = |plan: &PiPlan| {
        plan.flows
            .iter()
            .filter(|flow| flow.to == FlowEnd::Market)
            .map(|flow| flow.type_id)
            .collect::<std::collections::BTreeSet<_>>()
    };

    let reactive = plan(&targeted(REACTIVE_METALS), &q3hs5(), &market());
    assert!(reactive.isk_per_month > 0.0);
    assert_eq!(market_types(&reactive), [REACTIVE_METALS].into());

    let robotics = plan(&targeted(ROBOTICS), &q3hs5(), &market());
    assert!(sold(&robotics, ROBOTICS) > 0.0);
    assert_eq!(market_types(&robotics), [ROBOTICS].into());
    // The best mix earns at least as much as any one product.
    let best = plan(
        &scenario(vec![character(5), character(5)]),
        &q3hs5(),
        &market(),
    );
    assert!(best.isk_per_month >= robotics.isk_per_month - 1.0);
    assert!(best.isk_per_month >= reactive.isk_per_month - 1.0);
}

#[test]
fn robotics_needs_a_factory_and_every_p1_flows_to_it() {
    // Only Robotics pays, so the plan must build it.
    let only_robotics = prices(&[(ROBOTICS, 200_000.0)]);
    let result = plan(&scenario(vec![character(5)]), &q3hs5(), &only_robotics);

    assert!(sold(&result, ROBOTICS) > 0.0, "{result:#?}");
    let factories = result
        .colonies
        .iter()
        .filter(|colony| colony.role == ColonyRole::Factory)
        .count();
    assert!(factories >= 1);
    // Nothing is sold but Robotics.
    assert!(result
        .flows
        .iter()
        .filter(|flow| flow.to == FlowEnd::Market)
        .all(|flow| flow.type_id == ROBOTICS));
    assert!(result.isk_per_month > 0.0);
    // The P1s arrive at the factory.
    for p1 in [
        REACTIVE_METALS,
        PRECIOUS_METALS,
        TOXIC_METALS,
        CHIRAL_STRUCTURES,
    ] {
        assert!(
            result.colonies.iter().any(
                |colony| colony.role == ColonyRole::Factory && colony.imports.contains_key(&p1)
            ),
            "{p1} never reaches a factory"
        );
    }
}

#[test]
fn a_factory_colony_adds_storage_for_what_its_launchpad_cannot_hold() {
    let only_robotics = prices(&[(ROBOTICS, 200_000.0)]);
    let mut long_hauls = scenario(vec![character(5)]);
    long_hauls.effort.haul_days = 14;
    let result = plan(&long_hauls, &q3hs5(), &only_robotics);

    let factory = result
        .colonies
        .iter()
        .find(|colony| colony.role == ColonyRole::Factory)
        .expect("a factory colony");
    assert!(factory.layout.extra_storage > 0, "{factory:#?}");
    assert!(
        factory.on_planet_m3 <= LAUNCHPAD_M3 * f64::from(1 + factory.layout.extra_storage),
        "{factory:#?}"
    );
    // The storage is paid for: the colony still fits its command center.
    assert!(
        factory.cpu_used <= 1.0 && factory.power_used <= 1.0,
        "{factory:#?}"
    );
}

#[test]
fn a_factory_colony_without_much_to_hold_adds_no_storage() {
    let only_robotics = prices(&[(ROBOTICS, 200_000.0)]);
    let mut short_hauls = scenario(vec![character(5)]);
    short_hauls.effort.haul_days = 1;
    let result = plan(&short_hauls, &q3hs5(), &only_robotics);

    for factory in result
        .colonies
        .iter()
        .filter(|colony| colony.role == ColonyRole::Factory)
    {
        assert_eq!(
            factory.layout.extra_storage,
            storage_needed(factory.on_planet_m3),
            "{factory:#?}"
        );
    }
}

#[test]
fn another_character_never_lowers_isk() {
    let one = plan(&scenario(vec![character(2)]), &q3hs5(), &market());
    let two = plan(
        &scenario(vec![character(2), character(2)]),
        &q3hs5(),
        &market(),
    );
    assert!(two.isk_per_month >= one.isk_per_month - 1.0);
    assert!(two.colonies_used() > one.colonies_used());
}

#[test]
fn longer_hauls_never_pay_more() {
    let mut short = scenario(vec![character(4)]);
    short.effort.haul_days = 1;
    let mut long = short.clone();
    long.effort.haul_days = 14;
    let short_plan = plan(&short, &q3hs5(), &market());
    let long_plan = plan(&long, &q3hs5(), &market());
    assert!(long_plan.isk_per_month <= short_plan.isk_per_month + 1.0);
    assert!(long_plan.effort.haul_runs_per_week < short_plan.effort.haul_runs_per_week);
}

#[test]
fn the_colony_cap_holds() {
    let mut capped = scenario(vec![character(5), character(5)]);
    capped.max_colonies = Some(3);
    let result = plan(&capped, &q3hs5(), &market());
    assert!(result.colonies_used() <= 3);
    assert!(result.colonies_used() >= 1);
}

#[test]
fn flows_between_characters_are_flagged() {
    // Three one-colony characters: a P2 chain needs all three.
    let only_parts = prices(&[(MECHANICAL_PARTS, 60_000.0)]);
    let result = plan(
        &scenario(vec![character(0), character(0), character(0)]),
        &q3hs5(),
        &only_parts,
    );
    assert!(sold(&result, MECHANICAL_PARTS) > 0.0, "{result:#?}");
    assert!(result.flows.iter().any(|flow| flow.cross_character));
    // Each character holds at most one colony.
    let mut per_character = BTreeMap::new();
    for colony in &result.colonies {
        *per_character.entry(colony.character).or_insert(0) += 1;
    }
    assert!(per_character.values().all(|count| *count <= 1));
}

#[test]
fn two_characters_on_one_hotspot_are_warned() {
    // One planet, one paying P1: both characters extract it there.
    let planets = vec![planet(BARREN_IV, BARREN, &[(BASE_METALS, 80.0)])];
    let result = plan(
        &scenario(vec![character(0), character(0)]),
        &planets,
        &prices(&[(REACTIVE_METALS, 5_000.0)]),
    );
    assert_eq!(result.colonies_used(), 2);
    assert_eq!(
        result.shared_hotspots,
        vec![SharedHotspot {
            planet_id: BARREN_IV,
            resource_type_id: BASE_METALS,
            characters: 2,
        }]
    );
}

#[test]
fn exclusive_hotspots_keep_characters_off_each_others_resource() {
    // The second planet's deposit is poorer, so sharing the first one pays
    // more on paper. Told to keep hotspots exclusive, the second character
    // takes the poorer planet instead.
    let planets = vec![
        planet(BARREN_IV, BARREN, &[(BASE_METALS, 80.0)]),
        planet(BARREN_IV + 1, BARREN, &[(BASE_METALS, 40.0)]),
    ];
    let market = prices(&[(REACTIVE_METALS, 5_000.0)]);
    let characters = vec![character(0), character(1)];
    let sharing = plan(&scenario(characters.clone()), &planets, &market);
    assert_eq!(sharing.shared_hotspots.len(), 1, "{sharing:#?}");

    let exclusive = plan(
        &RankScenario {
            exclusive_hotspots: true,
            ..scenario(characters)
        },
        &planets,
        &market,
    );
    assert_eq!(exclusive.shared_hotspots, vec![], "{exclusive:#?}");
    assert_eq!(exclusive.colonies_used(), 2, "{exclusive:#?}");
    assert!(exclusive.isk_per_month > 0.0);
    assert!(exclusive.isk_per_month < sharing.isk_per_month);
}

#[test]
fn exclusive_hotspots_hold_within_a_group() {
    // Two identical characters form one group; one planet, so only one of
    // them can extract.
    let planets = vec![planet(BARREN_IV, BARREN, &[(BASE_METALS, 80.0)])];
    let result = plan(
        &RankScenario {
            exclusive_hotspots: true,
            ..scenario(vec![character(0), character(0)])
        },
        &planets,
        &prices(&[(REACTIVE_METALS, 5_000.0)]),
    );
    assert_eq!(result.colonies_used(), 1, "{result:#?}");
    assert_eq!(result.shared_hotspots, vec![]);
}

/// Every colony's template, measured with its real link lengths, stays
/// within its character's command center.
fn assert_colonies_fit(result: &PiPlan, scenario: &RankScenario, planets: &[CandidatePlanet]) {
    use super::super::template::colony_template;
    assert!(!result.colonies.is_empty());
    for colony in &result.colonies {
        let planet = planets
            .iter()
            .find(|planet| planet.planet_id == colony.planet_id)
            .expect("a candidate planet");
        let level = scenario.characters[colony.character].command_center_upgrades;
        let template = colony_template(&catalogue(), planet, colony, level, 72.0, String::new())
            .expect("a template");
        assert!(
            template.fits(),
            "cpu {:.0}/{:.0} power {:.0}/{:.0} on {colony:#?}",
            template.cpu,
            template.cpu_output,
            template.power,
            template.power_output
        );
        // The plan's own figures are the template's, not an estimate below it.
        assert!(colony.cpu_used <= 1.0 + 1e-9 && colony.power_used <= 1.0 + 1e-9);
        assert!(template.cpu <= colony.cpu_used * template.cpu_output + 1e-6);
        assert!(template.power <= colony.power_used * template.power_output + 1e-6);
        assert_buffers_fit(colony, scenario);
    }
}

/// m³ per hour of `rates` by type id.
fn volume(rates: &BTreeMap<i64, f64>) -> f64 {
    rates
        .iter()
        .map(|(type_id, rate)| rate * catalogue().volume(*type_id))
        .sum()
}

/// What a factory colony imports between visits fits its launchpad, where
/// the customs office delivers it, and everything it holds has a launchpad
/// load of room per structure, so each empties in one expedited transfer.
fn assert_buffers_fit(colony: &PlannedColony, scenario: &RankScenario) {
    if colony.role != ColonyRole::Factory {
        return;
    }
    let days = scenario.effort.login_days(false);
    let inputs = buffers(volume(&colony.imports), days, scenario.effort).on_planet_m3;
    assert!(
        inputs <= LAUNCHPAD_M3 + 1e-6,
        "{inputs:.0} m³ of inputs on {colony:#?}"
    );
    let stores = f64::from(1 + colony.layout.extra_storage);
    assert!(
        colony.on_planet_m3 <= stores * LAUNCHPAD_M3 + 1e-6,
        "{:.0} m³ in {stores} stores on {colony:#?}",
        colony.on_planet_m3
    );
}

#[test]
fn every_planned_colony_fits_its_command_center() {
    // Crews that used to overfill their factory colonies: the relaxation
    // counts factories in fractions and pools the colonies' room, and each
    // colony then rounded every recipe up.
    let skilled = |levels: &[(u8, u8)]| {
        levels
            .iter()
            .map(
                |(interplanetary_consolidation, command_center_upgrades)| PlannerCharacter {
                    interplanetary_consolidation: *interplanetary_consolidation,
                    command_center_upgrades: *command_center_upgrades,
                },
            )
            .collect::<Vec<_>>()
    };
    let crews = [
        skilled(&[(5, 5)]),
        skilled(&[(5, 5), (4, 4), (5, 5), (4, 4)]),
        skilled(&[(5, 3), (4, 2), (5, 3), (4, 2)]),
        skilled(&[(5, 4), (4, 3), (5, 4), (4, 3), (5, 4), (4, 3), (5, 4)]),
    ];
    let markets = [market(), prices(&[(ROBOTICS, 200_000.0)])];
    for characters in &crews {
        for haul_days in [1, 3, 14] {
            for market in &markets {
                for uplift_at_login in [true, false] {
                    let mut scenario = scenario(characters.clone());
                    scenario.effort.haul_days = haul_days;
                    scenario.effort.uplift_at_login = uplift_at_login;
                    let planets = q3hs5();
                    let result = plan(&scenario, &planets, market);
                    assert_colonies_fit(&result, &scenario, &planets);
                }
            }
        }
    }
}

#[test]
fn factory_inputs_wait_on_the_launchpad_alone() {
    // Hauling every three days straight from the planet: a full factory
    // colony's inputs would overflow the launchpad, and storage facilities
    // only fill by expedited transfers that each wait out a cooldown.
    let mut scenario = scenario(vec![character(5), character(5), character(4)]);
    scenario.effort.uplift_at_login = false;
    let result = plan(&scenario, &q3hs5(), &prices(&[(ROBOTICS, 200_000.0)]));
    let factories = result
        .colonies
        .iter()
        .filter(|colony| colony.role == ColonyRole::Factory)
        .collect::<Vec<_>>();
    assert!(!factories.is_empty(), "{result:#?}");
    for colony in factories {
        assert!(volume(&colony.imports) > 0.0);
        assert_buffers_fit(colony, &scenario);
    }
    assert!(sold(&result, ROBOTICS) > 0.0);
}

#[test]
fn factory_colonies_hold_whole_factories() {
    let scenario = scenario(vec![character(5), character(5), character(4)]);
    let result = plan(&scenario, &q3hs5(), &prices(&[(ROBOTICS, 200_000.0)]));
    let factories = result
        .colonies
        .iter()
        .filter(|colony| colony.role == ColonyRole::Factory)
        .collect::<Vec<_>>();
    assert!(!factories.is_empty(), "{result:#?}");
    for colony in factories {
        // What the colony runs needs every factory it builds, and no more.
        let running = colony
            .recipes
            .values()
            .map(|factories| (factories - 1e-6).ceil() as u32)
            .sum::<u32>();
        let built = colony.layout.processors.values().sum::<u32>();
        assert_eq!(running, built, "{colony:#?}");
        assert!(colony.recipes.values().all(|factories| *factories > 0.0));
    }
    assert!(sold(&result, ROBOTICS) > 0.0);
}

#[test]
fn nothing_priced_means_an_empty_plan() {
    let result = plan(&scenario(vec![character(4)]), &q3hs5(), &Prices::default());
    assert!(result.colonies.is_empty());
    assert_eq!(result.isk_per_month, 0.0);
}

fn pair(colonies_each: u32) -> Vec<Group> {
    vec![Group {
        characters: vec![0, 1],
        colonies_each,
        level: 4,
    }]
}

/// Planets by index: `systems[i]` is planet i's system.
fn spread(systems: &[i64]) -> Vec<CandidatePlanet> {
    systems
        .iter()
        .enumerate()
        .map(|(index, system)| in_system(planet(40_000_000 + index as i64, BARREN, &[]), *system))
        .collect()
}

fn systems_of(
    planets: &[CandidatePlanet],
    wanted: &[(usize, usize)],
    held: &[usize],
    character: usize,
) -> BTreeSet<i64> {
    wanted
        .iter()
        .zip(held)
        .filter(|(_, owner)| **owner == character)
        .map(|((_, planet), _)| planets[*planet].system_id)
        .collect()
}

#[test]
fn colonies_are_handed_out_one_system_at_a_time() {
    // Three planets in system 1, then three in 2: dealt by fewest colonies
    // first, both characters would land in both.
    let planets = spread(&[1, 1, 1, 2, 2, 2]);
    let wanted = (0..6).map(|planet| (0, planet)).collect::<Vec<_>>();
    let held = assign(&pair(6), &planets, &wanted, None);

    assert_eq!(systems_of(&planets, &wanted, &held, 0).len(), 1, "{held:?}");
    assert_eq!(systems_of(&planets, &wanted, &held, 1).len(), 1, "{held:?}");
    assert_eq!(assign(&pair(6), &planets, &wanted, None), held, "stable");
}

#[test]
fn the_handout_keeps_each_character_within_its_colonies() {
    let planets = spread(&[1, 1, 1, 1]);
    let wanted = (0..4).map(|planet| (0, planet)).collect::<Vec<_>>();
    let held = assign(&pair(2), &planets, &wanted, None);

    for character in [0, 1] {
        assert_eq!(
            held.iter().filter(|owner| **owner == character).count(),
            2,
            "{held:?}"
        );
    }
}

#[test]
fn the_handout_never_puts_two_colonies_of_one_character_on_a_planet() {
    let planets = spread(&[1, 1]);
    let wanted = vec![(0, 0), (0, 0), (0, 1)];
    let held = assign(&pair(6), &planets, &wanted, None);

    assert_ne!(held[0], held[1], "{held:?}");
}

#[test]
fn the_plan_counts_each_characters_systems() {
    let planets = q3hs5()
        .into_iter()
        .enumerate()
        .map(|(index, planet)| in_system(planet, index as i64 + 1))
        .collect::<Vec<_>>();
    let result = plan(
        &scenario(vec![character(5), character(5)]),
        &planets,
        &market(),
    );

    assert_eq!(result.systems_by_character.len(), 2);
    for (character, count) in result.systems_by_character.iter().enumerate() {
        // Every planet is its own system here.
        let systems = result
            .colonies
            .iter()
            .filter(|colony| colony.character == character)
            .map(|colony| colony.planet_id)
            .collect::<BTreeSet<_>>();
        assert_eq!(*count as usize, systems.len(), "{result:?}");
    }
}

#[test]
fn an_unused_character_visits_no_systems() {
    let result = plan(&scenario(vec![character(4)]), &q3hs5(), &Prices::default());
    assert_eq!(result.systems_by_character, vec![0]);
}

/// Q-3HS5's planets spread over systems: `systems[i]` is planet i's.
fn q3hs5_over(systems: [i64; 4]) -> Vec<CandidatePlanet> {
    q3hs5()
        .into_iter()
        .zip(systems)
        .map(|(planet, system)| in_system(planet, system))
        .collect()
}

fn limited(characters: Vec<PlannerCharacter>, systems: u32) -> RankScenario {
    RankScenario {
        max_systems_per_character: Some(systems),
        ..scenario(characters)
    }
}

#[test]
fn one_system_per_character_keeps_a_character_in_one_system() {
    let planets = q3hs5_over([1, 1, 2, 2]);
    let free = plan(&scenario(vec![character(5)]), &planets, &market());
    assert_eq!(
        free.systems_by_character,
        vec![2],
        "the unlimited plan spreads: {free:#?}"
    );

    let one = plan(&limited(vec![character(5)], 1), &planets, &market());
    assert_eq!(one.systems_by_character, vec![1], "{one:#?}");
    assert!(!one.systems_over_limit);
    assert!(!free.systems_over_limit, "no limit, nothing to exceed");
    assert!(one.isk_per_month > 0.0);
    assert!(one.isk_per_month <= free.isk_per_month + 1.0);
}

#[test]
fn one_system_per_character_holds_across_groups() {
    let planets = q3hs5_over([1, 1, 2, 2]);
    let characters = vec![character(5), character(3), character(3)];
    let result = plan(&limited(characters, 1), &planets, &market());
    assert!(result.isk_per_month > 0.0);
    assert!(
        result.systems_by_character.iter().all(|count| *count <= 1),
        "{result:#?}"
    );
}

#[test]
fn two_systems_per_character_holds_over_three_systems() {
    let planets = q3hs5_over([1, 2, 2, 3]);
    let characters = vec![
        character(5),
        character(5),
        character(4),
        PlannerCharacter {
            interplanetary_consolidation: 5,
            command_center_upgrades: 3,
        },
    ];
    let result = plan(&limited(characters, 2), &planets, &market());
    assert!(result.isk_per_month > 0.0);
    assert!(
        result.systems_by_character.iter().all(|count| *count <= 2),
        "{result:#?}"
    );
}

#[test]
fn a_limited_plan_still_buys_factory_storage() {
    let only_robotics = prices(&[(ROBOTICS, 200_000.0)]);
    let mut long_hauls = limited(vec![character(5)], 1);
    long_hauls.effort.haul_days = 14;
    let result = plan(&long_hauls, &q3hs5(), &only_robotics);

    let factory = result
        .colonies
        .iter()
        .find(|colony| colony.role == ColonyRole::Factory)
        .expect("a factory colony");
    assert!(factory.layout.extra_storage > 0, "{factory:#?}");
}

#[test]
fn a_handout_that_cannot_meet_the_limit_still_places_every_colony() {
    // One character, colonies wanted in two systems, a limit of one.
    let planets = spread(&[1, 2]);
    let solo = vec![Group {
        characters: vec![0],
        colonies_each: 6,
        level: 4,
    }];
    let held = assign(&solo, &planets, &[(0, 0), (0, 1)], Some(1));
    assert_eq!(held, vec![0, 0]);
    assert!(over_limit(&[2], Some(1)));
    assert!(!over_limit(&[1, 0], Some(1)));
    assert!(!over_limit(&[3], None));
}

#[test]
fn a_branch_restarted_from_its_parent_matches_solving_it_from_scratch() {
    branches_match(Vec::new());
    branches_match(vec![any_amount(ROBOTICS), amount(WATER, 400.0)]);
}

fn branches_match(targets: Vec<PlannerTarget>) {
    let catalogue = catalogue();
    let scenario = RankScenario {
        targets,
        ..scenario(vec![character(5), character(5), character(4)])
    };
    let planets = q3hs5();
    let prices = market();
    let model = Model::new(&catalogue, &scenario, &planets, &prices);
    let mut bounds = model.bounds();
    let mut node = model.relaxation(&bounds).expect("the root is feasible");

    // Walk down the tree, alternating sides, as the search does.
    let mut branched = 0;
    for depth in 0..8 {
        let Some((index, value)) = bnb::most_fractional(&model.read(&node).counts) else {
            break;
        };
        let bound = if depth % 2 == 0 {
            bounds[index].1 = value.floor();
            Bound::AtMost(value.floor())
        } else {
            bounds[index].0 = value.ceil();
            Bound::AtLeast(value.ceil())
        };
        let restarted = node.branch(index, bound);
        let from_scratch = model.relax(&bounds);
        let (Some(restarted), Some(from_scratch)) = (restarted, from_scratch) else {
            panic!("{bound:?} at depth {depth} left one of the two infeasible");
        };
        let read = model.read(&restarted);
        let scale = from_scratch.objective.abs().max(1.0);
        assert!(
            (read.objective - from_scratch.objective).abs() <= 1e-6 * scale,
            "{bound:?} at depth {depth}: restarted {} vs from scratch {}",
            read.objective,
            from_scratch.objective
        );
        let (low, high) = bounds[index];
        assert!(
            read.counts[index] >= low - 1e-6 && read.counts[index] <= high + 1e-6,
            "{bound:?} at depth {depth}: count {} outside {low}..={high}",
            read.counts[index]
        );
        node = restarted;
        branched += 1;
    }
    assert!(branched >= 2, "only {branched} branches to compare");
}

#[test]
fn buying_never_plans_for_less_than_buying_nothing() {
    for haul_days in [1, 3, 7, 14] {
        let mut scenario = scenario(vec![character(5), character(5), character(4)]);
        scenario.effort.haul_days = haul_days;
        let without = plan(&scenario, &q3hs5(), &market());
        scenario.buy_intermediates = true;
        let with = plan(&scenario, &q3hs5(), &market());
        assert!(
            with.isk_per_month >= without.isk_per_month * BUYING_SHORTFALL,
            "{haul_days} days: {} buying, {} without",
            with.isk_per_month,
            without.isk_per_month
        );
    }
}

fn making(targets: Vec<PlannerTarget>, characters: Vec<PlannerCharacter>) -> RankScenario {
    RankScenario {
        targets,
        ..scenario(characters)
    }
}

fn outcomes(plan: &PiPlan) -> Vec<(i64, TargetOutcome)> {
    plan.targets
        .iter()
        .map(|target| (target.type_id, target.outcome))
        .collect()
}

/// The plan's ISK is what its targets made between them.
fn assert_isk_adds_up(plan: &PiPlan) {
    let total = plan
        .targets
        .iter()
        .map(|target| target.isk_per_month)
        .sum::<f64>();
    let money = plan.sales_per_month - plan.purchases_per_month - plan.customs_tax_per_month;
    assert!((plan.isk_per_month - money).abs() < 1.0, "{plan:#?}");
    assert!(
        (total - plan.isk_per_month).abs() < 1.0 + plan.sales_per_month * 1e-6,
        "{total} vs {}: {:#?}",
        plan.isk_per_month,
        plan.targets
    );
}

#[test]
fn every_target_is_made_when_one_earns_far_more() {
    let dear_water = prices(&[(WATER, 50_000.0), (ROBOTICS, 90_000.0)]);
    let result = plan(
        &making(
            vec![any_amount(ROBOTICS), any_amount(WATER)],
            vec![character(5), character(5)],
        ),
        &q3hs5(),
        &dear_water,
    );
    assert_eq!(
        outcomes(&result),
        [(ROBOTICS, TargetOutcome::Met), (WATER, TargetOutcome::Met)],
        "{:#?}",
        result.targets
    );
    // One factory's output each, and the rest goes to what pays.
    assert!(sold(&result, ROBOTICS) >= 3.0 * 0.995);
    assert!(sold(&result, WATER) > 400.0);
    assert!(result.targets.iter().all(|target| !target.explicit));
    assert_isk_adds_up(&result);
}

#[test]
fn a_target_that_loses_money_is_made_at_a_loss() {
    let cheap = prices(&[(MECHANICAL_PARTS, 1.0)]);
    let result = plan(
        &making(vec![any_amount(MECHANICAL_PARTS)], vec![character(5)]),
        &q3hs5(),
        &cheap,
    );
    assert_eq!(
        outcomes(&result),
        [(MECHANICAL_PARTS, TargetOutcome::Met)],
        "{result:#?}"
    );
    assert!(result.isk_per_month < 0.0);
    assert_isk_adds_up(&result);
    // No more than asked: every further unit loses more.
    assert!(sold(&result, MECHANICAL_PARTS) < 5.5);
}

#[test]
fn amounts_beyond_reach_fall_short_evenly() {
    // Robotics takes ten times the P1 of the other, and pays far less per P1.
    let result = plan(
        &making(
            vec![amount(REACTIVE_METALS, 6_000.0), amount(ROBOTICS, 60.0)],
            vec![character(5), character(5)],
        ),
        &q3hs5(),
        &prices(&[(REACTIVE_METALS, 5_000.0), (ROBOTICS, 1_000.0)]),
    );
    let shares = result
        .targets
        .iter()
        .map(|target| target.made_per_hour / target.wanted_per_hour)
        .collect::<Vec<_>>();
    assert!(result
        .targets
        .iter()
        .all(|target| target.outcome == TargetOutcome::Short && target.explicit));
    assert!(shares.iter().all(|share| *share > 0.05), "{shares:?}");
    assert!((shares[0] - shares[1]).abs() < 0.1, "{shares:?}");
    assert!(result.falls_short());
}

#[test]
fn amounts_hold_after_rounding_to_whole_factories() {
    let result = plan(
        &making(
            vec![amount(ROBOTICS, 5.0), amount(MECHANICAL_PARTS, 7.0)],
            vec![character(5), character(5), character(5)],
        ),
        &q3hs5(),
        &market(),
    );
    // Parts that go into Robotics don't count towards the parts asked for.
    assert!(sold(&result, MECHANICAL_PARTS) >= 7.0 * 0.995);
    assert!(sold(&result, ROBOTICS) >= 5.0 * 0.995);
    for target in &result.targets {
        assert!((target.made_per_hour - sold(&result, target.type_id)).abs() < 1e-9);
        assert_eq!(target.outcome, TargetOutcome::Met);
    }
    assert!(!result.falls_short());
    // The two share Reactive and Precious Metals.
    assert_isk_adds_up(&result);
}

#[test]
fn rounding_dust_still_counts_as_met() {
    assert_eq!(picks::outcome(99.5, 100.0), TargetOutcome::Met);
    assert_eq!(picks::outcome(99.4, 100.0), TargetOutcome::Short);
}

#[test]
fn a_target_is_never_bought_even_for_another_one() {
    let mut buying = making(
        vec![any_amount(ROBOTICS), any_amount(MECHANICAL_PARTS)],
        vec![character(5), character(5)],
    );
    buying.buy_intermediates = true;
    // Bought parts would be all but free.
    let mut cheap_parts = market();
    cheap_parts.best_sell.insert(MECHANICAL_PARTS, 0.01);
    cheap_parts.best_sell.insert(CONSUMER_ELECTRONICS, 0.01);
    let result = plan(&buying, &q3hs5(), &cheap_parts);
    let bought = result
        .flows
        .iter()
        .filter(|flow| flow.from == FlowEnd::Market)
        .map(|flow| flow.type_id)
        .collect::<BTreeSet<_>>();
    assert!(bought.contains(&CONSUMER_ELECTRONICS), "{bought:?}");
    assert!(!bought.contains(&MECHANICAL_PARTS), "{bought:?}");
    assert!(!result.falls_short(), "{:#?}", result.targets);
    assert_isk_adds_up(&result);
}

#[test]
fn a_target_nothing_can_make_is_reported_and_the_rest_still_planned() {
    let barren = vec![planet(
        BARREN_II,
        BARREN,
        &[(AQUEOUS_LIQUIDS, 60.0), (BASE_METALS, 60.0)],
    )];
    let mut scanned_only = making(
        vec![
            any_amount(ROBOTICS),
            any_amount(WATER),
            any_amount(MECHANICAL_PARTS),
        ],
        vec![character(5)],
    );
    scanned_only.estimate_unscanned = false;
    let result = plan(&scanned_only, &barren, &Prices::default());
    let noble = OutOfReach::NotScanned {
        type_id: NOBLE_METALS,
    };
    assert_eq!(
        outcomes(&result),
        [
            (ROBOTICS, TargetOutcome::Unreachable(noble)),
            (WATER, TargetOutcome::Met),
            (MECHANICAL_PARTS, TargetOutcome::Unreachable(noble)),
        ]
    );
    // Without a price it is still made, at the cost of its tax.
    let water = &result.targets[1];
    assert!(water.unpriced && water.isk_per_month < 0.0, "{water:?}");
    assert!(result.falls_short());
    assert_isk_adds_up(&result);

    // Nothing left to plan: an empty plan that still says why.
    scanned_only.targets = vec![any_amount(TOXIC_METALS)];
    let result = plan(&scanned_only, &barren, &market());
    assert!(result.colonies.is_empty());
    assert_eq!(
        outcomes(&result),
        [(
            TOXIC_METALS,
            TargetOutcome::Unreachable(OutOfReach::MissingResource {
                type_id: HEAVY_METALS
            })
        )]
    );
}

#[test]
fn buying_reaches_past_a_missing_resource() {
    let barren = vec![planet(
        BARREN_II,
        BARREN,
        &[(BASE_METALS, 60.0), (NOBLE_METALS, 60.0)],
    )];
    let buying = |targets: Vec<PlannerTarget>| RankScenario {
        buy_intermediates: true,
        ..making(targets, vec![character(5), character(5)])
    };
    let missing = TargetOutcome::Unreachable(OutOfReach::MissingResource {
        type_id: HEAVY_METALS,
    });
    let result = plan(&buying(vec![any_amount(ROBOTICS)]), &barren, &market());
    assert_eq!(outcomes(&result), [(ROBOTICS, TargetOutcome::Met)]);
    assert_isk_adds_up(&result);
    // Not when the only thing for sale is itself a target.
    let mut unsold = market();
    for input in [TOXIC_METALS, CHIRAL_STRUCTURES] {
        unsold.best_sell.remove(&input);
    }
    let result = plan(&buying(vec![any_amount(ROBOTICS)]), &barren, &unsold);
    assert_eq!(outcomes(&result), [(ROBOTICS, TargetOutcome::Met)]);
    let both = vec![any_amount(ROBOTICS), any_amount(CONSUMER_ELECTRONICS)];
    let result = plan(&buying(both), &barren, &unsold);
    assert_eq!(
        outcomes(&result),
        [(ROBOTICS, missing), (CONSUMER_ELECTRONICS, missing)]
    );
    // Nor when nothing is.
    unsold.best_sell.remove(&CONSUMER_ELECTRONICS);
    let result = plan(&buying(vec![any_amount(ROBOTICS)]), &barren, &unsold);
    assert_eq!(outcomes(&result), [(ROBOTICS, missing)]);
}

#[test]
fn a_p4_target_needs_a_planet_for_its_plant() {
    let p4 = |planets: &[CandidatePlanet]| {
        let scenario = making(
            vec![amount(MORTAR_APPLICATORS, 0.5)],
            vec![character(5), character(5)],
        );
        solve(&catalogue_with_p4(), &scenario, planets, &market()).expect("solves")
    };
    let made = p4(&q3hs5());
    assert_eq!(
        outcomes(&made),
        [(MORTAR_APPLICATORS, TargetOutcome::Met)],
        "{:#?}",
        made.targets
    );
    let plasma = q3hs5()
        .into_iter()
        .filter(|planet| planet.type_id == PLASMA)
        .collect::<Vec<_>>();
    assert_eq!(
        outcomes(&p4(&plasma)),
        [(
            MORTAR_APPLICATORS,
            TargetOutcome::Unreachable(OutOfReach::NoFactoryPlanet)
        )]
    );
}

#[test]
fn without_targets_a_plan_lists_none() {
    let result = plan(&scenario(vec![character(4)]), &q3hs5(), &market());
    assert!(result.targets.is_empty());
    assert!(!result.falls_short());
}
