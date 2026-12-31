//! `get_skills`: what one character has trained and is training.

use chrono::{DateTime, Utc};
use iskworks_app::{CharacterRosterEntry, SkillCatalogueResponse};
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::mcp::response::{matches, pick_character, Answer, ToolFailure};
use crate::mcp::McpServer;
use crate::workspace_context;

/// The groups that matter to industry, shown without a search.
const DEFAULT_GROUPS: [&str; 5] = [
    "Science",
    "Production",
    "Resource Processing",
    "Trade",
    "Planet Management",
];
const MAX_FOUND: usize = 100;

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct GetSkillsArgs {
    /// One of the user's characters. The name, in any case.
    pub(crate) character: String,
    /// Any skill whose name or group contains this, untrained ones too.
    /// Without it: the trained skills for industry, trade and planets.
    pub(crate) search: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Skills {
    character: String,
    /// An Alpha clone can use many skills only up to a lower level.
    alpha_clone: Option<bool>,
    total_skill_points: Option<i64>,
    unallocated_skill_points: Option<i64>,
    synced_at: Option<DateTime<Utc>>,
    /// In training order. Null when unknown.
    queue: Option<Vec<QueuedSkill>>,
    /// Null when unknown.
    groups: Option<Vec<SkillGroup>>,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct QueuedSkill {
    skill: String,
    /// The level being trained.
    level: i64,
    /// Null while the queue is paused.
    finishes_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct SkillGroup {
    group: String,
    skills: Vec<Skill>,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct Skill {
    name: String,
    /// Trained level, 0 to 5.
    level: i16,
    /// The level in effect, when an Alpha clone lowers it. Otherwise left
    /// out.
    #[serde(skip_serializing_if = "Option::is_none")]
    active_level: Option<i16>,
}

#[tool_router(router = skills_router, vis = "pub(crate)")]
impl McpServer {
    #[tool(
        name = "get_skills",
        description = "One character's skill points, training queue and skill levels.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn get_skills(
        &self,
        Parameters(args): Parameters<GetSkillsArgs>,
    ) -> Result<Json<Answer<Skills>>, ToolFailure> {
        let now = Utc::now();
        let (workspace_id, _) = workspace_context(&self.state).await?;
        let roster = self
            .state
            .character_roster_service()?
            .list(workspace_id)
            .await?;
        let entry = pick_entry(&args.character, roster)?;
        let catalogue = self
            .state
            .skill_catalogue_service()?
            .catalogue(workspace_id, Some(entry.connection_id), now)
            .await?
            .ok_or_else(|| ToolFailure::invalid("That character was just disconnected."))?;
        Ok(Json(skills_answer(entry, catalogue, &args, now)))
    }
}

fn pick_entry(
    wanted: &str,
    mut roster: Vec<CharacterRosterEntry>,
) -> Result<CharacterRosterEntry, ToolFailure> {
    let names = roster.iter().map(|entry| entry.character_name.as_str());
    let name = pick_character(wanted, names.collect())?.to_string();
    roster.retain(|entry| entry.character_name == name);
    Ok(roster.remove(0))
}

fn skills_answer(
    entry: CharacterRosterEntry,
    response: SkillCatalogueResponse,
    args: &GetSkillsArgs,
    now: DateTime<Utc>,
) -> Answer<Skills> {
    let name = entry.character_name;
    let character = response.character;
    let scope_missing = character
        .as_ref()
        .is_some_and(|character| character.skills_scope_missing);
    let known = character
        .as_ref()
        .is_some_and(|character| character.total_sp.is_some());

    let mut notes = Vec::new();
    if scope_missing {
        notes.push(format!(
            "{name}'s skills are unknown: ISK Works has no permission to read them. The user can \
             grant it by reconnecting the character."
        ));
    } else if !known {
        notes.push(format!("{name}'s skills haven't been synced yet."));
    } else if !response.skill_data_available {
        notes.push("This server has no skill data to name the skills with.".to_string());
    }

    let queue = if entry.training_queue_scope_missing {
        notes.push(format!(
            "{name}'s skill queue is unknown: ISK Works has no permission to read it."
        ));
        None
    } else if entry.training_observed_at.is_none() {
        None
    } else {
        // EVE keeps finished entries until the next login.
        let queue: Vec<QueuedSkill> = entry
            .training_queue
            .into_iter()
            .filter(|skill| skill.finish_date.is_none_or(|finish| finish > now))
            .map(|skill| QueuedSkill {
                skill: skill
                    .skill_name
                    .unwrap_or_else(|| format!("Skill {}", skill.skill_id)),
                level: skill.finished_level,
                finishes_at: skill.finish_date,
            })
            .collect();
        if queue.is_empty() {
            notes.push(format!("{name} isn't training anything."));
        } else if queue.iter().all(|skill| skill.finishes_at.is_none()) {
            notes.push(format!("{name}'s skill queue is paused."));
        }
        Some(queue)
    };

    let groups = (known && response.skill_data_available).then(|| {
        let mut found = 0;
        let mut groups: Vec<SkillGroup> = Vec::new();
        for skill in response.catalogue.skills {
            let Some(progress) = skill.progress else {
                continue;
            };
            let definition = skill.definition;
            let wanted = match args.search.as_deref() {
                Some(search) => {
                    matches(&definition.name, Some(search))
                        || matches(&definition.group_name, Some(search))
                }
                None => {
                    progress.trained_level > 0
                        && DEFAULT_GROUPS.contains(&definition.group_name.as_str())
                }
            };
            if !wanted {
                continue;
            }
            found += 1;
            if args.search.is_some() && found > MAX_FOUND {
                continue;
            }
            let shown = Skill {
                name: definition.name,
                level: progress.trained_level,
                active_level: (progress.active_level != progress.trained_level)
                    .then_some(progress.active_level),
            };
            match groups.last_mut() {
                Some(group) if group.group == definition.group_name => group.skills.push(shown),
                _ => groups.push(SkillGroup {
                    group: definition.group_name,
                    skills: vec![shown],
                }),
            }
        }
        if args.search.is_some() && found > MAX_FOUND {
            notes.push(format!(
                "{found} skills match; only the first {MAX_FOUND} are listed."
            ));
        }
        groups
    });

    Answer {
        as_of: now,
        data: Skills {
            alpha_clone: character
                .as_ref()
                .filter(|_| known)
                .map(|character| character.alpha_detected),
            total_skill_points: character.as_ref().and_then(|c| c.total_sp),
            unallocated_skill_points: character.as_ref().and_then(|c| c.unallocated_sp),
            synced_at: character.as_ref().and_then(|c| c.observed_at),
            character: name,
            queue,
            groups,
        },
        notes,
    }
}

#[cfg(test)]
mod tests {
    use iskworks_app::{SkillCatalogueCharacter, SkillQueueEntryDto};
    use iskworks_core::skills::{CatalogueSkill, SkillCatalogue, SkillProgress, SkillState};
    use iskworks_sde::{SkillAttribute, SkillDefinition};

    use super::*;
    use crate::mcp::tools::overview::tests::entry;

    fn now() -> DateTime<Utc> {
        "2026-12-31T12:00:00Z".parse().unwrap()
    }

    fn skill(name: &str, group: &str, trained: i16, active: i16) -> CatalogueSkill {
        CatalogueSkill {
            definition: SkillDefinition {
                type_id: 1,
                name: name.into(),
                group_id: 1,
                group_name: group.into(),
                rank: 1,
                primary_attribute: SkillAttribute::Memory,
                secondary_attribute: SkillAttribute::Intelligence,
                omega_only: false,
                prerequisites: vec![],
            },
            sp_per_level: [0; 5],
            progress: Some(SkillProgress {
                trained_level: trained,
                active_level: active,
                skillpoints: 0,
                state: SkillState::CanTrain,
                queued_to_level: None,
                seconds_to_next_level: None,
                estimated: false,
            }),
        }
    }

    fn catalogue(synced: bool, scope_missing: bool) -> SkillCatalogueResponse {
        let mut skills = vec![
            skill("Industry", "Production", 5, 3),
            skill("Mass Production", "Production", 4, 4),
            skill("Capital Ship Construction", "Production", 0, 0),
            skill("Accounting", "Trade", 5, 5),
            skill("Gunnery", "Gunnery", 5, 5),
        ];
        if !synced {
            skills.iter_mut().for_each(|skill| skill.progress = None);
        }
        SkillCatalogueResponse {
            skill_data_available: true,
            character: Some(SkillCatalogueCharacter {
                connection_id: iskworks_core::ConnectedCharacterId::new(),
                name: "Kira".into(),
                skills_scope_missing: scope_missing,
                observed_at: synced.then(now),
                total_sp: synced.then_some(5_000_000),
                unallocated_sp: synced.then_some(100),
                alpha_detected: true,
                attributes: None,
                rate: None,
            }),
            catalogue: SkillCatalogue {
                groups: vec![],
                skills,
                rate: None,
            },
        }
    }

    fn queued(level: i64, finish: Option<&str>) -> SkillQueueEntryDto {
        SkillQueueEntryDto {
            skill_id: 3380,
            skill_name: Some("Industry".into()),
            finished_level: level,
            queue_position: 0,
            start_date: None,
            finish_date: finish.map(|at| at.parse().unwrap()),
            training_start_sp: None,
            level_start_sp: None,
            level_end_sp: None,
            current_trained_level: None,
        }
    }

    fn kira(queue: Vec<SkillQueueEntryDto>) -> CharacterRosterEntry {
        CharacterRosterEntry {
            training_queue: queue,
            training_observed_at: Some(now()),
            ..entry("Kira", None, Some(1))
        }
    }

    fn args(search: Option<&str>) -> GetSkillsArgs {
        GetSkillsArgs {
            character: "kira".into(),
            search: search.map(Into::into),
        }
    }

    /// Every skill as "group: name level", then "/active" when it differs.
    fn listed(answer: &Answer<Skills>) -> Vec<String> {
        let groups = answer.data.groups.as_ref().unwrap().iter();
        groups
            .flat_map(|group| {
                group.skills.iter().map(|skill| {
                    let active = skill.active_level.map(|level| format!("/{level}"));
                    let active = active.unwrap_or_default();
                    format!("{}: {} {}{active}", group.group, skill.name, skill.level)
                })
            })
            .collect()
    }

    #[test]
    fn without_a_search_it_lists_trained_industry_skills() {
        let queue = vec![
            queued(4, Some("2026-12-31T11:00:00Z")),
            queued(5, Some("2027-01-02T00:00:00Z")),
        ];
        let answer = skills_answer(kira(queue), catalogue(true, false), &args(None), now());
        assert_eq!(
            listed(&answer),
            [
                "Production: Industry 5/3",
                "Production: Mass Production 4",
                "Trade: Accounting 5",
            ]
        );
        assert_eq!(answer.data.groups.as_ref().unwrap().len(), 2);
        assert_eq!(answer.data.alpha_clone, Some(true));
        let queue = answer.data.queue.unwrap();
        assert_eq!((queue.len(), queue[0].level), (1, 5), "the first is done");
        assert!(answer.notes.is_empty());
    }

    #[test]
    fn a_search_looks_at_names_and_groups_and_shows_untrained_skills() {
        let find = |search| {
            let answer = skills_answer(
                kira(vec![]),
                catalogue(true, false),
                &args(Some(search)),
                now(),
            );
            listed(&answer).len()
        };
        assert_eq!(find("CAPITAL"), 1);
        assert_eq!(find("production"), 3);
        assert_eq!(find("gunn"), 1);
        assert_eq!(find("nothing"), 0);
    }

    #[test]
    fn unknown_is_null_with_a_reason() {
        let answer = skills_answer(kira(vec![]), catalogue(false, true), &args(None), now());
        assert!(answer.data.groups.is_none() && answer.data.alpha_clone.is_none());
        assert!(answer.notes[0].contains("no permission to read them"));
        assert!(answer.notes[1].contains("isn't training"));

        let mut no_queue = kira(vec![]);
        no_queue.training_queue_scope_missing = true;
        let answer = skills_answer(no_queue, catalogue(false, false), &args(None), now());
        assert!(answer.data.queue.is_none());
        assert!(answer.notes[0].contains("haven't been synced"));
        assert!(answer.notes[1].contains("queue is unknown"));

        let paused = kira(vec![queued(5, None)]);
        let answer = skills_answer(paused, catalogue(true, false), &args(None), now());
        assert_eq!(answer.notes, ["Kira's skill queue is paused."]);
    }

    #[test]
    fn a_long_result_is_cut_and_says_so() {
        let mut many = catalogue(true, false);
        many.catalogue.skills = (0..130)
            .map(|n| skill(&format!("Skill {n}"), "Gunnery", 1, 1))
            .collect();
        let answer = skills_answer(
            kira(vec![queued(5, None)]),
            many,
            &args(Some("skill")),
            now(),
        );
        assert_eq!(listed(&answer).len(), MAX_FOUND);
        assert!(answer.notes[1].starts_with("130 skills match"));
    }

    #[test]
    fn the_character_is_found_by_name() {
        let roster = || vec![entry("Mox", None, None), entry("Kira", None, None)];
        assert_eq!(pick_entry("KIRA", roster()).unwrap().character_name, "Kira");
        assert!(pick_entry("Kir", roster())
            .unwrap_err()
            .message
            .contains("Kira, Mox"));
    }
}
