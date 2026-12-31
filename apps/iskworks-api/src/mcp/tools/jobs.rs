//! `list_jobs`: industry jobs, running or finished.

use std::collections::HashMap;

use chrono::{DateTime, Duration, NaiveDate, Utc};
use iskworks_app::{ActiveJobs, JobCharacter, JobHistoryView, JobView, JobsSyncState};
use iskworks_core::{ConnectedCharacterId, IndustryActivity, JobStatus};
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::mcp::response::{isk, limit, pick_character, Answer, Page, ToolFailure};
use crate::mcp::McpServer;
use crate::workspace_context;

const DEFAULT_HISTORY_DAYS: i64 = 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) enum JobsState {
    Active,
    Ready,
    Finished,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Activity {
    Manufacturing,
    TimeEfficiencyResearch,
    MaterialEfficiencyResearch,
    Copying,
    ReverseEngineering,
    Invention,
    Reaction,
    Other,
}

impl From<IndustryActivity> for Activity {
    fn from(activity: IndustryActivity) -> Self {
        match activity {
            IndustryActivity::Manufacturing => Self::Manufacturing,
            IndustryActivity::TimeEfficiencyResearch => Self::TimeEfficiencyResearch,
            IndustryActivity::MaterialEfficiencyResearch => Self::MaterialEfficiencyResearch,
            IndustryActivity::Copying => Self::Copying,
            IndustryActivity::ReverseEngineering => Self::ReverseEngineering,
            IndustryActivity::Invention => Self::Invention,
            IndustryActivity::Reaction => Self::Reaction,
            IndustryActivity::Other => Self::Other,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Status {
    Active,
    Paused,
    Ready,
    Delivered,
    Cancelled,
    Reverted,
}

impl From<JobStatus> for Status {
    fn from(status: JobStatus) -> Self {
        match status {
            JobStatus::Active => Self::Active,
            JobStatus::Paused => Self::Paused,
            JobStatus::Ready => Self::Ready,
            JobStatus::Delivered => Self::Delivered,
            JobStatus::Cancelled => Self::Cancelled,
            JobStatus::Reverted => Self::Reverted,
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ListJobsArgs {
    /// `active` for jobs still occupying a slot, including ones ready to
    /// deliver; `ready` for only those waiting to be delivered; `finished`
    /// for delivered and cancelled ones.
    pub(crate) state: JobsState,
    /// Only this character's jobs. The name, in any case.
    pub(crate) character: Option<String>,
    /// Only this kind of job.
    pub(crate) activity: Option<Activity>,
    /// First day (UTC) of finished jobs to include, as YYYY-MM-DD. Default:
    /// 30 days up to `to`.
    pub(crate) from: Option<NaiveDate>,
    /// Last day (UTC) of finished jobs to include, as YYYY-MM-DD. Default:
    /// today.
    pub(crate) to: Option<NaiveDate>,
    /// How many jobs to return, 1 to 50. Default 20.
    pub(crate) limit: Option<u32>,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Job {
    activity: Activity,
    /// `ready` means finished in game and waiting to be delivered, which
    /// frees the slot.
    status: Status,
    product: Option<String>,
    blueprint: Option<String>,
    runs: i64,
    /// Finished jobs only. For invention, how many runs succeeded.
    successful_runs: Option<i64>,
    character: Option<String>,
    facility: Option<String>,
    solar_system: Option<String>,
    started_at: Option<DateTime<Utc>>,
    /// When the job ends or ended.
    ends_at: Option<DateTime<Utc>>,
    /// Finished jobs only.
    completed_at: Option<DateTime<Utc>>,
    /// ISK paid to install the job.
    installation_cost: Option<String>,
    /// The ISK Works ticket this job is linked to.
    ticket: Option<String>,
}

#[tool_router(router = jobs_router, vis = "pub(crate)")]
impl McpServer {
    #[tool(
        name = "list_jobs",
        description = "Industry jobs (manufacturing, reactions, research, copying, invention) of \
                       the user's characters. Active and ready jobs come soonest-ending first, \
                       finished ones newest first.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn list_jobs(
        &self,
        Parameters(args): Parameters<ListJobsArgs>,
    ) -> Result<Json<Answer<Page<Job>>>, ToolFailure> {
        let now = Utc::now();
        let (workspace_id, _) = workspace_context(&self.state).await?;
        let service = self.state.jobs_service()?;
        let answer = match args.state {
            JobsState::Active | JobsState::Ready => {
                if args.from.is_some() || args.to.is_some() {
                    return Err(ToolFailure::invalid(
                        "from and to only apply to finished jobs.",
                    ));
                }
                active_answer(service.active(workspace_id, now).await?, &args, now)?
            }
            JobsState::Finished => {
                let (from, to) = history_range(&args, now.date_naive());
                finished_answer(
                    service.history(workspace_id, from, to, now).await?,
                    &args,
                    now,
                )?
            }
        };
        Ok(Json(answer))
    }
}

fn history_range(args: &ListJobsArgs, today: NaiveDate) -> (NaiveDate, NaiveDate) {
    let to = args.to.unwrap_or(today);
    let from = args
        .from
        .unwrap_or(to - Duration::days(DEFAULT_HISTORY_DAYS - 1));
    (from, to)
}

fn active_answer(
    active: ActiveJobs,
    args: &ListJobsArgs,
    now: DateTime<Utc>,
) -> Result<Answer<Page<Job>>, ToolFailure> {
    let notes = sync_notes(&active.characters);
    let mut jobs = active.jobs;
    if args.state == JobsState::Ready {
        jobs.retain(|job| job.status == JobStatus::Ready);
    }
    answer(jobs, &active.characters, notes, args, now)
}

fn finished_answer(
    history: JobHistoryView,
    args: &ListJobsArgs,
    now: DateTime<Utc>,
) -> Result<Answer<Page<Job>>, ToolFailure> {
    let mut notes = sync_notes(&history.characters);
    match history.earliest_observed_at.map(|at| at.date_naive()) {
        Some(first) if history.from < first => notes.push(format!(
            "ISK Works has recorded jobs since {first}; earlier ones are unknown, not absent."
        )),
        None => notes.push("ISK Works hasn't recorded any jobs yet.".to_string()),
        Some(_) => {}
    }
    answer(history.jobs, &history.characters, notes, args, now)
}

fn answer(
    jobs: Vec<JobView>,
    characters: &[JobCharacter],
    notes: Vec<String>,
    args: &ListJobsArgs,
    now: DateTime<Utc>,
) -> Result<Answer<Page<Job>>, ToolFailure> {
    let limit = limit(args.limit)?;
    let names: HashMap<ConnectedCharacterId, &str> = characters
        .iter()
        .map(|character| (character.connection_id, character.character_name.as_str()))
        .collect();
    let wanted = match &args.character {
        Some(name) => Some(pick_character(name, names.values().copied().collect())?),
        None => None,
    };
    let jobs = jobs
        .into_iter()
        .filter(|job| {
            wanted.is_none_or(|name| names.get(&job.connection_id) == Some(&name))
                && args
                    .activity
                    .is_none_or(|activity| Activity::from(job.activity) == activity)
        })
        .map(|job| Job {
            activity: job.activity.into(),
            status: job.status.into(),
            product: job.product_name,
            blueprint: job.blueprint_name,
            runs: job.runs,
            successful_runs: job.successful_runs,
            character: names.get(&job.connection_id).map(ToString::to_string),
            facility: job.facility_name,
            solar_system: job.solar_system_name,
            started_at: job.start_date,
            ends_at: job.end_date,
            completed_at: job.completed_date,
            installation_cost: job.cost.map(|cost| isk(cost.0)),
            ticket: job.ticket.map(|ticket| ticket.display_id),
        })
        .collect();
    Ok(Answer {
        as_of: now,
        data: Page::first(jobs, limit),
        notes,
    })
}

/// One line per character whose jobs aren't up to date.
pub(crate) fn sync_notes(characters: &[JobCharacter]) -> Vec<String> {
    characters
        .iter()
        .filter_map(|character| {
            let name = &character.character_name;
            let since = character
                .synced_at
                .map(|at| format!(" They are from {}.", at.format("%Y-%m-%d %H:%M UTC")))
                .unwrap_or_default();
            match character.sync_state {
                JobsSyncState::Ok => None,
                JobsSyncState::Stale => Some(format!("{name}'s jobs are out of date.{since}")),
                JobsSyncState::Failed => {
                    Some(format!("The last sync of {name}'s jobs failed.{since}"))
                }
                JobsSyncState::MissingScope => Some(format!(
                    "{name}'s jobs are missing: ISK Works has no permission to read them. The \
                     user can grant it by reconnecting the character."
                )),
                JobsSyncState::NeverSynced => {
                    Some(format!("{name}'s jobs haven't been synced yet."))
                }
            }
        })
        .collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use iskworks_app::{JobSlots, SlotUsage};
    use iskworks_core::order::TicketId;
    use iskworks_core::{JobTicketLink, Money, RunningJobSummary};
    use serde_json::json;
    use uuid::Uuid;

    use super::*;

    const KIRA: ConnectedCharacterId = ConnectedCharacterId(Uuid::from_u128(1));
    const MOX: ConnectedCharacterId = ConnectedCharacterId(Uuid::from_u128(2));

    fn at(value: &str) -> DateTime<Utc> {
        value.parse().unwrap()
    }

    fn character(id: ConnectedCharacterId, name: &str, sync_state: JobsSyncState) -> JobCharacter {
        JobCharacter {
            connection_id: id,
            eve_character_id: 1,
            character_name: name.into(),
            slots: JobSlots {
                manufacturing: SlotUsage {
                    used: 1,
                    max: Some(11),
                },
                ..JobSlots::default()
            },
            sync_state,
            synced_at: Some(at("2026-12-30T08:00:00Z")),
        }
    }

    fn job(
        id: ConnectedCharacterId,
        job_id: i64,
        activity: IndustryActivity,
        status: JobStatus,
    ) -> JobView {
        JobView {
            connection_id: id,
            job_id,
            activity,
            status,
            blueprint_type_id: 1,
            blueprint_name: Some("Ishtar Blueprint".into()),
            product_type_id: Some(2),
            product_name: Some("Ishtar".into()),
            runs: 2,
            successful_runs: None,
            facility_id: 3,
            facility_name: Some("Forge Two".into()),
            solar_system_name: Some("Perimeter".into()),
            start_date: Some(at("2026-12-30T01:00:00Z")),
            end_date: Some(at("2026-12-31T01:00:00Z")),
            pause_date: None,
            completed_date: None,
            cost: Some(Money("12400000.5".parse().unwrap())),
            ticket: Some(JobTicketLink {
                ticket_id: TicketId(Uuid::from_u128(9)),
                display_id: "MFG-12".into(),
            }),
        }
    }

    pub(crate) fn active() -> ActiveJobs {
        ActiveJobs {
            characters: vec![
                character(KIRA, "Kira Vantor", JobsSyncState::Ok),
                character(MOX, "Mox", JobsSyncState::Stale),
            ],
            jobs: vec![
                job(KIRA, 1, IndustryActivity::Manufacturing, JobStatus::Ready),
                job(MOX, 2, IndustryActivity::Invention, JobStatus::Active),
                job(KIRA, 3, IndustryActivity::Invention, JobStatus::Paused),
            ],
            summary: RunningJobSummary {
                running: 3,
                ready: 1,
                ending_within_day: 1,
            },
            slots: JobSlots::default(),
            synced_at: None,
        }
    }

    fn args(value: serde_json::Value) -> ListJobsArgs {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn a_job_is_told_with_its_names_and_ticket() {
        let now = at("2026-12-31T12:00:00Z");
        let answer = active_answer(active(), &args(json!({"state": "active"})), now).unwrap();
        let shown = serde_json::to_value(answer).unwrap();
        assert_eq!(shown["data"]["total"], 3);
        assert_eq!(
            shown["data"]["items"][0],
            json!({
                "activity": "manufacturing", "status": "ready", "product": "Ishtar",
                "blueprint": "Ishtar Blueprint", "runs": 2, "successfulRuns": null,
                "character": "Kira Vantor", "facility": "Forge Two", "solarSystem": "Perimeter",
                "startedAt": "2026-12-30T01:00:00Z", "endsAt": "2026-12-31T01:00:00Z",
                "completedAt": null, "installationCost": "12400000.50", "ticket": "MFG-12",
            })
        );
        assert_eq!(
            shown["notes"],
            json!(["Mox's jobs are out of date. They are from 2026-12-30 08:00 UTC."])
        );
    }

    #[test]
    fn filters_apply_before_the_limit() {
        let now = Utc::now();
        let run = |value| active_answer(active(), &args(value), now).unwrap().data;
        let kira = run(json!({"state": "active", "character": "KIRA vantor", "limit": 1}));
        assert_eq!((kira.total, kira.returned), (2, 1));
        let both = run(json!({"state": "active", "character": "Mox", "activity": "invention"}));
        assert_eq!(both.total, 1);
        let miss = active_answer(
            active(),
            &args(json!({"state": "active", "character": "Nobody"})),
            now,
        )
        .unwrap_err();
        assert_eq!(
            miss.message,
            "No such character. Connected: Kira Vantor, Mox."
        );
    }

    #[test]
    fn ready_leaves_out_jobs_still_running() {
        let run = |value| {
            let answer = active_answer(active(), &args(value), Utc::now()).unwrap();
            serde_json::to_value(answer).unwrap()
        };
        let ready = run(json!({"state": "ready", "limit": 1}));
        assert_eq!(ready["data"]["total"], 1);
        assert_eq!(ready["data"]["items"][0]["status"], "ready");
        assert_eq!(ready["notes"].as_array().unwrap().len(), 1);
        let mox = run(json!({"state": "ready", "character": "Mox"}));
        assert_eq!(mox["data"]["total"], 0);
        assert_eq!(run(json!({"state": "active"}))["data"]["total"], 3);
    }

    #[test]
    fn a_mistyped_filter_is_an_error() {
        assert!(
            serde_json::from_value::<ListJobsArgs>(json!({"state": "active", "char": "Mox"}))
                .is_err()
        );
    }

    #[test]
    fn history_defaults_to_thirty_days_and_says_where_it_starts() {
        let today = "2026-12-31".parse().unwrap();
        let (from, to) = history_range(&args(json!({"state": "finished"})), today);
        assert_eq!((from.to_string(), to), ("2026-12-02".to_string(), today));

        let history = |earliest| JobHistoryView {
            from,
            to,
            earliest_observed_at: earliest,
            kpis: iskworks_core::job_history(&[], from, to).0,
            weekly: vec![],
            jobs: vec![],
            characters: vec![],
        };
        let notes = |earliest| {
            finished_answer(
                history(earliest),
                &args(json!({"state": "finished"})),
                Utc::now(),
            )
            .unwrap()
            .notes
        };
        assert!(notes(Some(at("2026-12-20T00:00:00Z")))[0].contains("since 2026-12-20"));
        assert!(notes(Some(at("2026-10-20T00:00:00Z"))).is_empty());
        assert_eq!(notes(None).len(), 1);
    }
}
