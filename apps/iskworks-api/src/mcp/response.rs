//! What every tool's answer has in common.

use chrono::{DateTime, Duration, Utc};
use iskworks_core::{is_source_stale, CharacterSourceKind};
use rmcp::handler::server::tool::IntoCallToolResult;
use rmcp::model::{CallToolResponse, CallToolResult, ContentBlock};
use rmcp::ErrorData;
use rust_decimal::prelude::ToPrimitive;
use rust_decimal::{Decimal, RoundingStrategy};
use schemars::JsonSchema;
use serde::Serialize;

use super::call;
use crate::ApiError;

pub(crate) const DEFAULT_LIMIT: u32 = 20;
pub(crate) const MAX_LIMIT: u32 = 50;

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Answer<T> {
    /// When this answer was put together. Parts of it can be older and then
    /// carry their own time.
    pub(crate) as_of: DateTime<Utc>,
    pub(crate) data: T,
    /// What is missing, estimated or out of date in `data`. Tell the user
    /// about notes that affect your answer.
    pub(crate) notes: Vec<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Page<T> {
    /// How many entries match, including those left out by `limit`.
    pub(crate) total: usize,
    pub(crate) returned: usize,
    pub(crate) items: Vec<T>,
}

impl<T> Page<T> {
    pub(crate) fn first(mut items: Vec<T>, limit: usize) -> Self {
        let total = items.len();
        items.truncate(limit);
        Self {
            total,
            returned: items.len(),
            items,
        }
    }
}

/// Why a tool has no answer, in words an agent can act on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ToolFailure {
    pub(crate) message: String,
    /// Our fault rather than the caller's.
    pub(crate) internal: bool,
}

impl ToolFailure {
    pub(crate) fn invalid(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            internal: false,
        }
    }
}

impl<E: Into<ApiError>> From<E> for ToolFailure {
    fn from(error: E) -> Self {
        let public = error.into().into_public();
        match public.correlation_id {
            Some(id) => Self {
                message: format!("{} (Error ID: {id})", public.message),
                internal: true,
            },
            None => Self::invalid(public.message),
        }
    }
}

impl IntoCallToolResult for ToolFailure {
    fn into_call_tool_result(self) -> Result<CallToolResponse, ErrorData> {
        if self.internal {
            call::mark_internal();
        }
        Ok(CallToolResult::error(vec![ContentBlock::text(self.message)]).into())
    }
}

/// Whether a price is too old to pass on without saying so.
pub(crate) fn is_old_price(observed_at: DateTime<Utc>, now: DateTime<Utc>) -> bool {
    now - observed_at > Duration::days(1)
}

/// ISK as a decimal string with two places.
pub(crate) fn isk(value: Decimal) -> String {
    format!(
        "{:.2}",
        value.round_dp_with_strategy(2, RoundingStrategy::MidpointAwayFromZero)
    )
}

/// A percentage with at most two places.
pub(crate) fn percent(value: Decimal) -> Option<f64> {
    value
        .round_dp_with_strategy(2, RoundingStrategy::MidpointAwayFromZero)
        .to_f64()
}

pub(crate) fn limit(requested: Option<u32>) -> Result<usize, ToolFailure> {
    match requested.unwrap_or(DEFAULT_LIMIT) {
        limit @ 1..=MAX_LIMIT => Ok(limit as usize),
        _ => Err(ToolFailure::invalid(format!(
            "limit must be between 1 and {MAX_LIMIT}."
        ))),
    }
}

/// Whether `text` contains `search`, ignoring case. No search matches all.
pub(crate) fn matches(text: &str, search: Option<&str>) -> bool {
    search.is_none_or(|search| text.to_lowercase().contains(&search.trim().to_lowercase()))
}

/// The first ten of `names`, then how many more there are.
pub(crate) fn shortened<'a>(names: impl IntoIterator<Item = &'a str>) -> String {
    let names: Vec<&str> = names.into_iter().collect();
    match names.len().checked_sub(10) {
        Some(more) if more > 0 => format!("{} and {more} more", names[..10].join(", ")),
        _ => names.join(", "),
    }
}

/// How one character's synced data stands.
pub(crate) struct SyncState<'a> {
    pub(crate) character: &'a str,
    pub(crate) scope_granted: bool,
    pub(crate) synced_at: Option<DateTime<Utc>>,
    pub(crate) failed: bool,
}

/// Says whose data can't be seen, so that none is never taken for there being
/// none, and whose is out of date. `what` is the data, such as "colonies";
/// `missed` ends the sentence on what an old answer may lack.
pub(crate) fn sync_notes<'a>(
    characters: impl IntoIterator<Item = SyncState<'a>>,
    kind: CharacterSourceKind,
    what: &str,
    missed: &str,
    now: DateTime<Utc>,
) -> Vec<String> {
    let (mut denied, mut unsynced) = (vec![], vec![]);
    let (mut failed, mut stale) = (vec![], vec![]);
    let (mut oldest_failed, mut oldest_stale) = (now, now);
    for state in characters {
        let group = match state.synced_at {
            _ if !state.scope_granted => &mut denied,
            None => &mut unsynced,
            Some(at) if state.failed => {
                oldest_failed = oldest_failed.min(at);
                &mut failed
            }
            Some(at) if is_source_stale(kind, at, now) => {
                oldest_stale = oldest_stale.min(at);
                &mut stale
            }
            Some(_) => continue,
        };
        group.push(state.character);
    }
    let mut notes = Vec::new();
    if !denied.is_empty() {
        notes.push(format!(
            "ISK Works has no permission to read the {what} of {}, so it can't say whether there \
             are any. The user can grant it by reconnecting the character.",
            shortened(denied)
        ));
    }
    if !unsynced.is_empty() {
        notes.push(format!(
            "The {what} of {} haven't been loaded from EVE yet, so they are missing here.",
            shortened(unsynced)
        ));
    }
    if !failed.is_empty() {
        notes.push(format!(
            "The last update of the {what} of {} from EVE failed, so changes made in game since \
             the one before are missing. The oldest data is from {}.",
            shortened(failed),
            oldest_failed.format("%Y-%m-%d %H:%M UTC")
        ));
    }
    if !stale.is_empty() {
        notes.push(format!(
            "The {what} of {} were last loaded from EVE over an hour ago, the oldest at {}. \
             Changes made in game since then are missing{missed}.",
            shortened(stale),
            oldest_stale.format("%Y-%m-%d %H:%M UTC")
        ));
    }
    notes
}

/// The user's character with this name, ignoring case.
pub(crate) fn pick_character<'a>(
    wanted: &str,
    mut names: Vec<&'a str>,
) -> Result<&'a str, ToolFailure> {
    let folded = wanted.trim().to_lowercase();
    if let Some(name) = names.iter().find(|name| name.to_lowercase() == folded) {
        return Ok(name);
    }
    names.sort_unstable();
    Err(ToolFailure::invalid(if names.is_empty() {
        "No characters are connected.".to_string()
    } else {
        format!("No such character. Connected: {}.", names.join(", "))
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn isk_always_has_two_places() {
        for (raw, shown) in [("5", "5.00"), ("1.005", "1.01"), ("-2.349", "-2.35")] {
            assert_eq!(isk(raw.parse().unwrap()), shown);
        }
    }

    #[test]
    fn limits_have_a_range() {
        assert_eq!(limit(None).unwrap(), 20);
        assert_eq!(limit(Some(50)).unwrap(), 50);
        for bad in [0, 51] {
            assert!(limit(Some(bad)).unwrap_err().message.contains("1 and 50"));
        }
    }

    #[test]
    fn a_long_list_of_names_is_cut() {
        assert_eq!(shortened(["a", "b"]), "a, b");
        assert_eq!(shortened(vec!["a"; 10]), ["a"; 10].join(", "));
        assert!(shortened(vec!["a"; 12]).ends_with("a and 2 more"));
    }

    #[test]
    fn characters_match_without_case_and_a_miss_lists_them() {
        let names = vec!["Mox", "Kira Vantor"];
        assert_eq!(
            pick_character(" kira vantor", names.clone()).unwrap(),
            "Kira Vantor"
        );
        let miss = pick_character("Kir", names).unwrap_err();
        assert_eq!(
            miss.message,
            "No such character. Connected: Kira Vantor, Mox."
        );
        assert!(!miss.internal);
    }
}
