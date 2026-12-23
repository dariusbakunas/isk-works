use super::super::effort::EffortSettings;
use super::super::fixtures::*;
use super::super::rank::{PlannerCharacter, PlannerTarget};
use super::super::yields::{DensityEntry, YieldSource};
use super::*;

fn scenario(targets: &[i64]) -> RankScenario {
    RankScenario {
        characters: vec![PlannerCharacter {
            interplanetary_consolidation: 4,
            command_center_upgrades: 4,
        }],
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
        // Recommendations list unscanned planets all the same.
        estimate_unscanned: false,
        targets: targets
            .iter()
            .map(|type_id| PlannerTarget {
                type_id: *type_id,
                units_per_hour: None,
            })
            .collect(),
    }
}

fn run(targets: &[i64], planets: &[CandidatePlanet]) -> Recommendations {
    recommend(&catalogue(), &scenario(targets), planets)
}

fn unscanned() -> Vec<CandidatePlanet> {
    q3hs5()
        .into_iter()
        .map(|planet| CandidatePlanet {
            densities: BTreeMap::new(),
            ..planet
        })
        .collect()
}

/// The planets listed for `resource`.
fn listed(result: &Recommendations, resource: i64) -> Vec<i64> {
    result
        .resources
        .iter()
        .find(|entry| entry.resource_type_id == resource)
        .unwrap_or_else(|| panic!("{resource} is not needed: {result:#?}"))
        .planets
        .iter()
        .map(|planet| planet.planet_id)
        .collect()
}

fn factories(list: &[RecommendedFactory]) -> Vec<i64> {
    list.iter().map(|planet| planet.planet_id).collect()
}

#[test]
fn a_product_needs_the_raw_resources_of_its_whole_chain() {
    let needs = |targets: &[i64]| {
        run(targets, &q3hs5())
            .resources
            .into_iter()
            .map(|entry| (entry.resource_type_id, entry.needed_by))
            .collect::<Vec<_>>()
    };
    let robotics = || vec![ROBOTICS];
    assert_eq!(
        needs(&[ROBOTICS]),
        [
            (BASE_METALS, robotics()),
            (NOBLE_METALS, robotics()),
            (HEAVY_METALS, robotics()),
            (NON_CS_CRYSTALS, robotics()),
        ]
    );
    let both = || vec![MECHANICAL_PARTS, ROBOTICS];
    assert_eq!(
        needs(&[MECHANICAL_PARTS, ROBOTICS]),
        [
            (BASE_METALS, both()),
            (NOBLE_METALS, both()),
            (HEAVY_METALS, robotics()),
            (NON_CS_CRYSTALS, robotics()),
        ]
    );
    assert_eq!(needs(&[WATER]), [(AQUEOUS_LIQUIDS, vec![WATER])]);
    assert!(needs(&[]).is_empty());
}

#[test]
fn scanned_planets_come_best_first_with_what_else_they_have() {
    let result = run(&[ROBOTICS], &q3hs5());
    assert_eq!(
        listed(&result, BASE_METALS),
        [BARREN_IV, BARREN_II, LAVA_I, PLASMA_IX]
    );
    let best = &result.resources[0].planets[0];
    assert_eq!(best.estimate.source, YieldSource::Scanned);
    assert!(best.estimate.units_per_hour_per_head > 0.0);
    assert_eq!(best.also_has, [NOBLE_METALS]);
}

#[test]
fn a_head_value_and_a_density_compare_by_yield() {
    let mut planets = q3hs5();
    let barren = planets
        .iter_mut()
        .find(|planet| planet.planet_id == BARREN_II)
        .unwrap();
    barren.densities.insert(
        BASE_METALS,
        DensityEntry {
            density_pct: None,
            head_value: Some(63.0 * HEAD_VALUE_PER_DENSITY_PCT),
        },
    );
    let result = run(&[ROBOTICS], &planets);
    assert_eq!(listed(&result, BASE_METALS)[..2], [BARREN_II, BARREN_IV]);
    assert_eq!(
        result.resources[0].planets[0].estimate.source,
        YieldSource::HeadValue
    );
}

#[test]
fn an_unscanned_planet_sits_between_good_and_poor_readings() {
    // Nullsec assumes 25 % for a resource nobody has scanned.
    let planets = [
        planet(1, BARREN, &[(BASE_METALS, 24.0)]),
        planet(2, BARREN, &[]),
        planet(3, BARREN, &[(BASE_METALS, 25.0)]),
    ];
    let result = run(&[REACTIVE_METALS], &planets);
    assert_eq!(listed(&result, BASE_METALS), [3, 2, 1]);
    let below = result.resources[0]
        .planets
        .iter()
        .map(|planet| planet.below_default)
        .collect::<Vec<_>>();
    assert_eq!(below, [false, false, true]);
}

#[test]
fn unscanned_planets_order_by_contest_then_coverage_then_distance() {
    let at = |id, type_id, jumps| CandidatePlanet {
        jumps,
        ..planet(id, type_id, &[])
    };
    let planets = [
        CandidatePlanet {
            contested: true,
            ..at(1, PLASMA, 0)
        },
        at(2, BARREN, 1),
        at(4, BARREN, 0),
        at(3, BARREN, 0),
        // All four of Robotics' resources, though further away.
        at(5, PLASMA, 2),
    ];
    let result = run(&[ROBOTICS], &planets);
    assert_eq!(listed(&result, BASE_METALS), [5, 3, 4, 2, 1]);
}

#[test]
fn at_most_five_planets_are_listed_and_only_ones_that_can_be_colonised() {
    let mut planets = (1..=7)
        .map(|id| planet(id, BARREN, &[]))
        .collect::<Vec<_>>();
    planets.push(planet(0, SHATTERED, &[(BASE_METALS, 90.0)]));
    let result = run(&[MECHANICAL_PARTS], &planets);
    assert_eq!(listed(&result, BASE_METALS), [1, 2, 3, 4, 5]);
    assert_eq!(factories(&result.factories), [1, 2, 3, 4, 5]);
}

#[test]
fn factory_planets_order_by_tax_then_distance() {
    let planets = [
        planet(1, BARREN, &[]),
        CandidatePlanet {
            jumps: 1,
            ..planet(2, LAVA, &[])
        },
        CandidatePlanet {
            customs_rate: Some(0.05),
            jumps: 2,
            ..planet(3, PLASMA, &[])
        },
    ];
    let result = run(&[ROBOTICS], &planets);
    assert_eq!(factories(&result.factories), [3, 1, 2]);
    assert_eq!(result.factories[0].customs_rate, 0.05);
    assert_eq!(result.factories[1].customs_rate, 0.1);
    assert!(result.high_tech_factories.is_empty());
    // A P1 is refined where it is extracted.
    assert!(run(&[WATER], &planets).factories.is_empty());
}

#[test]
fn a_p4_lists_the_planets_that_can_host_its_plant() {
    let result = recommend(
        &catalogue_with_p4(),
        &scenario(&[MORTAR_APPLICATORS]),
        &q3hs5(),
    );
    assert_eq!(
        factories(&result.high_tech_factories),
        [BARREN_II, BARREN_IV]
    );
    assert_eq!(
        factories(&result.factories),
        [LAVA_I, BARREN_II, BARREN_IV, PLASMA_IX]
    );
}

fn scans(result: &Recommendations) -> Vec<(i64, Vec<i64>)> {
    result
        .scan_first
        .iter()
        .map(|scan| (scan.planet_id, scan.resources.clone()))
        .collect()
}

#[test]
fn scan_first_covers_every_resource_with_few_planets() {
    assert_eq!(
        scans(&run(&[ROBOTICS, WATER], &unscanned())),
        [
            (
                PLASMA_IX,
                vec![BASE_METALS, NOBLE_METALS, HEAVY_METALS, NON_CS_CRYSTALS]
            ),
            (BARREN_II, vec![AQUEOUS_LIQUIDS]),
        ]
    );
}

#[test]
fn scan_first_skips_what_a_good_reading_settles() {
    assert!(run(&[ROBOTICS], &q3hs5()).scan_first.is_empty());
    // A poor reading settles nothing: the next planet may be better.
    let planets = [
        planet(1, BARREN, &[(BASE_METALS, 10.0), (NOBLE_METALS, 60.0)]),
        planet(2, PLASMA, &[]),
    ];
    assert_eq!(
        scans(&run(&[MECHANICAL_PARTS], &planets)),
        [(2, vec![BASE_METALS])]
    );
    // With nowhere else to look, there is nothing to scan.
    assert!(run(&[MECHANICAL_PARTS], &planets[..1])
        .scan_first
        .is_empty());
}

#[test]
fn scan_first_ties_go_to_uncontested_then_the_same_system_then_nearest() {
    let barren = |id, system, jumps| CandidatePlanet {
        jumps,
        ..in_system(planet(id, BARREN, &[]), system)
    };
    let lava = |id, system, jumps| CandidatePlanet {
        jumps,
        ..in_system(planet(id, LAVA, &[]), system)
    };
    // Lava settles three of the four resources, so it comes first; only a
    // Barren planet has the fourth, Noble Metals.
    let planets = [
        CandidatePlanet {
            contested: true,
            ..lava(1, 10, 0)
        },
        lava(2, 20, 0),
        lava(3, 30, 1),
        CandidatePlanet {
            contested: true,
            ..barren(4, 10, 0)
        },
    ];
    let with = |extra: CandidatePlanet| {
        let mut planets = planets.to_vec();
        planets.push(extra);
        scans(&run(&[ROBOTICS], &planets))
            .into_iter()
            .map(|(planet, _)| planet)
            .collect::<Vec<_>>()
    };
    // Lava 2 is uncontested and nearer than Lava 3; then the uncontested
    // Barren, though it is further away.
    assert_eq!(with(barren(5, 30, 2)), [2, 5]);

    // Two Barren planets settle Noble Metals equally: the one in a system
    // already on the list wins over a nearer one.
    let planets = [lava(1, 10, 1), barren(2, 20, 0), barren(3, 10, 1)];
    let order = scans(&run(&[ROBOTICS], &planets));
    assert_eq!(order[1].0, 3, "{order:?}");
}

#[test]
fn a_product_nothing_in_range_can_make_says_why() {
    let barren = [planet(1, BARREN, &[])];
    let result = run(&[ROBOTICS, WATER], &barren);
    assert_eq!(
        result.unreachable,
        [(
            ROBOTICS,
            OutOfReach::MissingResource {
                type_id: HEAVY_METALS
            }
        )]
    );
    assert!(listed(&result, HEAVY_METALS).is_empty());
    assert_eq!(listed(&result, AQUEOUS_LIQUIDS), [1]);

    let plasma = [planet(1, PLASMA, &[])];
    let result = recommend(
        &catalogue_with_p4(),
        &scenario(&[MORTAR_APPLICATORS]),
        &plasma,
    );
    assert_eq!(
        result.unreachable,
        [(MORTAR_APPLICATORS, OutOfReach::NoFactoryPlanet)]
    );
    assert!(run(&[ROBOTICS], &q3hs5()).unreachable.is_empty());
}

#[test]
fn buying_reaches_past_a_missing_resource_unless_the_input_is_picked_too() {
    let barren = [planet(1, BARREN, &[])];
    let reasons = |targets: &[i64]| {
        let buying = RankScenario {
            buy_intermediates: true,
            ..scenario(targets)
        };
        recommend(&catalogue(), &buying, &barren).unreachable
    };
    let missing = |target| {
        (
            target,
            OutOfReach::MissingResource {
                type_id: HEAVY_METALS,
            },
        )
    };
    assert!(reasons(&[ROBOTICS]).is_empty());
    // Raw resources are never bought.
    assert_eq!(reasons(&[TOXIC_METALS]), [missing(TOXIC_METALS)]);
    // Neither is a picked product, not even for another one.
    assert_eq!(
        reasons(&[CONSUMER_ELECTRONICS, TOXIC_METALS]),
        [missing(CONSUMER_ELECTRONICS), missing(TOXIC_METALS)]
    );
}
