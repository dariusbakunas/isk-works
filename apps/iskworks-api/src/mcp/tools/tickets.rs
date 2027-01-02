//! `list_tickets`: the work on the Board.

use std::cmp::Reverse;
use std::collections::HashMap;

use chrono::{DateTime, Utc};
use iskworks_core::order::{
    OrderId, RecordingState, Ticket, TicketBlockerRef, TicketId, TicketIndustryJob, TicketKind,
    TicketStatus,
};
use iskworks_core::{job_status, ConnectedCharacterId, JobStatus, Money};
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::overview::Source;
use crate::mcp::response::{
    isk, limit, matches, pick_character, shortened, Answer, Page, ToolFailure,
};
use crate::mcp::McpServer;
use crate::routes::orders::{ticket_summaries, OrderTicketSummary};
use crate::workspace_context;

/// Per ticket.
const MAX_WAITING_FOR: usize = 5;
const MAX_NOTE_CHARS: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) enum StatusFilter {
    Open,
    Todo,
    InProgress,
    Complete,
    Canceled,
}

impl StatusFilter {
    fn includes(self, status: TicketStatus) -> bool {
        match self {
            Self::Open => matches!(status, TicketStatus::Todo | TicketStatus::InProgress),
            Self::Todo => status == TicketStatus::Todo,
            Self::InProgress => status == TicketStatus::InProgress,
            Self::Complete => status == TicketStatus::Complete,
            Self::Canceled => status == TicketStatus::Canceled,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
enum Status {
    Todo,
    InProgress,
    Complete,
    Canceled,
}

impl From<TicketStatus> for Status {
    fn from(status: TicketStatus) -> Self {
        match status {
            TicketStatus::Todo => Self::Todo,
            TicketStatus::InProgress => Self::InProgress,
            TicketStatus::Complete => Self::Complete,
            TicketStatus::Canceled => Self::Canceled,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Kind {
    /// Buying an item.
    Acquisition,
    Manufacturing,
    Reaction,
    Invention,
    /// A reminder in the user's own words, without an item.
    Generic,
}

impl From<TicketKind> for Kind {
    fn from(kind: TicketKind) -> Self {
        match kind {
            TicketKind::Acquisition => Self::Acquisition,
            TicketKind::Manufacturing => Self::Manufacturing,
            TicketKind::Reaction => Self::Reaction,
            TicketKind::Invention => Self::Invention,
            TicketKind::Generic => Self::Generic,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
enum Recorded {
    Not,
    Partly,
    Fully,
}

impl From<RecordingState> for Recorded {
    fn from(state: RecordingState) -> Self {
        match state {
            RecordingState::NotRecorded => Self::Not,
            RecordingState::PartiallyRecorded => Self::Partly,
            RecordingState::Recorded => Self::Fully,
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ListTicketsArgs {
    /// Default `open`, which is `todo` and `inProgress` together. With
    /// `unrecorded` the default is `complete`.
    pub(crate) status: Option<StatusFilter>,
    /// True for only the to-do tickets that wait for no material.
    #[serde(default)]
    pub(crate) startable: bool,
    /// True for only the tickets whose result isn't fully recorded as
    /// inventory yet: finished work the user may have forgotten to record.
    #[serde(default)]
    pub(crate) unrecorded: bool,
    /// Only this kind of ticket.
    pub(crate) kind: Option<Kind>,
    /// Only tickets of Epics (production projects) whose name contains
    /// this, in any case.
    pub(crate) epic: Option<String>,
    /// Only tickets assigned to this character. The name, in any case.
    pub(crate) character: Option<String>,
    /// How many tickets to return, 1 to 50. Default 20.
    pub(crate) limit: Option<u32>,
}

impl ListTicketsArgs {
    fn status(&self) -> StatusFilter {
        self.status.unwrap_or(if self.unrecorded {
            StatusFilter::Complete
        } else {
            StatusFilter::Open
        })
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TicketRow {
    /// Its number, such as ISK-42.
    ticket: String,
    kind: Kind,
    status: Status,
    title: String,
    /// Units to buy or make. For invention, the number of attempts.
    quantity: Option<u64>,
    /// Manufacturing and reactions only.
    runs: Option<u64>,
    /// The production projects it belongs to. Empty for a standalone ticket.
    epics: Vec<String>,
    /// The character meant to do it.
    assignee: Option<String>,
    /// A to-do ticket that waits for no material. Says nothing about free
    /// job slots, skills or blueprints.
    startable: bool,
    /// Materials that aren't there yet, at most five.
    waiting_for: Vec<WaitingFor>,
    /// How many there are, including those left out of `waitingFor`.
    waiting_for_total: usize,
    /// How much of its result the user has recorded as inventory. Null for
    /// generic tickets, which have none.
    recorded: Option<Recorded>,
    /// Industry jobs in game that are linked to it. Null when unknown.
    jobs: Option<Jobs>,
    /// Planned ISK for the whole ticket.
    estimated_cost: Option<String>,
    completed_at: Option<DateTime<Utc>>,
    /// The user's own notes, shortened when long.
    notes: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct WaitingFor {
    item: String,
    source: Source,
    /// How many are still missing.
    quantity: u64,
    /// The ticket that will supply it. Null when there is none.
    ticket: Option<String>,
    /// When `complete`, the Epic doesn't hold all of its output yet. Usually
    /// the user still has to record the output on that ticket.
    ticket_status: Option<Status>,
}

#[derive(Debug, Default, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct Jobs {
    linked: usize,
    /// Finished in game and waiting to be delivered.
    ready: usize,
    delivered: usize,
    /// When the last of them ends or ended.
    last_ends_at: Option<DateTime<Utc>>,
}

#[tool_router(router = tickets_router, vis = "pub(crate)")]
impl McpServer {
    #[tool(
        name = "list_tickets",
        description = "The user's Board: tickets to buy, build, react or invent something, what \
                       each waits for and what can start now. In-progress tickets come first, then \
                       startable, then waiting ones; finished ones newest first. Archived tickets \
                       are left out.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn list_tickets(
        &self,
        Parameters(args): Parameters<ListTicketsArgs>,
    ) -> Result<Json<Answer<Page<TicketRow>>>, ToolFailure> {
        let now = Utc::now();
        let state = &self.state;
        let (workspace_id, owner_id) = workspace_context(state).await?;
        let tickets = ticket_summaries(state, workspace_id, owner_id).await?;
        let epics = state
            .order_repository()?
            .list_orders(workspace_id, owner_id)
            .await?
            .into_iter()
            .map(|order| Epic {
                id: order.id,
                name: order.display_name,
                archived: order.archived_at.is_some(),
            })
            .collect();
        let characters = state
            .character_roster_service()?
            .list(workspace_id)
            .await?
            .into_iter()
            .map(|entry| (entry.connection_id, entry.character_name))
            .collect();
        // Only the stored links. The Board also links new jobs here, which
        // is a write; the worker does it after each sync anyway.
        let jobs = match state.ticket_job_service() {
            Ok(service) => service.links(workspace_id).await.map_err(|error| {
                tracing::warn!(%error, "reading the jobs linked to tickets failed");
            }),
            Err(_) => Err(()),
        };
        let board = Board {
            tickets,
            epics,
            characters,
            jobs: jobs.ok(),
        };
        Ok(Json(tickets_answer(board, &args, now)?))
    }
}

struct Epic {
    id: OrderId,
    name: String,
    archived: bool,
}

struct Board {
    tickets: Vec<OrderTicketSummary>,
    epics: Vec<Epic>,
    characters: HashMap<ConnectedCharacterId, String>,
    /// `None` when they couldn't be read.
    jobs: Option<Vec<TicketIndustryJob>>,
}

fn tickets_answer(
    board: Board,
    args: &ListTicketsArgs,
    now: DateTime<Utc>,
) -> Result<Answer<Page<TicketRow>>, ToolFailure> {
    let limit = limit(args.limit)?;
    let status = args.status();
    if args.startable && !matches!(status, StatusFilter::Open | StatusFilter::Todo) {
        return Err(ToolFailure::invalid(
            "startable only works with status open or todo: the others have already started.",
        ));
    }
    let assignee = match &args.character {
        Some(name) => {
            let names = board.characters.values().map(String::as_str).collect();
            Some(pick_character(name, names)?)
        }
        None => None,
    };
    let in_epics = match &args.epic {
        Some(name) => Some(pick_epics(name, &board.epics)?),
        None => None,
    };
    let name_of = |id: Option<ConnectedCharacterId>| {
        id.and_then(|id| board.characters.get(&id))
            .map(String::as_str)
    };

    let mut tickets: Vec<OrderTicketSummary> = board
        .tickets
        .into_iter()
        .filter(|summary| {
            let ticket = &summary.ticket;
            ticket.archived_at.is_none()
                // Its work lives on in the combined ticket.
                && ticket.merged_into_ticket_id.is_none()
                && status.includes(ticket.status)
                && (!args.startable || is_startable(summary))
                && (!args.unrecorded || is_unrecorded(summary))
                && args.kind.is_none_or(|kind| Kind::from(ticket.kind) == kind)
                && assignee.is_none_or(|name| name_of(ticket.assignee_character_id) == Some(name))
                && in_epics
                    .as_ref()
                    .is_none_or(|wanted| ticket.epics().iter().any(|id| wanted.contains(id)))
        })
        .collect();
    tickets.sort_by_key(|summary| {
        let ticket = &summary.ticket;
        let rank = match ticket.status {
            TicketStatus::InProgress => 0,
            TicketStatus::Todo if is_startable(summary) => 1,
            TicketStatus::Todo => 2,
            TicketStatus::Complete | TicketStatus::Canceled => 3,
        };
        let finished_at = match ticket.status {
            TicketStatus::Complete => ticket.completed_at,
            TicketStatus::Canceled => Some(ticket.updated_at),
            TicketStatus::Todo | TicketStatus::InProgress => None,
        };
        (rank, Reverse(finished_at), number(&ticket.display_id))
    });

    let notes = notes(&tickets, board.jobs.is_some());
    let epic_names: HashMap<OrderId, &str> = board
        .epics
        .iter()
        .map(|epic| (epic.id, epic.name.as_str()))
        .collect();
    let jobs = board.jobs.map(|links| jobs_by_ticket(&links, now));
    let mut page = Page::first(tickets, limit);
    let items = std::mem::take(&mut page.items);
    Ok(Answer {
        as_of: now,
        data: Page {
            total: page.total,
            returned: page.returned,
            items: items
                .into_iter()
                .map(|summary| {
                    let assignee = name_of(summary.ticket.assignee_character_id);
                    row(summary, &epic_names, assignee, jobs.as_ref())
                })
                .collect(),
        },
        notes,
    })
}

fn pick_epics(wanted: &str, epics: &[Epic]) -> Result<Vec<OrderId>, ToolFailure> {
    let found: Vec<OrderId> = epics
        .iter()
        .filter(|epic| matches(&epic.name, Some(wanted)))
        .map(|epic| epic.id)
        .collect();
    if !found.is_empty() {
        return Ok(found);
    }
    let current = epics.iter().filter(|epic| !epic.archived);
    let current = shortened(current.map(|epic| epic.name.as_str()));
    Err(ToolFailure::invalid(if current.is_empty() {
        "No such Epic. The user has none on the Board.".to_string()
    } else {
        format!("No such Epic. On the Board: {current}.")
    }))
}

fn is_startable(summary: &OrderTicketSummary) -> bool {
    summary.ticket.status == TicketStatus::Todo && summary.blocked_by.is_empty()
}

fn is_unrecorded(summary: &OrderTicketSummary) -> bool {
    summary
        .recording
        .is_some_and(|recording| recording.state != RecordingState::Recorded)
}

/// `ISK-9` comes before `ISK-10`, which it doesn't as text.
fn number(display_id: &str) -> u64 {
    display_id
        .rsplit('-')
        .next()
        .and_then(|digits| digits.parse().ok())
        .unwrap_or(u64::MAX)
}

fn notes(tickets: &[OrderTicketSummary], jobs_known: bool) -> Vec<String> {
    let mut notes = Vec::new();
    let forgotten = tickets
        .iter()
        .filter(|summary| summary.ticket.status == TicketStatus::Complete && is_unrecorded(summary))
        .count();
    if forgotten > 0 {
        notes.push(format!(
            "{forgotten} of these complete tickets aren't fully recorded as inventory, so the \
             stock in ISK Works is missing their result."
        ));
    }
    if tickets
        .iter()
        .any(|summary| !summary.blocked_by.is_empty() && summary.ticket.epics().is_empty())
    {
        notes.push(
            "Tickets without an Epic don't look at stock, so one can wait for a material the user \
             already has. Check with get_inventory."
                .to_string(),
        );
    }
    if tickets
        .iter()
        .any(|summary| summary.ticket.kind == TicketKind::Invention && is_startable(summary))
    {
        notes.push(
            "Invention tickets don't track their materials: whether the datacores, decryptor and \
             blueprint copies are there isn't checked."
                .to_string(),
        );
    }
    if !jobs_known {
        notes.push("The jobs linked to tickets could not be loaded.".to_string());
    }
    notes
}

fn jobs_by_ticket(links: &[TicketIndustryJob], now: DateTime<Utc>) -> HashMap<TicketId, Jobs> {
    let mut by_ticket: HashMap<TicketId, Jobs> = HashMap::new();
    for link in links {
        let jobs = by_ticket.entry(link.ticket_id).or_default();
        jobs.linked += 1;
        match job_status(&link.job.status, link.job.end_date, now) {
            Some(JobStatus::Ready) => jobs.ready += 1,
            Some(JobStatus::Delivered) => jobs.delivered += 1,
            _ => {}
        }
        jobs.last_ends_at = jobs.last_ends_at.max(Some(link.job.end_date));
    }
    by_ticket
}

fn row(
    summary: OrderTicketSummary,
    epic_names: &HashMap<OrderId, &str>,
    assignee: Option<&str>,
    jobs: Option<&HashMap<TicketId, Jobs>>,
) -> TicketRow {
    let startable = is_startable(&summary);
    let mut waiting_for = waiting_for(&summary.blocked_by);
    let waiting_for_total = waiting_for.len();
    waiting_for.truncate(MAX_WAITING_FOR);
    let ticket = summary.ticket;
    TicketRow {
        kind: ticket.kind.into(),
        status: ticket.status.into(),
        quantity: ticket.quantity,
        runs: ticket.execution_snapshot.as_ref().map(|plan| plan.runs),
        epics: ticket
            .epics()
            .iter()
            .filter_map(|id| epic_names.get(id).map(ToString::to_string))
            .collect(),
        assignee: assignee.map(ToString::to_string),
        startable,
        waiting_for,
        waiting_for_total,
        recorded: summary.recording.map(|recording| recording.state.into()),
        jobs: jobs.map(|jobs| {
            jobs.get(&ticket.id)
                .map_or_else(Jobs::default, |jobs| Jobs {
                    linked: jobs.linked,
                    ready: jobs.ready,
                    delivered: jobs.delivered,
                    last_ends_at: jobs.last_ends_at,
                })
        }),
        estimated_cost: estimated_cost(&ticket).map(|cost| isk(cost.0)),
        completed_at: ticket.completed_at,
        notes: short_note(&ticket.notes),
        ticket: ticket.display_id,
        title: ticket.captured_name,
    }
}

/// One entry per item, as on the Board: a combined ticket has a copy of
/// each of its members' needs.
fn waiting_for(blockers: &[TicketBlockerRef]) -> Vec<WaitingFor> {
    let mut by_item: Vec<(i64, WaitingFor)> = Vec::new();
    for blocker in blockers {
        let supplier = blocker.representative_fulfilling_ticket_display_id.clone();
        let supplier_status = blocker
            .representative_fulfilling_ticket_status
            .map(Into::into);
        match by_item.iter_mut().find(|(id, _)| *id == blocker.type_id) {
            Some((_, listed)) => {
                listed.quantity = listed.quantity.saturating_add(blocker.outstanding_quantity);
                if listed.ticket.is_none() {
                    listed.ticket = supplier;
                    listed.ticket_status = supplier_status;
                }
            }
            None => by_item.push((
                blocker.type_id,
                WaitingFor {
                    item: blocker.captured_name.clone(),
                    source: blocker.kind.into(),
                    quantity: blocker.outstanding_quantity,
                    ticket: supplier,
                    ticket_status: supplier_status,
                },
            )),
        }
    }
    by_item.into_iter().map(|(_, waiting)| waiting).collect()
}

fn estimated_cost(ticket: &Ticket) -> Option<Money> {
    match &ticket.invention_snapshot {
        Some(invention) => invention
            .attempt_cost?
            .checked_mul_quantity(ticket.quantity?)
            .ok(),
        None => ticket.total_production_cost.or(ticket.estimated_line_total),
    }
}

fn short_note(note: &str) -> Option<String> {
    let note = note.trim();
    if note.is_empty() {
        return None;
    }
    let mut short: String = note.chars().take(MAX_NOTE_CHARS).collect();
    if short.len() < note.len() {
        short.push('…');
    }
    Some(short)
}

#[cfg(test)]
mod tests {
    use iskworks_core::order::{
        derive_recording_summary, ObservedIndustryJob, RequirementKind, TicketOperation,
        TicketPrerequisiteId,
    };
    use serde_json::{json, Value};
    use uuid::Uuid;

    use super::*;

    const ISHTAR: OrderId = OrderId(Uuid::from_u128(101));
    const RIFTERS: OrderId = OrderId(Uuid::from_u128(102));
    const KIRA: ConnectedCharacterId = ConnectedCharacterId(Uuid::from_u128(201));

    fn now() -> DateTime<Utc> {
        "2027-01-02T12:00:00Z".parse().unwrap()
    }

    fn args(value: Value) -> ListTicketsArgs {
        serde_json::from_value(value).unwrap()
    }

    /// Ticket `ISK-<n>`, with `more` on top of the required fields.
    fn ticket(n: u128, kind: &str, status: &str, more: Value) -> OrderTicketSummary {
        let mut ticket = json!({
            "id": Uuid::from_u128(n), "workspaceId": Uuid::nil(), "ownerId": Uuid::nil(),
            "displayId": format!("ISK-{n}"), "kind": kind, "status": status,
            "capturedName": format!("Item {n}"), "quantity": 10, "notes": "",
            "createdAt": "2027-01-01T00:00:00Z", "updatedAt": "2027-01-01T00:00:00Z",
        });
        let fields = ticket.as_object_mut().unwrap();
        fields.extend(more.as_object().unwrap().clone());
        OrderTicketSummary {
            ticket: serde_json::from_value(ticket).unwrap(),
            blocked_by: Vec::new(),
            prerequisites: Vec::new(),
            recording: (kind != "generic").then(|| derive_recording_summary(10, 0)),
            recordings: Vec::new(),
        }
    }

    fn blocker(type_id: i64, quantity: u64, supplier: Option<&str>) -> TicketBlockerRef {
        TicketBlockerRef {
            prerequisite_id: TicketPrerequisiteId::new(),
            kind: RequirementKind::Buy,
            type_id,
            captured_name: format!("Material {type_id}"),
            outstanding_quantity: quantity,
            representative_fulfilling_ticket_id: None,
            representative_fulfilling_ticket_display_id: supplier.map(Into::into),
            representative_fulfilling_ticket_status: supplier.map(|_| TicketStatus::InProgress),
        }
    }

    fn blocked(
        mut summary: OrderTicketSummary,
        blockers: Vec<TicketBlockerRef>,
    ) -> OrderTicketSummary {
        summary.blocked_by = blockers;
        summary
    }

    fn job(ticket: u128, status: &str, ends: &str) -> TicketIndustryJob {
        TicketIndustryJob {
            ticket_id: TicketId(Uuid::from_u128(ticket)),
            job: ObservedIndustryJob {
                connection_id: KIRA,
                job_id: 1,
                activity_id: 1,
                blueprint_type_id: 1,
                product_type_id: None,
                facility_id: 1,
                runs: 1,
                cost: None,
                status: status.into(),
                start_date: now(),
                end_date: ends.parse().unwrap(),
                pause_date: None,
            },
            last_seen_at: now(),
            successful_runs: None,
        }
    }

    fn board(tickets: Vec<OrderTicketSummary>) -> Board {
        let epic = |id, name: &str, archived| Epic {
            id,
            name: name.into(),
            archived,
        };
        Board {
            tickets,
            epics: vec![
                epic(ISHTAR, "Ishtar run", false),
                epic(RIFTERS, "Rifters", false),
                epic(OrderId::new(), "Old one", true),
            ],
            characters: HashMap::from([
                (KIRA, "Kira Vantor".to_string()),
                (ConnectedCharacterId::new(), "Mox".to_string()),
            ]),
            jobs: Some(Vec::new()),
        }
    }

    fn shown(tickets: Vec<OrderTicketSummary>, filter: Value) -> Value {
        let answer = tickets_answer(board(tickets), &args(filter), now()).unwrap();
        serde_json::to_value(answer).unwrap()
    }

    fn ids(shown: &Value) -> Vec<&str> {
        let items = shown["data"]["items"].as_array().unwrap().iter();
        items.map(|item| item["ticket"].as_str().unwrap()).collect()
    }

    fn several() -> Vec<OrderTicketSummary> {
        let epic = json!({"orderId": ISHTAR});
        vec![
            ticket(10, "manufacturing", "todo", epic.clone()),
            ticket(
                9,
                "acquisition",
                "todo",
                json!({"assigneeCharacterId": KIRA}),
            ),
            blocked(
                ticket(2, "manufacturing", "todo", epic.clone()),
                vec![blocker(34, 5, None)],
            ),
            ticket(11, "reaction", "inProgress", epic),
            ticket(
                3,
                "generic",
                "complete",
                json!({"completedAt": "2027-01-01T01:00:00Z"}),
            ),
            ticket(
                4,
                "acquisition",
                "complete",
                json!({"completedAt": "2027-01-02T01:00:00Z"}),
            ),
            ticket(5, "acquisition", "canceled", json!({})),
            ticket(
                6,
                "acquisition",
                "canceled",
                json!({"mergedIntoTicketId": Uuid::from_u128(4)}),
            ),
            ticket(
                7,
                "acquisition",
                "todo",
                json!({"archivedAt": "2027-01-01T01:00:00Z"}),
            ),
        ]
    }

    #[test]
    fn open_tickets_come_in_the_order_to_act_on_them() {
        let open = shown(several(), json!({}));
        assert_eq!(ids(&open), ["ISK-11", "ISK-9", "ISK-10", "ISK-2"]);
        let startable: Vec<bool> = open["data"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["startable"].as_bool().unwrap())
            .collect();
        assert_eq!(startable, [false, true, true, false]);
        assert_eq!(open["notes"], json!([]));
    }

    #[test]
    fn filters_apply_before_the_limit() {
        let found = |filter| {
            let shown = shown(several(), filter);
            ids(&shown).join(" ")
        };
        assert_eq!(found(json!({"status": "todo"})), "ISK-9 ISK-10 ISK-2");
        assert_eq!(found(json!({"status": "inProgress"})), "ISK-11");
        assert_eq!(found(json!({"status": "complete"})), "ISK-4 ISK-3");
        assert_eq!(found(json!({"status": "canceled"})), "ISK-5");
        assert_eq!(found(json!({"startable": true})), "ISK-9 ISK-10");
        assert_eq!(found(json!({"unrecorded": true})), "ISK-4");
        assert_eq!(found(json!({"kind": "manufacturing"})), "ISK-10 ISK-2");
        assert_eq!(found(json!({"epic": "ISHTAR"})), "ISK-11 ISK-10 ISK-2");
        assert_eq!(found(json!({"character": "kira vantor"})), "ISK-9");
        let cut = shown(several(), json!({"limit": 1}));
        assert_eq!((&cut["data"]["total"], ids(&cut).len()), (&json!(4), 1));
    }

    #[test]
    fn a_filter_that_cannot_match_is_an_error() {
        let refused = |filter| {
            tickets_answer(board(several()), &args(filter), now())
                .unwrap_err()
                .message
        };
        assert_eq!(
            refused(json!({"epic": "Nope"})),
            "No such Epic. On the Board: Ishtar run, Rifters."
        );
        assert_eq!(
            refused(json!({"character": "Nobody"})),
            "No such character. Connected: Kira Vantor, Mox."
        );
        assert!(refused(json!({"startable": true, "status": "complete"})).contains("open or todo"));
        assert!(serde_json::from_value::<ListTicketsArgs>(json!({"state": "open"})).is_err());
    }

    #[test]
    fn a_combined_ticket_is_in_every_epic_and_lists_each_material_once() {
        let combined = ticket(
            8,
            "manufacturing",
            "todo",
            json!({
                "operations": [
                    TicketOperation { order_id: ISHTAR, occurrence_key: "a".into() },
                    TicketOperation { order_id: RIFTERS, occurrence_key: "b".into() },
                ],
                "assigneeCharacterId": KIRA,
                "executionSnapshot": {"runs": 4, "blueprint": null, "facility": null,
                    "durationSeconds": null, "installationCost": null, "materialValue": null},
                "totalProductionCost": "1500.5", "estimatedLineTotal": "7",
                "notes": " Use the Raitaru ",
            }),
        );
        let combined = || {
            let blockers = vec![
                blocker(34, 5, None),
                blocker(35, 1, None),
                blocker(34, 7, Some("ISK-3")),
            ];
            let OrderTicketSummary { ticket, .. } = &combined;
            let mut copy = several().remove(0);
            copy.ticket = ticket.clone();
            blocked(copy, blockers)
        };
        let mut both = board(vec![combined()]);
        both.jobs = Some(vec![
            job(8, "active", "2027-01-02T11:00:00Z"),
            job(8, "delivered", "2027-01-01T11:00:00Z"),
            job(8, "active", "2027-01-03T11:00:00Z"),
        ]);
        let answer = tickets_answer(both, &args(json!({"epic": "rifters"})), now()).unwrap();
        let shown_both = serde_json::to_value(answer).unwrap();
        assert_eq!(
            shown_both["data"]["items"][0],
            json!({
                "ticket": "ISK-8", "kind": "manufacturing", "status": "todo", "title": "Item 8",
                "quantity": 10, "runs": 4, "epics": ["Ishtar run", "Rifters"],
                "assignee": "Kira Vantor", "startable": false,
                "waitingFor": [
                    {"item": "Material 34", "source": "buy", "quantity": 12, "ticket": "ISK-3",
                     "ticketStatus": "inProgress"},
                    {"item": "Material 35", "source": "buy", "quantity": 1, "ticket": null,
                     "ticketStatus": null},
                ],
                "waitingForTotal": 2, "recorded": "not",
                "jobs": {"linked": 3, "ready": 1, "delivered": 1,
                         "lastEndsAt": "2027-01-03T11:00:00Z"},
                "estimatedCost": "1500.50", "completedAt": null, "notes": "Use the Raitaru",
            })
        );
        assert_eq!(
            ids(&shown(vec![combined()], json!({"epic": "ishtar"}))).len(),
            1
        );
    }

    #[test]
    fn costs_come_from_the_plan_of_each_kind() {
        let cost = |kind, more| {
            shown(vec![ticket(1, kind, "todo", more)], json!({}))["data"]["items"][0]
                ["estimatedCost"]
                .clone()
        };
        assert_eq!(
            cost("acquisition", json!({"estimatedLineTotal": "70"})),
            "70.00"
        );
        assert!(cost("acquisition", json!({})).is_null());
        let invention = |attempt_cost: Value| {
            json!({"quantity": 3, "inventionSnapshot": {
                "sourceBlueprintTypeId": 1, "sourceBlueprintName": "Vexor Blueprint",
                "productTypeId": 2, "productName": "Ishtar", "decryptor": null, "chance": "0.3",
                "copy": {"materialEfficiency": 2, "timeEfficiency": 4, "runs": 1},
                "materials": [], "attemptCost": attempt_cost,
            }})
        };
        assert_eq!(cost("invention", invention(json!("2.5"))), "7.50");
        assert!(cost("invention", invention(Value::Null)).is_null());
    }

    #[test]
    fn notes_say_what_the_list_cannot_know() {
        let note = |tickets, filter| {
            let notes = shown(tickets, filter)["notes"].clone();
            let notes = notes.as_array().unwrap().clone();
            assert_eq!(notes.len(), 1, "{notes:?}");
            notes[0].as_str().unwrap().to_string()
        };
        let standalone = blocked(
            ticket(1, "manufacturing", "todo", json!({})),
            vec![blocker(34, 1, None)],
        );
        assert!(note(vec![standalone], json!({})).contains("get_inventory"));
        let invention = ticket(1, "invention", "todo", json!({}));
        assert!(note(vec![invention], json!({})).contains("datacores"));
        assert!(note(several(), json!({"unrecorded": true})).starts_with("1 of these"));

        let mut unknown = board(vec![ticket(1, "acquisition", "todo", json!({}))]);
        unknown.jobs = None;
        let answer = tickets_answer(unknown, &args(json!({})), now()).unwrap();
        assert!(answer.notes[0].contains("could not be loaded"));
        assert!(answer.data.items[0].jobs.is_none());
    }

    #[test]
    fn long_notes_are_cut_between_characters() {
        assert_eq!(short_note("  "), None);
        assert_eq!(short_note(&"é".repeat(200)).unwrap(), "é".repeat(200));
        let cut = short_note(&"é".repeat(201)).unwrap();
        assert_eq!(cut, format!("{}…", "é".repeat(200)));
    }
}
