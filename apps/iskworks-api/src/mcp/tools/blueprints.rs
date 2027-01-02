//! `list_blueprints`: the blueprints the user owns, counted by how well
//! they are researched.

use chrono::{DateTime, Utc};
use iskworks_app::CharacterRosterEntry;
use iskworks_core::{
    BlueprintActivity, BlueprintGroup, BlueprintGroupPage, BlueprintGroupQuery, BlueprintKind,
};
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::mcp::response::{limit, pick_character, shortened, Answer, Page, ToolFailure};
use crate::mcp::McpServer;
use crate::workspace_context;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) enum KindFilter {
    Original,
    Copy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
enum Kind {
    Original,
    Copy,
    Unknown,
}

impl From<BlueprintKind> for Kind {
    fn from(kind: BlueprintKind) -> Self {
        match kind {
            BlueprintKind::Original => Self::Original,
            BlueprintKind::Copy => Self::Copy,
            BlueprintKind::Unknown => Self::Unknown,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) enum UsedFor {
    Manufacturing,
    Reaction,
}

impl From<BlueprintActivity> for UsedFor {
    fn from(activity: BlueprintActivity) -> Self {
        match activity {
            BlueprintActivity::Manufacturing => Self::Manufacturing,
            BlueprintActivity::Reaction => Self::Reaction,
        }
    }
}

impl From<UsedFor> for BlueprintActivity {
    fn from(used_for: UsedFor) -> Self {
        match used_for {
            UsedFor::Manufacturing => Self::Manufacturing,
            UsedFor::Reaction => Self::Reaction,
        }
    }
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ListBlueprintsArgs {
    /// Only blueprints whose own or whose product's name contains this, in
    /// any case.
    pub(crate) search: Option<String>,
    /// Only originals or only copies.
    pub(crate) kind: Option<KindFilter>,
    /// Only blueprints for this activity.
    pub(crate) activity: Option<UsedFor>,
    /// True for only originals below ME 10 or TE 20.
    #[serde(default)]
    pub(crate) needs_research: bool,
    /// Only this character's blueprints. The name, in any case.
    pub(crate) character: Option<String>,
    /// How many entries to return, 1 to 50. Default 20.
    pub(crate) limit: Option<u32>,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Blueprints {
    /// How many originals and copies the user owns in all, whatever the
    /// filters.
    originals_owned: i64,
    copies_owned: i64,
    /// Blueprints of the same type, kind, ME and TE are one entry.
    blueprints: Page<BlueprintRow>,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BlueprintRow {
    blueprint: String,
    /// What it makes.
    product: Option<String>,
    activity: UsedFor,
    kind: Kind,
    /// ME, 0 to 10. Null for reaction formulas, which have none.
    material_efficiency: Option<u8>,
    /// TE, 0 to 20. Null for reaction formulas.
    time_efficiency: Option<u8>,
    /// How many of these the user owns.
    count: u64,
    /// Runs left on all copies together. Null for originals, which never run
    /// out.
    total_runs: Option<u64>,
    /// Runs left on the best copy: the longest single job.
    largest_runs: Option<u64>,
    /// Where most of them are, at most two places.
    held: Vec<Held>,
    /// How many places there are, including those left out of `held`.
    held_total: u64,
    /// When they were last read from EVE.
    synced_at: DateTime<Utc>,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct Held {
    character: Option<String>,
    location: Option<String>,
    count: u64,
}

#[tool_router(router = blueprints_router, vis = "pub(crate)")]
impl McpServer {
    #[tool(
        name = "list_blueprints",
        description = "The blueprints and reaction formulas the user's characters own, by name: \
                       originals and copies, their research (ME and TE), runs left and where they \
                       are. Corporation blueprints aren't known. It doesn't say whether one is in \
                       use; see list_jobs for that.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn list_blueprints(
        &self,
        Parameters(args): Parameters<ListBlueprintsArgs>,
    ) -> Result<Json<Answer<Blueprints>>, ToolFailure> {
        let (workspace_id, _) = workspace_context(&self.state).await?;
        let characters = self
            .state
            .character_roster_service()?
            .list(workspace_id)
            .await?;
        let query = query(&args, &characters)?;
        // Not `attach_copy_costs` first, as the page does: that writes.
        let page = self
            .state
            .blueprint_library_repository()?
            .groups(workspace_id, &query)
            .await?;
        Ok(Json(blueprints_answer(
            page,
            &characters,
            &args,
            Utc::now(),
        )))
    }
}

fn query(
    args: &ListBlueprintsArgs,
    characters: &[CharacterRosterEntry],
) -> Result<BlueprintGroupQuery, ToolFailure> {
    let connection_id = match &args.character {
        Some(wanted) => {
            let names = characters.iter().map(|c| c.character_name.as_str());
            let name = pick_character(wanted, names.collect())?;
            characters
                .iter()
                .find(|character| character.character_name == name)
                .map(|character| character.connection_id.0)
        }
        None => None,
    };
    Ok(BlueprintGroupQuery {
        search: args.search.clone().unwrap_or_default(),
        kind: args.kind.map(|kind| match kind {
            KindFilter::Original => BlueprintKind::Original,
            KindFilter::Copy => BlueprintKind::Copy,
        }),
        activity: args.activity.map(Into::into),
        needs_research: args.needs_research,
        connection_id,
        limit: limit(args.limit)? as u16,
    })
}

fn blueprints_answer(
    page: BlueprintGroupPage,
    characters: &[CharacterRosterEntry],
    args: &ListBlueprintsArgs,
    now: DateTime<Utc>,
) -> Answer<Blueprints> {
    let mut notes = Vec::new();
    if page.total == 0 {
        notes.push(
            "No personal blueprint of a connected character matches. The user's corporation may \
             still have one: ISK Works can't see those."
                .to_string(),
        );
    } else if page.blueprints > page.total {
        notes.push(format!(
            "These {} entries stand for {} blueprints.",
            page.total, page.blueprints
        ));
    }
    let hidden: Vec<&str> = characters
        .iter()
        .filter(|character| character.blueprints_scope_missing)
        .map(|character| character.character_name.as_str())
        .collect();
    if !hidden.is_empty() {
        notes.push(format!(
            "Blueprints are missing for {}: ISK Works has no permission to read them. The user \
             can grant it by reconnecting the character.",
            shortened(hidden)
        ));
    }
    if args.kind.is_none() && page.groups.iter().any(|g| g.kind == BlueprintKind::Unknown) {
        notes.push("EVE didn't say whether the ones of unknown kind are originals.".to_string());
    }
    let items: Vec<BlueprintRow> = page.groups.into_iter().map(row).collect();
    Answer {
        as_of: now,
        data: Blueprints {
            originals_owned: page.summary.originals,
            copies_owned: page.summary.copies,
            blueprints: Page {
                total: page.total as usize,
                returned: items.len(),
                items,
            },
        },
        notes,
    }
}

fn row(group: BlueprintGroup) -> BlueprintRow {
    let researched = group.activity == BlueprintActivity::Manufacturing;
    BlueprintRow {
        blueprint: group.blueprint_name,
        product: group.product_name,
        activity: group.activity.into(),
        kind: group.kind.into(),
        material_efficiency: researched.then_some(group.material_efficiency),
        time_efficiency: researched.then_some(group.time_efficiency),
        count: group.count,
        total_runs: group.total_runs,
        largest_runs: group.largest_runs,
        held: group
            .places
            .into_iter()
            .map(|place| Held {
                character: place.character_name,
                location: place.location_name,
                count: place.count,
            })
            .collect(),
        held_total: group.place_count,
        synced_at: group.oldest_observed_at,
    }
}

#[cfg(test)]
mod tests {
    use iskworks_core::{BlueprintLibrarySummary, BlueprintPlace};
    use serde_json::{json, Value};

    use super::*;
    use crate::mcp::tools::overview::tests::entry;

    fn now() -> DateTime<Utc> {
        "2027-01-02T12:00:00Z".parse().unwrap()
    }

    fn args(value: Value) -> ListBlueprintsArgs {
        serde_json::from_value(value).unwrap()
    }

    fn group(name: &str, activity: BlueprintActivity, kind: BlueprintKind) -> BlueprintGroup {
        let copy = kind == BlueprintKind::Copy;
        BlueprintGroup {
            blueprint_name: format!("{name} Blueprint"),
            product_name: Some(name.into()),
            activity,
            kind,
            material_efficiency: 8,
            time_efficiency: 16,
            count: if copy { 3 } else { 1 },
            total_runs: copy.then_some(12),
            largest_runs: copy.then_some(7),
            places: vec![BlueprintPlace {
                character_name: Some("Kira Vantor".into()),
                location_name: None,
                count: 1,
            }],
            place_count: 1,
            oldest_observed_at: now(),
        }
    }

    fn page(groups: Vec<BlueprintGroup>) -> BlueprintGroupPage {
        BlueprintGroupPage {
            total: groups.len() as u64,
            blueprints: groups.iter().map(|group| group.count).sum(),
            groups,
            summary: BlueprintLibrarySummary {
                originals: 4,
                copies: 9,
                ..Default::default()
            },
        }
    }

    fn shown(page: BlueprintGroupPage, filter: Value) -> Value {
        let characters = [entry("Kira Vantor", None, None)];
        serde_json::to_value(blueprints_answer(page, &characters, &args(filter), now())).unwrap()
    }

    #[test]
    fn originals_copies_and_formulas_are_told_apart() {
        use BlueprintActivity::{Manufacturing, Reaction};
        let shown = shown(
            page(vec![
                group("Rifter", Manufacturing, BlueprintKind::Original),
                group("Rifter", Manufacturing, BlueprintKind::Copy),
                group("Carbonide", Reaction, BlueprintKind::Original),
            ]),
            json!({}),
        );
        let data = &shown["data"];
        assert_eq!(data["originalsOwned"], 4);
        assert_eq!(data["copiesOwned"], 9);
        let items = &data["blueprints"]["items"];
        assert_eq!(
            items[1],
            json!({
                "blueprint": "Rifter Blueprint", "product": "Rifter", "activity": "manufacturing",
                "kind": "copy", "materialEfficiency": 8, "timeEfficiency": 16, "count": 3,
                "totalRuns": 12, "largestRuns": 7,
                "held": [{"character": "Kira Vantor", "location": null, "count": 1}],
                "heldTotal": 1, "syncedAt": "2027-01-02T12:00:00Z",
            })
        );
        assert_eq!(items[0]["kind"], "original");
        assert!(items[0]["totalRuns"].is_null());
        assert_eq!(items[2]["activity"], "reaction");
        assert!(items[2]["materialEfficiency"].is_null());
        assert!(items[2]["timeEfficiency"].is_null());
        assert_eq!(
            shown["notes"],
            json!(["These 3 entries stand for 5 blueprints."])
        );
    }

    #[test]
    fn owning_none_is_an_answer_that_names_its_limits() {
        let none = shown(page(Vec::new()), json!({"search": "Titan"}));
        assert_eq!(none["data"]["blueprints"]["total"], 0);
        assert!(none["notes"][0].as_str().unwrap().contains("corporation"));
    }

    #[test]
    fn a_character_without_permission_is_named() {
        let mut hidden = entry("Mox", None, None);
        hidden.blueprints_scope_missing = true;
        let characters = [entry("Kira Vantor", None, None), hidden];
        let rifter = group(
            "Rifter",
            BlueprintActivity::Manufacturing,
            BlueprintKind::Unknown,
        );
        let answer = blueprints_answer(page(vec![rifter]), &characters, &args(json!({})), now());
        assert_eq!(answer.notes.len(), 2);
        assert!(answer.notes[0].starts_with("Blueprints are missing for Mox:"));
        assert!(answer.notes[1].contains("unknown kind"));
    }

    #[test]
    fn filters_reach_the_query() {
        let characters = [entry("Kira Vantor", None, None), entry("Mox", None, None)];
        let filter = json!({"search": "rifter", "kind": "copy", "activity": "manufacturing",
            "needsResearch": true, "character": "MOX", "limit": 5});
        assert_eq!(
            query(&args(filter), &characters).unwrap(),
            BlueprintGroupQuery {
                search: "rifter".into(),
                kind: Some(BlueprintKind::Copy),
                activity: Some(BlueprintActivity::Manufacturing),
                needs_research: true,
                connection_id: Some(characters[1].connection_id.0),
                limit: 5,
            }
        );
        assert_eq!(query(&args(json!({})), &characters).unwrap().limit, 20);
        let unknown = query(&args(json!({"character": "Nobody"})), &characters).unwrap_err();
        assert!(unknown.message.contains("Kira Vantor, Mox"));
        assert!(query(&args(json!({"limit": 51})), &characters).is_err());
    }
}
