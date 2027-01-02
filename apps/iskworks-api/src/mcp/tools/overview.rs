//! `get_overview`: what needs attention and what is free, in one answer.

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use iskworks_app::{ActiveJobs, CharacterRosterEntry, MarketOrdersOverview};
use iskworks_core::order::{OrderId, OrderStatus, RequirementKind};
use iskworks_core::{CharacterHealth, InventoryRunway, RunwayEpicReadiness, RunwayFilter};
use rmcp::handler::server::wrapper::Json;
use rmcp::{tool, tool_router};
use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::Serialize;

use super::{jobs, market_orders};
use crate::mcp::response::{isk, Answer, ToolFailure};
use crate::mcp::McpServer;
use crate::routes::inventory::load_runway;
use crate::routes::orders::{
    epic_summaries, ArchivedFilter, EpicSummary, UnmetReason, UnmetRequirement,
};
use crate::{workspace_context, ApiError};

/// Characters and Epics each.
const MAX_ENTRIES: usize = 50;
/// Per Epic.
const MAX_WAITING_FOR: usize = 5;

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Overview {
    characters: Option<Vec<Character>>,
    /// Totals over the user's characters.
    totals: Totals,
    /// The user's open personal market orders.
    market: Option<Market>,
    /// Epics are the user's production projects. Finished, canceled and
    /// archived ones are left out.
    epics: Option<Vec<Epic>>,
    /// ISK needed to buy everything active Epics still lack.
    shortfall_value: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
enum Health {
    Healthy,
    /// Its data is older than it should be.
    Stale,
    /// Some EVE permissions are missing, so some data is too.
    PartialPerms,
    /// The user has to reconnect it before it syncs again.
    ReconnectRequired,
    SyncPending,
}

impl From<CharacterHealth> for Health {
    fn from(health: CharacterHealth) -> Self {
        match health {
            CharacterHealth::Healthy => Self::Healthy,
            CharacterHealth::Stale => Self::Stale,
            CharacterHealth::PartialPerms => Self::PartialPerms,
            CharacterHealth::ReconnectRequired => Self::ReconnectRequired,
            CharacterHealth::SyncPending => Self::SyncPending,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct Slots {
    used: Option<u64>,
    /// Null until the character's skills have synced.
    max: Option<u64>,
}

impl Slots {
    fn free(self) -> Option<u64> {
        Some(self.max?.saturating_sub(self.used?))
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct Character {
    name: String,
    /// ISK.
    wallet: Option<String>,
    /// The solar system the character is in.
    location: Option<String>,
    manufacturing_slots: Slots,
    reaction_slots: Slots,
    /// Shared by research, copying and invention.
    research_slots: Slots,
    /// When the skill queue runs out. Null or in the past: nothing is
    /// training, unless a note says the queue is unknown.
    skill_queue_ends_at: Option<DateTime<Utc>>,
    health: Health,
    last_synced_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct Totals {
    /// ISK.
    wallet: Option<String>,
    free_manufacturing_slots: Option<u64>,
    free_reaction_slots: Option<u64>,
    free_research_slots: Option<u64>,
    /// Not finished yet, paused ones included. Leaves out `jobsReady`.
    jobs_running: Option<u32>,
    /// Finished in game and waiting to be delivered. They still hold a slot.
    jobs_ready: Option<u32>,
    jobs_ending_within_a_day: Option<u32>,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct Market {
    outbid: u32,
    tied: u32,
    /// Gone from the market, so probably filled.
    likely_filled: u32,
    /// ISK asked for everything still on sale.
    sell_value: String,
    /// ISK held by buy orders.
    buy_escrow: String,
    /// The age of the oldest competitor prices behind these counts.
    oldest_book_observed_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Copy, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
enum EpicStatus {
    /// Some requirements aren't met; `waitingFor` says which and why.
    Blocked,
    /// Everything is there; final assembly can start.
    Ready,
    /// Final assembly has started.
    InProgress,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct Epic {
    name: String,
    status: EpicStatus,
    requirements_met: usize,
    requirements_total: usize,
    /// Share of the outstanding material value that stock covers.
    materials_covered_percent: Option<f64>,
    /// ISK needed to buy what is still short.
    shortfall_value: Option<String>,
    /// What a blocked Epic waits for, what the user can act on first. At
    /// most five.
    waiting_for: Vec<WaitingFor>,
    /// How many there are, including those left out of `waitingFor`.
    waiting_for_total: usize,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct WaitingFor {
    item: String,
    source: Source,
    /// How many the Epic plans to buy or make.
    quantity: u64,
    reason: WaitingReason,
    /// The ISK Works ticket it waits on.
    ticket: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Source {
    Buy,
    Build,
    React,
}

impl From<RequirementKind> for Source {
    fn from(kind: RequirementKind) -> Self {
        match kind {
            RequirementKind::Buy => Self::Buy,
            RequirementKind::Build => Self::Build,
            RequirementKind::React => Self::React,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
enum WaitingReason {
    /// Its ticket is complete, but the Epic doesn't hold all of the output.
    /// Usually the user still has to record the output on that ticket.
    OutputNotHeld,
    /// Nothing is under way: the user has to create a ticket for it.
    NoTicket,
    /// Its ticket hasn't been started.
    TicketTodo,
    /// Its ticket is being worked on.
    TicketInProgress,
}

impl From<UnmetRequirement> for WaitingFor {
    fn from(unmet: UnmetRequirement) -> Self {
        Self {
            item: unmet.name,
            source: unmet.kind.into(),
            quantity: unmet.quantity,
            reason: match unmet.reason {
                UnmetReason::OutputNotHeld => WaitingReason::OutputNotHeld,
                UnmetReason::NoTicket => WaitingReason::NoTicket,
                UnmetReason::TicketTodo => WaitingReason::TicketTodo,
                UnmetReason::TicketInProgress => WaitingReason::TicketInProgress,
            },
            ticket: unmet.ticket,
        }
    }
}

struct Parts {
    characters: Result<Vec<CharacterRosterEntry>, ToolFailure>,
    jobs: Result<ActiveJobs, ToolFailure>,
    market: Result<MarketOrdersOverview, ToolFailure>,
    runway: Result<InventoryRunway, ToolFailure>,
    epics: Result<Vec<EpicSummary>, ToolFailure>,
}

#[tool_router(router = overview_router, vis = "pub(crate)")]
impl McpServer {
    #[tool(
        name = "get_overview",
        description = "Start here. What needs the user's attention and what is free: characters \
                       with wallets, job slots and skill queues, job counts, how market orders \
                       stand, and the progress of production projects (Epics) and what blocks them.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn get_overview(&self) -> Result<Json<Answer<Overview>>, ToolFailure> {
        let now = Utc::now();
        let state = &self.state;
        let (workspace_id, owner_id) = workspace_context(state).await?;
        // Two at a time: a user may run two calls at once, and the default
        // pool has five connections for everybody.
        let ((characters, jobs), (market, runway, epics)) = tokio::join!(
            async {
                let characters = async {
                    let roster = state.character_roster_service()?;
                    Ok::<_, ApiError>(roster.list(workspace_id).await?)
                }
                .await;
                let jobs = async {
                    Ok::<_, ApiError>(state.jobs_service()?.active(workspace_id, now).await?)
                }
                .await;
                (characters, jobs)
            },
            async {
                let market = async {
                    let orders = state.market_orders_service()?;
                    Ok::<_, ApiError>(orders.overview(workspace_id, owner_id, now).await?)
                }
                .await;
                let runway = load_runway(state, workspace_id, &RunwayFilter::default()).await;
                let epics =
                    epic_summaries(state, workspace_id, owner_id, ArchivedFilter::Active).await;
                (market, runway, epics)
            },
        );
        let parts = Parts {
            characters: characters.map_err(ToolFailure::from),
            jobs: jobs.map_err(ToolFailure::from),
            market: market.map_err(ToolFailure::from),
            runway: runway.map_err(ToolFailure::from),
            epics: epics.map_err(ToolFailure::from),
        };
        Ok(Json(build(parts, now)?))
    }
}

/// A part's value, or a note about why it is missing.
fn part<T>(
    result: Result<T, ToolFailure>,
    what: &str,
    notes: &mut Vec<String>,
    failures: &mut Vec<ToolFailure>,
) -> Option<T> {
    result
        .map_err(|failure| {
            notes.push(format!("{what} could not be loaded: {}", failure.message));
            failures.push(failure);
        })
        .ok()
}

fn build(parts: Parts, now: DateTime<Utc>) -> Result<Answer<Overview>, ToolFailure> {
    let (mut notes, mut failures) = (Vec::new(), Vec::new());
    let roster = part(parts.characters, "Characters", &mut notes, &mut failures);
    let jobs = part(parts.jobs, "Jobs", &mut notes, &mut failures);
    let market = part(parts.market, "Market orders", &mut notes, &mut failures);
    let runway = part(parts.runway, "Material coverage", &mut notes, &mut failures);
    let epics = part(parts.epics, "Epics", &mut notes, &mut failures);
    if roster.is_none() && jobs.is_none() && market.is_none() && runway.is_none() && epics.is_none()
    {
        return Err(failures.swap_remove(0));
    }

    if let Some(jobs) = &jobs {
        notes.extend(jobs::sync_notes(&jobs.characters));
    }
    if let Some(market) = &market {
        notes.extend(market_orders::character_notes(&market.characters));
    }
    let running = jobs.as_ref().map(|jobs| jobs.summary);
    let mut totals = Totals {
        wallet: None,
        free_manufacturing_slots: None,
        free_reaction_slots: None,
        free_research_slots: None,
        // The summary counts ready jobs as running, since they hold a slot.
        jobs_running: running.map(|jobs| jobs.running.saturating_sub(jobs.ready)),
        jobs_ready: running.map(|jobs| jobs.ready),
        jobs_ending_within_a_day: running.map(|jobs| jobs.ending_within_day),
    };
    let characters = roster.map(|roster| characters(roster, &mut totals, &mut notes));

    let coverage: Option<HashMap<OrderId, RunwayEpicReadiness>> = runway.as_ref().map(|runway| {
        let epics = runway.epics.iter().cloned();
        epics.map(|epic| (epic.order_id, epic)).collect()
    });
    if let Some(runway) = &runway {
        if runway.missing_price_count > 0 {
            notes.push(format!(
                "The shortfall value leaves out {} materials without a known price.",
                runway.missing_price_count
            ));
        }
    }
    let epics = epics.map(|epics| {
        let mut epics: Vec<Epic> = epics
            .into_iter()
            .filter_map(|epic| self::epic(epic, coverage.as_ref()))
            .collect();
        cap(&mut epics, "Epics", &mut notes);
        epics
    });

    Ok(Answer {
        as_of: now,
        data: Overview {
            characters,
            totals,
            market: market.map(|market| Market {
                outbid: market.summary.outbid,
                tied: market.summary.tied,
                likely_filled: market.summary.likely_filled,
                sell_value: isk(market.summary.active_sell_value),
                buy_escrow: isk(market.summary.buy_escrow),
                oldest_book_observed_at: market.summary.oldest_book_at,
            }),
            epics,
            shortfall_value: runway.map(|runway| isk(runway.kpis.shortfall_value.0)),
        },
        notes,
    })
}

fn cap<T>(entries: &mut Vec<T>, what: &str, notes: &mut Vec<String>) {
    if entries.len() > MAX_ENTRIES {
        notes.push(format!(
            "Only the first {MAX_ENTRIES} of {} {what} are listed.",
            entries.len()
        ));
        entries.truncate(MAX_ENTRIES);
    }
}

fn characters(
    roster: Vec<CharacterRosterEntry>,
    totals: &mut Totals,
    notes: &mut Vec<String>,
) -> Vec<Character> {
    let count = roster.len();
    let balances: Vec<Decimal> = roster.iter().filter_map(|c| c.wallet_balance).collect();
    if !balances.is_empty() {
        totals.wallet = Some(isk(balances.iter().sum()));
    }
    if balances.len() < count {
        notes.push(format!(
            "The wallet balance of {} of {count} characters is unknown and not in the total.",
            count - balances.len()
        ));
    }
    let mut characters: Vec<Character> = roster
        .into_iter()
        .map(|entry| {
            if entry.training_queue_scope_missing {
                notes.push(format!(
                    "{}'s skill queue is unknown: ISK Works has no permission to read it.",
                    entry.character_name
                ));
            }
            Character {
                wallet: entry.wallet_balance.map(isk),
                location: entry.solar_system_name,
                manufacturing_slots: Slots {
                    used: entry.manufacturing_active_jobs,
                    max: entry.manufacturing_max_jobs,
                },
                reaction_slots: Slots {
                    used: entry.reaction_active_jobs,
                    max: entry.reaction_max_jobs,
                },
                research_slots: Slots {
                    used: entry.research_active_jobs,
                    max: entry.research_max_jobs,
                },
                skill_queue_ends_at: entry
                    .training_queue
                    .iter()
                    .filter_map(|skill| skill.finish_date)
                    .max(),
                health: entry.health.into(),
                last_synced_at: entry.last_synced_at,
                name: entry.character_name,
            }
        })
        .collect();

    // Over characters whose slots are known; none known is null, not 0.
    let free = |slots: fn(&Character) -> Slots| {
        let known: Vec<u64> = characters.iter().filter_map(|c| slots(c).free()).collect();
        (!known.is_empty()).then(|| known.iter().sum())
    };
    totals.free_manufacturing_slots = free(|c| c.manufacturing_slots);
    totals.free_reaction_slots = free(|c| c.reaction_slots);
    totals.free_research_slots = free(|c| c.research_slots);
    let unknown = characters
        .iter()
        .filter(|c| {
            [c.manufacturing_slots, c.reaction_slots, c.research_slots]
                .iter()
                .any(|slots| slots.free().is_none())
        })
        .count();
    if unknown > 0 {
        notes.push(format!(
            "Job slots of {unknown} of {count} characters are unknown and not in the free totals."
        ));
    }
    cap(&mut characters, "characters", notes);
    characters
}

/// `None` for an Epic with nothing left to do.
fn epic(
    epic: EpicSummary,
    coverage: Option<&HashMap<OrderId, RunwayEpicReadiness>>,
) -> Option<Epic> {
    let status = match epic.status {
        OrderStatus::Blocked => EpicStatus::Blocked,
        OrderStatus::Ready => EpicStatus::Ready,
        OrderStatus::InProgress => EpicStatus::InProgress,
        OrderStatus::Complete | OrderStatus::Canceled => return None,
    };
    let coverage = coverage.and_then(|coverage| coverage.get(&epic.order.id));
    let unmet = match status {
        EpicStatus::Blocked => epic.unmet,
        EpicStatus::Ready | EpicStatus::InProgress => Vec::new(),
    };
    Some(Epic {
        name: epic.order.display_name,
        status,
        requirements_met: epic.rollup.satisfied,
        requirements_total: epic.rollup.total,
        materials_covered_percent: coverage
            .and_then(|coverage| coverage.covered_percent)
            .map(|percent| (percent * 100.0).round() / 100.0),
        shortfall_value: coverage.map(|coverage| isk(coverage.short_value.0)),
        waiting_for_total: unmet.len(),
        waiting_for: unmet
            .into_iter()
            .take(MAX_WAITING_FOR)
            .map(Into::into)
            .collect(),
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use iskworks_core::order::{Order, OrderRequirementRollup};
    use iskworks_core::{
        ConnectedCharacterId, ConnectionStatus, Money, OwnerId, PriceSnapshotId, RunwayKpis,
        WorkspaceId,
    };
    use serde_json::{json, Value};
    use uuid::Uuid;

    use super::*;

    fn at(value: &str) -> DateTime<Utc> {
        value.parse().unwrap()
    }

    pub(crate) fn entry(
        name: &str,
        wallet: Option<&str>,
        slots: Option<u64>,
    ) -> CharacterRosterEntry {
        CharacterRosterEntry {
            connection_id: ConnectedCharacterId::new(),
            eve_character_id: 1,
            character_name: name.into(),
            corporation_id: None,
            corporation_name: None,
            security_status: None,
            solar_system_id: None,
            solar_system_name: Some("Jita".into()),
            wallet_balance: wallet.map(|value| value.parse().unwrap()),
            total_sp: None,
            unallocated_sp: None,
            training_queue: vec![],
            training_observed_at: None,
            training_queue_scope_missing: slots.is_none(),
            calendar_scope_missing: false,
            market_orders_scope_missing: false,
            contracts_scope_missing: false,
            blueprints_scope_missing: false,
            wallet_scope_missing: false,
            trades_observed_at: None,
            trades_sync_failed: false,
            manufacturing_active_jobs: Some(3),
            manufacturing_max_jobs: slots,
            reaction_active_jobs: Some(0),
            reaction_max_jobs: slots,
            research_active_jobs: Some(0),
            research_max_jobs: slots,
            connection_status: ConnectionStatus::Connected,
            health: CharacterHealth::Healthy,
            last_synced_at: Some(at("2026-12-31T11:00:00Z")),
        }
    }

    fn epic(id: u128, name: &str, status: OrderStatus) -> EpicSummary {
        let now = at("2026-12-01T00:00:00Z");
        EpicSummary {
            order: Order {
                id: OrderId(Uuid::from_u128(id)),
                workspace_id: WorkspaceId::new(),
                owner_id: OwnerId::new(),
                source_build_id: None,
                source_build_revision: 1,
                display_name: name.into(),
                runs: 1,
                recipe_fingerprint: String::new(),
                price_snapshot_id: PriceSnapshotId(Uuid::nil()),
                estimated_material_cost: Money(Decimal::ZERO),
                expected_revenue: None,
                estimated_margin: None,
                missing_price_count: 0,
                created_at: now,
                updated_at: now,
                started_at: None,
                completed_at: None,
                canceled_at: None,
                archived_at: None,
                planning_snapshot_version: 3,
            },
            status,
            rollup: OrderRequirementRollup {
                satisfied: 4,
                total: 9,
                ..OrderRequirementRollup::default()
            },
            unmet: (0..7)
                .map(|n| UnmetRequirement {
                    name: format!("Part {n}"),
                    kind: RequirementKind::Build,
                    quantity: 2,
                    reason: UnmetReason::OutputNotHeld,
                    ticket: Some(format!("MFG-{n}")),
                })
                .collect(),
        }
    }

    fn runway() -> InventoryRunway {
        InventoryRunway {
            kpis: RunwayKpis {
                shortfall_value: Money("1500.5".parse().unwrap()),
                materials_short: 1,
                materials_total: 2,
                epics_blocked: 1,
                epics_total: 1,
                demand_covered_percent: Some(40.0),
            },
            epics: vec![RunwayEpicReadiness {
                order_id: OrderId(Uuid::from_u128(1)),
                display_name: "Ishtar batch".into(),
                created_at: at("2026-12-01T00:00:00Z"),
                covered_percent: Some(40.126),
                short_value: Money("1500.5".parse().unwrap()),
                blocked: true,
            }],
            materials: vec![],
            missing_price_count: 2,
        }
    }

    fn parts() -> Parts {
        Parts {
            characters: Ok(vec![
                entry("Kira", Some("100.255"), Some(11)),
                entry("Mox", None, None),
            ]),
            jobs: Ok(super::jobs::tests::active()),
            market: Ok(super::market_orders::tests::overview()),
            runway: Ok(runway()),
            epics: Ok(vec![
                epic(1, "Ishtar batch", OrderStatus::Blocked),
                epic(2, "No runway row", OrderStatus::Ready),
                epic(3, "Done", OrderStatus::Complete),
            ]),
        }
    }

    fn failure() -> ToolFailure {
        ToolFailure {
            message: "A storage error occurred.".into(),
            internal: true,
        }
    }

    fn shown(parts: Parts) -> Value {
        let answer = build(parts, at("2026-12-31T12:00:00Z")).unwrap();
        serde_json::to_value(answer).unwrap()
    }

    #[test]
    fn the_whole_picture() {
        let shown = shown(parts());
        let data = &shown["data"];
        assert_eq!(
            data["totals"],
            json!({
                "wallet": "100.26", "freeManufacturingSlots": 8, "freeReactionSlots": 11,
                "freeResearchSlots": 11, "jobsRunning": 2, "jobsReady": 1,
                "jobsEndingWithinADay": 1,
            })
        );
        assert_eq!(data["characters"][1]["wallet"], Value::Null);
        assert_eq!(
            data["characters"][1]["manufacturingSlots"],
            json!({"used": 3, "max": null})
        );
        assert_eq!(data["market"]["outbid"], 2);
        assert_eq!(data["market"]["sellValue"], "937200000.00");
        assert_eq!(data["shortfallValue"], "1500.50");
        let waiting: Vec<Value> = (0..5)
            .map(|n| {
                json!({
                    "item": format!("Part {n}"), "source": "build", "quantity": 2,
                    "reason": "outputNotHeld", "ticket": format!("MFG-{n}"),
                })
            })
            .collect();
        assert_eq!(
            data["epics"],
            json!([
                {
                    "name": "Ishtar batch", "status": "blocked", "requirementsMet": 4,
                    "requirementsTotal": 9, "materialsCoveredPercent": 40.13,
                    "shortfallValue": "1500.50", "waitingFor": waiting,
                    "waitingForTotal": 7,
                },
                {
                    "name": "No runway row", "status": "ready", "requirementsMet": 4,
                    "requirementsTotal": 9, "materialsCoveredPercent": null,
                    "shortfallValue": null, "waitingFor": [], "waitingForTotal": 0,
                },
            ])
        );
        let notes = shown["notes"].to_string();
        for expected in [
            "wallet balance of 1 of 2",
            "Job slots of 1 of 2",
            "Mox's skill queue is unknown",
            "Mox's jobs are out of date",
            "Mox's market orders are missing",
            "2 materials without a known price",
        ] {
            assert!(notes.contains(expected), "{expected}: {notes}");
        }
    }

    #[test]
    fn a_failed_part_is_null_with_a_note_and_the_rest_stays() {
        type Break = fn(&mut Parts);
        let cases: [(Break, &str, &str); 5] = [
            (
                |p| p.characters = Err(failure()),
                "characters",
                "Characters",
            ),
            (|p| p.jobs = Err(failure()), "totals", "Jobs"),
            (|p| p.market = Err(failure()), "market", "Market orders"),
            (
                |p| p.runway = Err(failure()),
                "shortfallValue",
                "Material coverage",
            ),
            (|p| p.epics = Err(failure()), "epics", "Epics"),
        ];
        for (fail, field, what) in cases {
            let mut parts = parts();
            fail(&mut parts);
            let shown = shown(parts);
            let missing = match field {
                "totals" => &shown["data"]["totals"]["jobsRunning"],
                field => &shown["data"][field],
            };
            assert!(missing.is_null(), "{field}");
            let note = shown["notes"][0].as_str().unwrap();
            assert!(note.starts_with(&format!("{what} could not be loaded")));
            let present = ["characters", "market", "shortfallValue", "epics"];
            for other in present.into_iter().filter(|other| *other != field) {
                assert!(!shown["data"][other].is_null(), "{field} took {other} down");
            }
        }
    }

    #[test]
    fn nothing_at_all_is_an_error_not_an_empty_overview() {
        let nothing = Parts {
            characters: Err(failure()),
            jobs: Err(failure()),
            market: Err(failure()),
            runway: Err(failure()),
            epics: Err(failure()),
        };
        assert_eq!(build(nothing, Utc::now()).unwrap_err(), failure());
    }

    #[test]
    fn long_lists_are_cut_but_totals_are_not() {
        let mut parts = parts();
        parts.characters = Ok((0..60).map(|_| entry("A", Some("1"), Some(4))).collect());
        let shown = shown(parts);
        assert_eq!(shown["data"]["characters"].as_array().unwrap().len(), 50);
        assert_eq!(shown["data"]["totals"]["wallet"], "60.00");
        assert!(shown["notes"]
            .to_string()
            .contains("first 50 of 60 characters"));
    }
}
