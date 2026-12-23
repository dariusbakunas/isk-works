//! The products a player can pick, and the planets to use for the ones they
//! picked.

use std::collections::BTreeMap;

use iskworks_core::pi_planner::{
    recommend, CandidatePlanet, RecommendedFactory, RecommendedPlanet,
};
use iskworks_core::WorkspaceId;
use serde::Serialize;

use super::{
    candidates, fmt_f64, invalid, out_of_reach_reason, scenario, targets, NamedTypeDto,
    Neighbourhood, OutOfReachReasonDto, PiPlannerError, PiPlannerService, PlannerScenarioDto,
    YieldSourceDto,
};

/// A P1 to P4 product.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlannerProductDto {
    pub type_id: i64,
    pub name: String,
    pub tier: u8,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecommendationsDto {
    /// Every raw resource the targets need, in recipe order.
    pub resources: Vec<ResourcePlanetsDto>,
    pub factories: FactoryPlanetsDto,
    pub scan_first: Vec<ScanPlanetDto>,
    /// Targets nothing in range can make.
    pub unreachable: Vec<UnreachableTargetDto>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourcePlanetsDto {
    pub type_id: i64,
    pub name: String,
    /// Type ids of the targets that need it.
    pub needed_by: Vec<i64>,
    /// Best first.
    pub planets: Vec<RecommendedPlanetDto>,
}

/// A planet, as every list here names it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanetRefDto {
    pub planet_id: i64,
    pub planet_name: String,
    pub type_id: i64,
    pub type_name: String,
    pub system_id: i64,
    pub system_name: String,
    pub jumps: u8,
    pub contested: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecommendedPlanetDto {
    #[serde(flatten)]
    pub planet: PlanetRefDto,
    pub source: YieldSourceDto,
    /// The player's reading; both absent when the planet isn't scanned.
    pub density_pct: Option<String>,
    pub head_value: Option<String>,
    /// Scanned, and worse than an unscanned planet is assumed to be.
    pub below_default: bool,
    /// Per extractor head. An assumption when `source` is the default.
    pub units_per_hour_per_head: String,
    /// The other needed resources it has.
    pub also_has: Vec<NamedTypeDto>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FactoryPlanetsDto {
    /// For P2 and P3.
    pub any: Vec<FactoryPlanetDto>,
    /// For P4.
    pub high_tech: Vec<FactoryPlanetDto>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FactoryPlanetDto {
    #[serde(flatten)]
    pub planet: PlanetRefDto,
    /// 0.1 = 10 %.
    pub customs_rate: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanPlanetDto {
    #[serde(flatten)]
    pub planet: PlanetRefDto,
    /// The needed resources a scan here settles.
    pub resources: Vec<NamedTypeDto>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UnreachableTargetDto {
    pub type_id: i64,
    pub name: String,
    pub reason: OutOfReachReasonDto,
}

fn planet_refs(
    area: &Neighbourhood,
    candidates: &[CandidatePlanet],
    type_names: &BTreeMap<i64, String>,
) -> BTreeMap<i64, PlanetRefDto> {
    candidates
        .iter()
        .map(|planet| {
            let dto = PlanetRefDto {
                planet_id: planet.planet_id,
                planet_name: area.planet_name(planet.planet_id),
                type_id: planet.type_id,
                type_name: type_names.get(&planet.type_id).cloned().unwrap_or_default(),
                system_id: planet.system_id,
                system_name: area
                    .system(planet.system_id)
                    .map(|system| system.name.clone())
                    .unwrap_or_default(),
                jumps: planet.jumps,
                contested: planet.contested,
            };
            (planet.planet_id, dto)
        })
        .collect()
}

impl PiPlannerService {
    /// Every P1 to P4 product, by tier, then name.
    pub async fn products(&self) -> Result<Vec<PlannerProductDto>, PiPlannerError> {
        let catalogue = self.catalogue().await?;
        let mut products = catalogue
            .catalogue
            .recipes()
            .map(|recipe| PlannerProductDto {
                type_id: recipe.output_type_id,
                name: catalogue.name(recipe.output_type_id),
                tier: recipe.tier,
            })
            .collect::<Vec<_>>();
        products.sort_by(|a, b| a.tier.cmp(&b.tier).then_with(|| a.name.cmp(&b.name)));
        Ok(products)
    }

    /// The planets in range to use for the scenario's targets. Needs no
    /// prices and no readings.
    pub async fn recommend(
        &self,
        workspace_id: WorkspaceId,
        request: PlannerScenarioDto,
    ) -> Result<RecommendationsDto, PiPlannerError> {
        let mut scenario = scenario(&request)?;
        let catalogue = self.catalogue().await?;
        scenario.targets = targets(&request, &catalogue.catalogue)?;
        if scenario.targets.is_empty() {
            return Err(invalid("targets must name at least one product"));
        }
        let area = self
            .neighbourhood(workspace_id, request.home_system_id, request.radius)
            .await?;
        let candidates = candidates(&area);
        let refs = planet_refs(&area, &candidates, &self.planet_type_names(&area).await?);
        let named = |type_ids: Vec<i64>| {
            type_ids
                .into_iter()
                .map(|type_id| NamedTypeDto {
                    type_id,
                    name: catalogue.name(type_id),
                })
                .collect::<Vec<_>>()
        };
        let planet = |resource: i64, found: RecommendedPlanet| {
            let source = YieldSourceDto::from(found.estimate.source);
            let reading = area.densities.get(&(found.planet_id, resource));
            Some(RecommendedPlanetDto {
                planet: refs.get(&found.planet_id)?.clone(),
                source,
                density_pct: reading.and_then(|entry| entry.density_pct).map(super::fmt),
                head_value: reading.and_then(|entry| entry.head_value).map(super::fmt),
                below_default: found.below_default,
                units_per_hour_per_head: fmt_f64(found.estimate.units_per_hour_per_head, 2),
                also_has: named(found.also_has),
            })
        };
        let factories = |found: Vec<RecommendedFactory>| {
            found
                .into_iter()
                .filter_map(|factory| {
                    Some(FactoryPlanetDto {
                        planet: refs.get(&factory.planet_id)?.clone(),
                        customs_rate: fmt_f64(factory.customs_rate, 4),
                    })
                })
                .collect::<Vec<_>>()
        };

        let found = recommend(&catalogue.catalogue, &scenario, &candidates);
        Ok(RecommendationsDto {
            resources: found
                .resources
                .into_iter()
                .map(|entry| ResourcePlanetsDto {
                    type_id: entry.resource_type_id,
                    name: catalogue.name(entry.resource_type_id),
                    needed_by: entry.needed_by,
                    planets: entry
                        .planets
                        .into_iter()
                        .filter_map(|found| planet(entry.resource_type_id, found))
                        .collect(),
                })
                .collect(),
            factories: FactoryPlanetsDto {
                any: factories(found.factories),
                high_tech: factories(found.high_tech_factories),
            },
            scan_first: found
                .scan_first
                .into_iter()
                .filter_map(|scan| {
                    Some(ScanPlanetDto {
                        planet: refs.get(&scan.planet_id)?.clone(),
                        resources: named(scan.resources),
                    })
                })
                .collect(),
            unreachable: found
                .unreachable
                .into_iter()
                .map(|(type_id, reason)| UnreachableTargetDto {
                    type_id,
                    name: catalogue.name(type_id),
                    reason: out_of_reach_reason(&catalogue, &reason),
                })
                .collect(),
        })
    }
}
