//! `get_planets`: the user's Planetary Interaction colonies, and the plans
//! they saved for new ones.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use chrono::{DateTime, Utc};
use iskworks_app::{register_price_demand, PlanetDto, PlanetaryCharacterDto, SavedPlanSummaryDto};
use iskworks_core::planetary::PlanetProblem;
use iskworks_core::{
    is_source_stale, CharacterSourceKind, MarketError, MarketRefreshState, MarketRepository,
    MarketScope, WorkspaceId,
};
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::default_market;
use crate::mcp::response::{
    is_old_price, isk, limit, percent, pick_character, shortened, Answer, Page, ToolFailure,
};
use crate::mcp::McpServer;
use crate::workspace_context;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) enum View {
    /// The colonies in game.
    #[default]
    Colonies,
    /// Plans saved in the PI Planner, the last changed first.
    Plans,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
enum Problem {
    /// At least one extractor has stopped.
    ExtractorsExpired,
    /// A storage building is at least 90% full.
    StorageFull,
    /// A factory input is used up.
    InputsRanOut,
    /// An extractor stops within 24 hours.
    ExtractorsExpiringSoon,
    /// A factory input runs out within 24 hours.
    InputsRunningLow,
}

impl From<PlanetProblem> for Problem {
    fn from(problem: PlanetProblem) -> Self {
        match problem {
            PlanetProblem::ExtractorsExpired => Self::ExtractorsExpired,
            PlanetProblem::StorageFull => Self::StorageFull,
            PlanetProblem::InputsRanOut => Self::InputsRanOut,
            PlanetProblem::ExtractorsExpiringSoon => Self::ExtractorsExpiringSoon,
            PlanetProblem::InputsRunningLow => Self::InputsRunningLow,
        }
    }
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct GetPlanetsArgs {
    /// Default `colonies`.
    #[serde(default)]
    pub(crate) view: View,
    /// Only this character's colonies. The name, in any case.
    pub(crate) character: Option<String>,
    /// True for only the colonies with a problem.
    #[serde(default)]
    pub(crate) needs_attention: bool,
    /// How many colonies or plans to return, 1 to 50. Default 20.
    pub(crate) limit: Option<u32>,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Planets {
    /// With view `colonies`.
    colonies: Option<Colonies>,
    /// With view `plans`.
    plans: Option<Page<PlanRow>>,
}

/// The totals count every matching colony, also those left out by `limit`.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct Colonies {
    /// What the exports would sell for in 30 days at the best buy order,
    /// before taxes, if the colonies kept running. Counts only exports with a
    /// price that the user hasn't excluded.
    isk_per_month: String,
    /// The market it is priced at.
    priced_at: Option<String>,
    /// When the price checked longest ago was checked.
    oldest_price_at: Option<DateTime<Utc>>,
    /// How many colonies have each problem.
    problems: ProblemCounts,
    /// The next extractor to stop.
    next_extractor_expiry: Option<NextExpiry>,
    planets: Page<PlanetRow>,
}

#[derive(Debug, Default, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct ProblemCounts {
    extractors_expired: usize,
    storage_full: usize,
    inputs_ran_out: usize,
    extractors_expiring_soon: usize,
    inputs_running_low: usize,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct NextExpiry {
    character: String,
    planet: String,
    at: DateTime<Utc>,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PlanetRow {
    planet: String,
    planet_type: String,
    system: Option<String>,
    character: String,
    problems: Vec<Problem>,
    /// When the next extractor that still runs stops. Exact.
    next_extractor_expiry: Option<DateTime<Utc>>,
    isk_per_month: String,
    extractors: Vec<Extractor>,
    /// What the colony makes beyond its own needs.
    exports: Vec<Export>,
    /// What its factories need brought in.
    inputs: Vec<Input>,
    /// How full the fullest storage building was at `lastUpdate`.
    fullest_storage_percent: Option<f64>,
    /// What was in storage at `lastUpdate`, at the best buy order.
    stored_value: String,
    /// When the owner last opened the colony in game. Everything in storage
    /// is as of then.
    last_update: DateTime<Utc>,
    /// When ISK Works last loaded the colony from EVE. Anything the owner did
    /// since then, such as restarting extractors, is missing.
    synced_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct Extractor {
    item: String,
    /// Average over its program.
    units_per_hour: String,
    /// Exact. In the past when it has stopped.
    expires_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct Export {
    item: String,
    units_per_hour: String,
    /// Null without a buy order.
    isk_per_month: Option<String>,
    /// The user left it out of the totals.
    excluded: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct Input {
    item: String,
    units_per_hour: String,
    /// Estimated from the stock at `lastUpdate`.
    runs_out_at: DateTime<Utc>,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PlanRow {
    name: String,
    home_system: Option<String>,
    colonies: i32,
    /// How many of them the user has ticked off as set up.
    colonies_set_up: i32,
    /// At the prices of `pricesFrom`. It doesn't follow the market.
    isk_per_month_when_saved: String,
    prices_from: Option<DateTime<Utc>>,
    updated_at: DateTime<Utc>,
}

#[tool_router(router = planets_router, vis = "pub(crate)")]
impl McpServer {
    #[tool(
        name = "get_planets",
        description = "The user's Planetary Interaction: colonies with what they extract, make and \
                       need, and their problems, the most urgent first; or the plans saved for new \
                       colonies. EVE updates a colony only when its owner opens it in game, so \
                       storage is as of each colony's lastUpdate and input run-out times are \
                       estimates from then. Extractor expiry times are exact, unless the owner \
                       restarted the extractors after syncedAt.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn get_planets(
        &self,
        Parameters(args): Parameters<GetPlanetsArgs>,
    ) -> Result<Json<Answer<Planets>>, ToolFailure> {
        let now = Utc::now();
        let (workspace_id, _) = workspace_context(&self.state).await?;
        if args.view == View::Plans {
            check_plans_args(&args)?;
            let plans = self
                .state
                .pi_saved_plans_service()?
                .saved_plans(workspace_id)
                .await?;
            return Ok(Json(plans_answer(plans, &args, now)?));
        }
        let (scope, market_name) = default_market(&self.state, workspace_id).await?;
        let characters = self
            .state
            .planetary_service()?
            .overview(workspace_id, scope)
            .await?
            .characters;
        // The page registers coverage and fetches; this only asks the worker.
        let market = self.state.market_repository()?;
        let checked = check_prices(&*market, workspace_id, scope, &characters, now).await?;
        Ok(Json(colonies_answer(
            characters,
            &checked,
            market_name,
            &args,
            now,
        )?))
    }
}

/// When each exported item's price was last checked; without an entry, never.
type Checked = HashMap<i64, DateTime<Utc>>;

/// Also asks for the prices that are missing or old.
async fn check_prices(
    market: &dyn MarketRepository,
    workspace_id: WorkspaceId,
    scope: MarketScope,
    characters: &[PlanetaryCharacterDto],
    now: DateTime<Utc>,
) -> Result<Checked, MarketError> {
    let exports: BTreeMap<i64, &str> = characters
        .iter()
        .flat_map(|character| &character.planets)
        .flat_map(|planet| &planet.exports)
        .map(|export| (export.type_id, export.name.as_str()))
        .collect();
    let mut checked = Checked::new();
    // One by one, since a set only has its newest time. Each is a lookup by
    // key, and the game has about 80 planetary commodities.
    for type_id in exports.keys() {
        if let Some(at) = market
            .item_freshness(workspace_id, scope, &[*type_id])
            .await?
        {
            checked.insert(*type_id, at);
        }
    }
    let wanted: BTreeSet<i64> = exports
        .keys()
        .copied()
        .filter(|type_id| needs_price(&checked, *type_id, now))
        .collect();
    let names = exports
        .into_iter()
        .map(|(type_id, name)| (type_id, name.to_string()))
        .collect();
    if let Err(error) =
        register_price_demand(market, workspace_id, scope, &wanted, &names, now).await
    {
        tracing::warn!(%error, "could not ask for the prices of planetary exports");
    }
    Ok(checked)
}

fn needs_price(checked: &Checked, type_id: i64, now: DateTime<Utc>) -> bool {
    checked
        .get(&type_id)
        .is_none_or(|checked_at| is_old_price(*checked_at, now))
}

fn check_plans_args(args: &GetPlanetsArgs) -> Result<(), ToolFailure> {
    if args.character.is_some() || args.needs_attention {
        return Err(ToolFailure::invalid(
            "character and needsAttention only work with view colonies.",
        ));
    }
    Ok(())
}

fn plans_answer(
    plans: Vec<SavedPlanSummaryDto>,
    args: &GetPlanetsArgs,
    now: DateTime<Utc>,
) -> Result<Answer<Planets>, ToolFailure> {
    let rows = plans
        .into_iter()
        .map(|plan| PlanRow {
            name: plan.name,
            home_system: plan.home_system_name,
            colonies: plan.colonies,
            colonies_set_up: plan.set_up,
            isk_per_month_when_saved: isk(decimal(&plan.isk_per_month)),
            prices_from: plan.price_observed_at,
            updated_at: plan.updated_at,
        })
        .collect();
    Ok(Answer {
        as_of: now,
        data: Planets {
            colonies: None,
            plans: Some(Page::first(rows, limit(args.limit)?)),
        },
        notes: Vec::new(),
    })
}

fn colonies_answer(
    mut characters: Vec<PlanetaryCharacterDto>,
    checked: &Checked,
    priced_at: Option<String>,
    args: &GetPlanetsArgs,
    now: DateTime<Utc>,
) -> Result<Answer<Planets>, ToolFailure> {
    let limit = limit(args.limit)?;
    if let Some(wanted) = &args.character {
        let names = characters.iter().map(|c| c.name.as_str()).collect();
        let name = pick_character(wanted, names)?.to_string();
        characters.retain(|character| character.name == name);
    }
    let mut notes = character_notes(&characters, now);
    let synced: HashMap<String, Option<DateTime<Utc>>> = characters
        .iter()
        .map(|character| (character.name.clone(), character.sync.observed_at))
        .collect();

    let mut planets: Vec<(&str, &PlanetDto)> = characters
        .iter()
        .flat_map(|c| c.planets.iter().map(|planet| (c.name.as_str(), planet)))
        .filter(|(_, planet)| !args.needs_attention || !planet.problems.is_empty())
        .collect();
    planets.sort_by_key(|(_, planet)| {
        let next = next_to_run_out(planet, now);
        (
            Reverse(planet.attention),
            next.is_none(),
            next,
            planet.name.clone(),
        )
    });
    notes.extend(price_notes(&planets, checked, now));

    let mut problems = ProblemCounts::default();
    for problem in planets.iter().flat_map(|(_, planet)| &planet.problems) {
        *match problem {
            PlanetProblem::ExtractorsExpired => &mut problems.extractors_expired,
            PlanetProblem::StorageFull => &mut problems.storage_full,
            PlanetProblem::InputsRanOut => &mut problems.inputs_ran_out,
            PlanetProblem::ExtractorsExpiringSoon => &mut problems.extractors_expiring_soon,
            PlanetProblem::InputsRunningLow => &mut problems.inputs_running_low,
        } += 1;
    }
    let next_extractor_expiry = planets
        .iter()
        .filter_map(|(character, planet)| Some((next_expiry(planet, now)?, character, planet)))
        .min_by_key(|(at, _, _)| *at)
        .map(|(at, character, planet)| NextExpiry {
            character: (*character).to_string(),
            planet: planet.name.clone(),
            at,
        });
    let total: Decimal = planets
        .iter()
        .map(|(_, planet)| decimal(&planet.isk_per_month))
        .sum();
    let oldest_price_at = planets
        .iter()
        .flat_map(|(_, planet)| &planet.exports)
        .filter(|export| export.isk_per_month.is_some() && !export.excluded)
        .filter_map(|export| checked.get(&export.type_id).copied())
        .min();
    let page = Page::first(planets, limit);
    Ok(Answer {
        as_of: now,
        data: Planets {
            colonies: Some(Colonies {
                isk_per_month: isk(total),
                priced_at,
                oldest_price_at,
                problems,
                next_extractor_expiry,
                planets: Page {
                    total: page.total,
                    returned: page.returned,
                    items: page
                        .items
                        .into_iter()
                        .map(|(character, planet)| {
                            let synced_at = synced.get(character).copied().flatten();
                            row(character, planet, synced_at, now)
                        })
                        .collect(),
                },
            }),
            plans: None,
        },
        notes,
    })
}

/// Says whose colonies can't be seen, so that none is never taken for no
/// colonies, and whose are out of date.
fn character_notes(characters: &[PlanetaryCharacterDto], now: DateTime<Utc>) -> Vec<String> {
    if characters.is_empty() {
        return vec!["No characters are connected.".to_string()];
    }
    let (mut denied, mut unreadable, mut unsynced) = (vec![], vec![], vec![]);
    let (mut failed, mut stale) = (vec![], vec![]);
    let (mut oldest_failed, mut oldest_stale) = (now, now);
    for character in characters {
        let group = if !character.scope_granted {
            &mut denied
        } else if character.unreadable {
            &mut unreadable
        } else if let Some(synced_at) = character.sync.observed_at {
            if character.sync.refresh_state == MarketRefreshState::Failed {
                oldest_failed = oldest_failed.min(synced_at);
                &mut failed
            } else if is_source_stale(CharacterSourceKind::Planets, synced_at, now) {
                oldest_stale = oldest_stale.min(synced_at);
                &mut stale
            } else {
                continue;
            }
        } else {
            &mut unsynced
        };
        group.push(character.name.as_str());
    }
    let about = |names: Vec<&str>, text: &str| {
        (!names.is_empty()).then(|| text.replace("{}", &shortened(names)))
    };
    [
        about(
            denied,
            "ISK Works has no permission to read the colonies of {}, so it can't say whether there \
             are any. The user can grant it by reconnecting the character.",
        ),
        about(
            unreadable,
            "The colonies of {} could not be read, so they are missing here.",
        ),
        about(
            unsynced,
            "The colonies of {} haven't been loaded from EVE yet, so they are missing here.",
        ),
        about(
            failed,
            &format!(
                "The last update of the colonies of {{}} from EVE failed, so changes made in game \
                 since the one before are missing. The oldest data is from {}.",
                oldest_failed.format("%Y-%m-%d %H:%M UTC")
            ),
        ),
        about(
            stale,
            &format!(
                "The colonies of {{}} were last loaded from EVE over an hour ago, the oldest at {}. \
                 Changes made in game since then are missing, such as extractors the user restarted.",
                oldest_stale.format("%Y-%m-%d %H:%M UTC")
            ),
        ),
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn price_notes(
    planets: &[(&str, &PlanetDto)],
    checked: &Checked,
    now: DateTime<Utc>,
) -> Vec<String> {
    let exports = || {
        planets
            .iter()
            .flat_map(|(_, planet)| &planet.exports)
            .filter(|export| !export.excluded)
    };
    let mut notes = Vec::new();
    let unpriced: BTreeSet<&str> = exports()
        .filter(|export| export.isk_per_month.is_none())
        .map(|export| export.name.as_str())
        .collect();
    if !unpriced.is_empty() {
        notes.push(format!(
            "iskPerMonth leaves out exports without a buy price: {}.",
            shortened(unpriced)
        ));
    }
    let old: BTreeSet<&str> = exports()
        .filter(|export| export.isk_per_month.is_some())
        .filter(|export| needs_price(checked, export.type_id, now))
        .map(|export| export.name.as_str())
        .collect();
    if !old.is_empty() {
        notes.push(format!(
            "These prices are over a day old: {}.",
            shortened(old)
        ));
    }
    if exports().any(|export| needs_price(checked, export.type_id, now)) {
        notes.push(
            "ISK Works will refresh missing and old prices; ask again in a few minutes."
                .to_string(),
        );
    }
    notes
}

fn next_expiry(planet: &PlanetDto, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    planet
        .extractors
        .iter()
        .filter_map(|extractor| extractor.expires_at)
        .filter(|at| *at > now)
        .min()
}

/// The next extractor to stop or input to run out.
fn next_to_run_out(planet: &PlanetDto, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    planet
        .imports
        .iter()
        .map(|import| import.depletes_at)
        .filter(|at| *at > now)
        .chain(next_expiry(planet, now))
        .min()
}

fn row(
    character: &str,
    planet: &PlanetDto,
    synced_at: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
) -> PlanetRow {
    PlanetRow {
        planet: planet.name.clone(),
        planet_type: planet.planet_type.clone(),
        system: planet.solar_system_name.clone(),
        character: character.to_string(),
        problems: planet.problems.iter().copied().map(Into::into).collect(),
        next_extractor_expiry: next_expiry(planet, now),
        isk_per_month: isk(decimal(&planet.isk_per_month)),
        extractors: planet
            .extractors
            .iter()
            .map(|extractor| Extractor {
                item: extractor.product_name.clone(),
                units_per_hour: extractor.units_per_hour.clone(),
                expires_at: extractor.expires_at,
            })
            .collect(),
        exports: planet
            .exports
            .iter()
            .map(|export| Export {
                item: export.name.clone(),
                units_per_hour: export.units_per_hour.clone(),
                isk_per_month: export.isk_per_month.as_deref().map(decimal).map(isk),
                excluded: export.excluded,
            })
            .collect(),
        inputs: planet
            .imports
            .iter()
            .map(|import| Input {
                item: import.name.clone(),
                units_per_hour: import.qty_per_hour.clone(),
                runs_out_at: import.depletes_at,
            })
            .collect(),
        fullest_storage_percent: planet
            .storage
            .iter()
            .map(|storage| decimal(&storage.fill_percent))
            .max()
            .and_then(percent),
        stored_value: isk(planet
            .storage
            .iter()
            .map(|storage| decimal(&storage.value))
            .sum()),
        last_update: planet.last_update,
        synced_at,
    }
}

/// The services hand out decimals as text.
fn decimal(text: &str) -> Decimal {
    text.parse().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use async_trait::async_trait;
    use chrono::Duration;
    use iskworks_app::{ExportDto, ExtractorDto, ImportDto, PlanetarySyncDto, StorageDto};
    use iskworks_core::planetary::{Attention, StorageKind};
    use iskworks_core::{ConnectedCharacterId, MarketCoverageRegistration};
    use serde_json::{json, Value};
    use uuid::Uuid;

    use super::*;

    fn now() -> DateTime<Utc> {
        "2027-01-02T12:00:00Z".parse().unwrap()
    }

    fn args(value: Value) -> GetPlanetsArgs {
        serde_json::from_value(value).unwrap()
    }

    /// Exports one thing worth 100 a month and has no problem.
    fn planet(name: &str) -> PlanetDto {
        PlanetDto {
            planet_id: 1,
            name: name.into(),
            planet_type: "barren".into(),
            solar_system_id: 1,
            solar_system_name: Some("Jita".into()),
            security: None,
            upgrade_level: 5,
            last_update: now() - Duration::days(2),
            attention: None,
            problems: vec![],
            isk_per_month: "100".into(),
            extractors: vec![],
            production: vec![],
            imports: vec![],
            exports: vec![export(1, "Metals", Some("100"))],
            storage: vec![],
        }
    }

    fn with(mut planet: PlanetDto, problem: PlanetProblem) -> PlanetDto {
        planet.problems.push(problem);
        let attention = match problem {
            PlanetProblem::ExtractorsExpiringSoon | PlanetProblem::InputsRunningLow => {
                Attention::Amber
            }
            _ => Attention::Red,
        };
        planet.attention = planet.attention.max(Some(attention));
        planet
    }

    fn expiring(mut planet: PlanetDto, hours: i64) -> PlanetDto {
        planet.extractors.push(ExtractorDto {
            pin_id: 1,
            product_type_id: 9,
            product_name: "Base Metals".into(),
            expires_at: Some(now() + Duration::hours(hours)),
            units_per_hour: "12.5".into(),
        });
        planet
    }

    fn needing(mut planet: PlanetDto, hours: i64) -> PlanetDto {
        planet.imports.push(ImportDto {
            type_id: 8,
            name: "Water".into(),
            depletes_at: now() + Duration::hours(hours),
            qty_per_hour: "40".into(),
            lasts_hours: hours.to_string(),
        });
        planet
    }

    fn export(type_id: i64, name: &str, isk: Option<&str>) -> ExportDto {
        ExportDto {
            type_id,
            name: name.into(),
            units_per_hour: "4".into(),
            isk_per_month: isk.map(Into::into),
            excluded: false,
        }
    }

    fn character(name: &str, planets: Vec<PlanetDto>) -> PlanetaryCharacterDto {
        PlanetaryCharacterDto {
            connection_id: ConnectedCharacterId(Uuid::nil()),
            eve_character_id: 1,
            name: name.into(),
            pi_skill_level: None,
            scope_granted: true,
            sync: PlanetarySyncDto {
                observed_at: Some(now()),
                refresh_state: MarketRefreshState::Current,
                next_refresh_at: None,
                last_error: None,
            },
            isk_per_month: "0".into(),
            next_expiry_at: None,
            alert_count: 0,
            planets,
            unreadable: false,
        }
    }

    fn fresh() -> Checked {
        Checked::from([(1, now()), (2, now() - Duration::hours(3))])
    }

    fn shown(characters: Vec<PlanetaryCharacterDto>, checked: &Checked, filter: Value) -> Value {
        let market = Some("Jita 4-4".into());
        let answer = colonies_answer(characters, checked, market, &args(filter), now());
        serde_json::to_value(answer.unwrap()).unwrap()
    }

    fn names(shown: &Value) -> Vec<&str> {
        let items = &shown["data"]["colonies"]["planets"]["items"];
        let items = items.as_array().unwrap().iter();
        items.map(|item| item["planet"].as_str().unwrap()).collect()
    }

    #[test]
    fn the_most_urgent_colony_comes_first_and_totals_ignore_the_limit() {
        use PlanetProblem::{
            ExtractorsExpired, ExtractorsExpiringSoon, InputsRanOut, InputsRunningLow, StorageFull,
        };
        let all = || {
            vec![
                character(
                    "Kira Vantor",
                    vec![
                        expiring(planet("Fine later"), 90),
                        needing(expiring(planet("Fine sooner"), 80), 60),
                        planet("Idle"),
                        with(expiring(planet("Soon"), 9), ExtractorsExpiringSoon),
                        with(needing(planet("Low"), 5), InputsRunningLow),
                    ],
                ),
                character(
                    "Mox",
                    vec![
                        with(expiring(planet("Stopped"), -4), ExtractorsExpired),
                        with(expiring(planet("Full"), 30), StorageFull),
                        with(
                            with(expiring(planet("Empty"), 2), InputsRanOut),
                            ExtractorsExpiringSoon,
                        ),
                    ],
                ),
            ]
        };
        let sorted = [
            "Empty",
            "Full",
            "Stopped",
            "Low",
            "Soon",
            "Fine sooner",
            "Fine later",
            "Idle",
        ];
        let everything = shown(all(), &fresh(), json!({}));
        assert_eq!(names(&everything), sorted);
        assert_eq!(everything["notes"], json!([]));

        let cut = shown(all(), &fresh(), json!({"limit": 1}));
        assert_eq!(names(&cut), ["Empty"]);
        let colonies = &cut["data"]["colonies"];
        assert_eq!(colonies["planets"]["total"], 8);
        assert_eq!(colonies["iskPerMonth"], "800.00");
        assert_eq!(
            colonies["problems"],
            json!({"extractorsExpired": 1, "storageFull": 1, "inputsRanOut": 1,
                   "extractorsExpiringSoon": 2, "inputsRunningLow": 1})
        );
        assert_eq!(
            colonies["nextExtractorExpiry"],
            json!({"character": "Mox", "planet": "Empty", "at": "2027-01-02T14:00:00Z"})
        );

        let urgent = shown(all(), &fresh(), json!({"needsAttention": true}));
        assert_eq!(names(&urgent), sorted[..5]);
        let kiras = shown(all(), &fresh(), json!({"character": "kira vantor"}));
        assert_eq!(names(&kiras).len(), 5);
        assert_eq!(kiras["data"]["colonies"]["iskPerMonth"], "500.00");
    }

    #[test]
    fn a_colony_is_shown_in_full() {
        let mut full = with(
            needing(expiring(planet("Jita IV"), 2), 50),
            PlanetProblem::ExtractorsExpiringSoon,
        );
        let mut left_out = export(2, "Water", Some("7.125"));
        left_out.excluded = true;
        full.exports.push(left_out);
        for (fill, value) in [("12.5", "1000"), ("57", "0.5")] {
            full.storage.push(StorageDto {
                pin_id: 1,
                kind: StorageKind::Storage,
                capacity_m3: "12000".into(),
                used_m3: "1".into(),
                fill_percent: fill.into(),
                value: value.into(),
                contents: vec![],
            });
        }
        let shown = shown(vec![character("Mox", vec![full])], &fresh(), json!({}));
        let colonies = &shown["data"]["colonies"];
        assert_eq!(
            colonies["planets"]["items"][0],
            json!({
                "planet": "Jita IV", "planetType": "barren", "system": "Jita", "character": "Mox",
                "problems": ["extractorsExpiringSoon"],
                "nextExtractorExpiry": "2027-01-02T14:00:00Z", "iskPerMonth": "100.00",
                "extractors": [{"item": "Base Metals", "unitsPerHour": "12.5",
                                "expiresAt": "2027-01-02T14:00:00Z"}],
                "exports": [
                    {"item": "Metals", "unitsPerHour": "4", "iskPerMonth": "100.00",
                     "excluded": false},
                    {"item": "Water", "unitsPerHour": "4", "iskPerMonth": "7.13",
                     "excluded": true},
                ],
                "inputs": [{"item": "Water", "unitsPerHour": "40",
                            "runsOutAt": "2027-01-04T14:00:00Z"}],
                "fullestStoragePercent": 57.0, "storedValue": "1000.50",
                "lastUpdate": "2026-12-31T12:00:00Z", "syncedAt": "2027-01-02T12:00:00Z",
            })
        );
        assert_eq!(colonies["pricedAt"], "Jita 4-4");
        // The excluded export's price is older, but doesn't count.
        assert_eq!(colonies["oldestPriceAt"], "2027-01-02T12:00:00Z");
        assert!(shown["data"]["plans"].is_null());
    }

    #[test]
    fn no_colonies_is_never_said_of_a_character_we_cannot_see() {
        let note = |change: fn(&mut PlanetaryCharacterDto)| {
            let mut hidden = character("Mox", vec![]);
            change(&mut hidden);
            let characters = vec![character("Kira Vantor", vec![]), hidden];
            let notes = shown(characters, &fresh(), json!({}))["notes"].clone();
            assert_eq!(notes.as_array().unwrap().len(), 1, "{notes}");
            let note = notes[0].as_str().unwrap().to_string();
            assert!(note.contains(" of Mox"), "{note}");
            note
        };
        assert!(note(|c| c.scope_granted = false).contains("no permission"));
        assert!(note(|c| c.unreadable = true).contains("could not be read"));
        assert!(note(|c| c.sync.observed_at = None).contains("loaded from EVE yet"));
        assert!(note(|c| c.sync.refresh_state = MarketRefreshState::Failed).contains("failed"));

        let none = shown(vec![character("Kira Vantor", vec![])], &fresh(), json!({}));
        assert_eq!(none["notes"], json!([]));
        assert_eq!(none["data"]["colonies"]["planets"]["total"], 0);
        let nobody = shown(vec![], &fresh(), json!({}));
        assert_eq!(nobody["notes"], json!(["No characters are connected."]));
    }

    #[test]
    fn colonies_not_synced_for_over_an_hour_are_named() {
        let synced = |name: &str, minutes: i64| {
            let mut character = character(name, vec![expiring(planet("Jita IV"), -4)]);
            character.sync.observed_at = Some(now() - Duration::minutes(minutes));
            character
        };
        let characters = vec![synced("Kira", 60), synced("Mox", 61), synced("Ann", 200)];
        let old = shown(characters, &fresh(), json!({}));
        assert_eq!(
            old["notes"],
            json!([
                "The colonies of Mox, Ann were last loaded from EVE over an hour ago, the oldest \
                 at 2027-01-02 08:40 UTC. Changes made in game since then are missing, such as \
                 extractors the user restarted."
            ])
        );
        let mut failed = synced("Mox", 200);
        failed.sync.refresh_state = MarketRefreshState::Failed;
        let notes = shown(vec![failed], &fresh(), json!({}))["notes"].clone();
        assert_eq!(notes.as_array().unwrap().len(), 1);
        let note = notes[0].as_str().unwrap();
        assert!(note.contains("failed") && note.contains("2027-01-02 08:40 UTC"));
    }

    #[test]
    fn missing_and_old_prices_are_named() {
        let mut colony = planet("Jita IV");
        colony.exports.push(export(3, "Silicon", None));
        let old = Checked::from([(1, now() - Duration::days(3)), (3, now())]);
        let notes = shown(vec![character("Mox", vec![colony])], &old, json!({}))["notes"].clone();
        assert_eq!(
            notes,
            json!([
                "iskPerMonth leaves out exports without a buy price: Silicon.",
                "These prices are over a day old: Metals.",
                "ISK Works will refresh missing and old prices; ask again in a few minutes.",
            ])
        );
    }

    #[derive(Default)]
    struct FakeMarket(Mutex<Vec<MarketCoverageRegistration>>);

    #[async_trait]
    impl iskworks_core::FakeMarketRepository for FakeMarket {
        async fn item_freshness(
            &self,
            _: WorkspaceId,
            _: MarketScope,
            type_ids: &[i64],
        ) -> Result<Option<DateTime<Utc>>, MarketError> {
            Ok(match type_ids {
                [1] => Some(now()),
                [2] => Some(now() - Duration::days(2)),
                _ => None,
            })
        }

        // The only write. Anything that fetches would panic.
        async fn register_public_market_demand(
            &self,
            _: i64,
            items: Vec<MarketCoverageRegistration>,
            prioritize: bool,
            _: DateTime<Utc>,
        ) -> Result<(), MarketError> {
            assert!(!prioritize);
            self.0.lock().unwrap().extend(items);
            Err(MarketError::Persistence("a failure is ignored".into()))
        }
    }

    #[tokio::test]
    async fn only_missing_and_old_prices_are_asked_for() {
        let mut colony = planet("Jita IV");
        colony.exports.push(export(2, "Water", Some("1")));
        colony.exports.push(export(3, "Silicon", None));
        let characters = [character("Mox", vec![colony.clone(), colony])];
        let scope: MarketScope =
            serde_json::from_value(json!({"regionId": 10_000_002, "locationId": 60_003_760}))
                .unwrap();
        let market = FakeMarket::default();
        let workspace = WorkspaceId(Uuid::nil());
        let checked = check_prices(&market, workspace, scope, &characters, now())
            .await
            .unwrap();
        assert_eq!(checked.len(), 2);
        let asked = market.0.into_inner().unwrap();
        let asked: Vec<(i64, &str)> = asked
            .iter()
            .map(|item| (item.type_id, item.type_name.as_str()))
            .collect();
        assert_eq!(asked, [(2, "Water"), (3, "Silicon")]);
    }

    #[test]
    fn saved_plans_keep_the_price_they_were_saved_with() {
        let plan = |name: &str| SavedPlanSummaryDto {
            id: Uuid::nil(),
            name: name.into(),
            isk_per_month: "1234.5".into(),
            colonies: 6,
            set_up: 2,
            home_system_id: 1,
            home_system_name: Some("Jita".into()),
            price_observed_at: Some(now()),
            created_at: now(),
            updated_at: now(),
        };
        let filter = args(json!({"view": "plans", "limit": 1}));
        let answer = plans_answer(vec![plan("Robotics"), plan("Old")], &filter, now()).unwrap();
        let shown = serde_json::to_value(answer).unwrap();
        assert!(shown["data"]["colonies"].is_null());
        assert_eq!(
            shown["data"]["plans"],
            json!({"total": 2, "returned": 1, "items": [{
                "name": "Robotics", "homeSystem": "Jita", "colonies": 6, "coloniesSetUp": 2,
                "iskPerMonthWhenSaved": "1234.50", "pricesFrom": "2027-01-02T12:00:00Z",
                "updatedAt": "2027-01-02T12:00:00Z",
            }]})
        );
    }

    #[test]
    fn arguments_that_cannot_work_are_errors() {
        for wrong in [
            json!({"view": "plans", "character": "Mox"}),
            json!({"view": "plans", "needsAttention": true}),
        ] {
            let refused = check_plans_args(&args(wrong)).unwrap_err();
            assert!(refused.message.contains("view colonies"));
        }
        let unknown = colonies_answer(
            vec![character("Mox", vec![])],
            &fresh(),
            None,
            &args(json!({"character": "Nobody"})),
            now(),
        );
        assert_eq!(
            unknown.unwrap_err().message,
            "No such character. Connected: Mox."
        );
        assert!(serde_json::from_value::<GetPlanetsArgs>(json!({"system": "Jita"})).is_err());
    }
}
