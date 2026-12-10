//! What an invented blueprint copy cost, and which physical copy carries it.
//!
//! Recording an Invention ticket writes one cost per successful attempt.
//! ESI does not say which items a job produced, so a cost starts pending
//! and is attached to a copy from the blueprints sync that fits it. The
//! rules for "fits" are here, pure; storage supplies the rows.

use async_trait::async_trait;

use super::*;

/// A cost not yet attached to a physical copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingCopyCost {
    pub id: Uuid,
    pub owner_id: OwnerId,
    pub blueprint_type_id: i64,
    pub material_efficiency: u8,
    pub time_efficiency: u8,
    /// Runs on the copy when invented.
    pub original_runs: u64,
    /// When the ticket it came from was created: a copy seen before that
    /// cannot be one of its copies.
    pub ticket_created_at: DateTime<Utc>,
    /// The ticket's assignee, whose copies are preferred.
    pub assignee: Option<ConnectedCharacterId>,
    pub created_at: DateTime<Utc>,
}

/// A blueprint copy from the blueprints sync that carries no cost.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UncostedCopy {
    pub eve_item_id: i64,
    pub owner_id: OwnerId,
    /// The character whose sync reported it.
    pub connection_id: Option<ConnectedCharacterId>,
    pub blueprint_type_id: i64,
    pub material_efficiency: u8,
    pub time_efficiency: u8,
    /// Runs left; `None` for a copy ESI reports no runs for.
    pub licensed_runs: Option<u64>,
    pub first_seen_at: DateTime<Utc>,
}

/// Attach cost `cost_id` to the copy `eve_item_id`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CopyCostMatch {
    pub cost_id: Uuid,
    pub eve_item_id: i64,
}

/// Which pending costs attach to which copies.
///
/// A copy fits a cost when it has the same owner, blueprint type, ME and
/// TE, was first seen no earlier than the cost's ticket was created, and
/// has runs left, no more than the copy started with. Costs are served
/// oldest first. Among the copies that fit, one with all its runs comes
/// before one already used, then the assignee's before others, then the
/// lowest item id. A copy takes one cost at most.
///
/// Identical copies are interchangeable, so the order only has to be
/// deterministic.
#[must_use]
pub fn plan_copy_cost_attribution(
    pending: &[PendingCopyCost],
    copies: &[UncostedCopy],
) -> Vec<CopyCostMatch> {
    let mut pending: Vec<&PendingCopyCost> = pending.iter().collect();
    pending.sort_by_key(|cost| (cost.created_at, cost.id));
    let mut taken: std::collections::HashSet<i64> = std::collections::HashSet::new();
    let mut matches = Vec::new();
    for cost in pending {
        let best = copies
            .iter()
            .filter(|copy| !taken.contains(&copy.eve_item_id))
            .filter(|copy| {
                copy.owner_id == cost.owner_id
                    && copy.blueprint_type_id == cost.blueprint_type_id
                    && copy.material_efficiency == cost.material_efficiency
                    && copy.time_efficiency == cost.time_efficiency
                    && copy.first_seen_at >= cost.ticket_created_at
                    && copy
                        .licensed_runs
                        .is_some_and(|runs| runs <= cost.original_runs)
            })
            .min_by_key(|copy| {
                (
                    copy.licensed_runs != Some(cost.original_runs),
                    cost.assignee.is_none() || copy.connection_id != cost.assignee,
                    copy.eve_item_id,
                )
            });
        if let Some(copy) = best {
            taken.insert(copy.eve_item_id);
            matches.push(CopyCostMatch {
                cost_id: cost.id,
                eve_item_id: copy.eve_item_id,
            });
        }
    }
    matches
}

/// A copy's cost as the Blueprints library shows it.
#[derive(Debug, Clone, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BlueprintCopyCost {
    /// What the copy cost when invented.
    pub original_cost: Money,
    pub original_runs: u64,
    /// `original cost / original runs`.
    pub cost_per_run: Money,
    /// `cost per run x runs left`; `None` when the runs left are unknown.
    pub remaining_value: Option<Money>,
    /// The ticket whose recording produced it.
    pub ticket_id: TicketId,
    pub ticket_display_id: String,
}

impl BlueprintCopyCost {
    /// `None` when the figures cannot be divided (no original runs).
    #[must_use]
    pub fn new(
        original_cost: Money,
        original_runs: u64,
        licensed_runs: Option<u64>,
        ticket_id: TicketId,
        ticket_display_id: String,
    ) -> Option<Self> {
        let cost_per_run = original_cost.checked_div_quantity(original_runs).ok()?;
        // Never more than the copy cost, whatever ESI reports.
        let remaining_value = licensed_runs.and_then(|runs| {
            if runs >= original_runs {
                Some(original_cost)
            } else {
                cost_per_run.checked_mul_quantity(runs).ok()
            }
        });
        Some(Self {
            original_cost,
            original_runs,
            cost_per_run,
            remaining_value,
            ticket_id,
            ticket_display_id,
        })
    }
}

#[async_trait]
pub trait BlueprintCopyCostRepository: Send + Sync {
    /// Costs of unreverted recordings not yet attached to a copy.
    async fn pending_copy_costs(
        &self,
        workspace_id: WorkspaceId,
    ) -> Result<Vec<PendingCopyCost>, OrderError>;

    /// Synced blueprint copies of these types that carry no cost.
    async fn uncosted_copies(
        &self,
        workspace_id: WorkspaceId,
        blueprint_type_ids: &[i64],
    ) -> Result<Vec<UncostedCopy>, OrderError>;

    /// Attaches each cost to its copy. A cost attached meanwhile, or a
    /// copy that took another cost meanwhile, is skipped. Returns how many
    /// were attached.
    async fn attach_copy_costs(
        &self,
        workspace_id: WorkspaceId,
        matches: &[CopyCostMatch],
        now: DateTime<Utc>,
    ) -> Result<u64, OrderError>;
}

/// Attaches every pending cost that a synced copy now fits. Cheap when
/// nothing is pending, so reads that show copy costs can call it. Returns
/// how many were attached.
pub async fn attach_pending_copy_costs(
    repository: &dyn BlueprintCopyCostRepository,
    workspace_id: WorkspaceId,
    now: DateTime<Utc>,
) -> Result<u64, OrderError> {
    let pending = repository.pending_copy_costs(workspace_id).await?;
    if pending.is_empty() {
        return Ok(0);
    }
    let mut type_ids: Vec<i64> = pending.iter().map(|cost| cost.blueprint_type_id).collect();
    type_ids.sort_unstable();
    type_ids.dedup();
    let copies = repository.uncosted_copies(workspace_id, &type_ids).await?;
    let matches = plan_copy_cost_attribution(&pending, &copies);
    if matches.is_empty() {
        return Ok(0);
    }
    repository
        .attach_copy_costs(workspace_id, &matches, now)
        .await
}

#[cfg(test)]
mod tests {
    use chrono::{Duration, TimeZone};

    use super::*;

    const MUNINN_BLUEPRINT: i64 = 12_016;

    fn at(hour: i64) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 10, 0, 0, 0)
            .single()
            .unwrap()
            + Duration::hours(hour)
    }

    fn owner(n: u128) -> OwnerId {
        OwnerId(Uuid::from_u128(n))
    }

    fn character(n: u128) -> ConnectedCharacterId {
        ConnectedCharacterId(Uuid::from_u128(n))
    }

    /// A cost for an ME 2 / TE 4, 10-run copy from a ticket created at
    /// hour 0, recorded at `recorded`.
    fn cost(n: u128, recorded: i64) -> PendingCopyCost {
        PendingCopyCost {
            id: Uuid::from_u128(n),
            owner_id: owner(1),
            blueprint_type_id: MUNINN_BLUEPRINT,
            material_efficiency: 2,
            time_efficiency: 4,
            original_runs: 10,
            ticket_created_at: at(0),
            assignee: Some(character(1)),
            created_at: at(recorded),
        }
    }

    /// A full copy that fits `cost`, first seen at hour 1.
    fn copy(item: i64) -> UncostedCopy {
        UncostedCopy {
            eve_item_id: item,
            owner_id: owner(1),
            connection_id: Some(character(1)),
            blueprint_type_id: MUNINN_BLUEPRINT,
            material_efficiency: 2,
            time_efficiency: 4,
            licensed_runs: Some(10),
            first_seen_at: at(1),
        }
    }

    fn pairs(matches: &[CopyCostMatch]) -> Vec<(u128, i64)> {
        matches
            .iter()
            .map(|found| (found.cost_id.as_u128(), found.eve_item_id))
            .collect()
    }

    #[test]
    fn a_cost_attaches_to_a_copy_that_fits() {
        let matches = plan_copy_cost_attribution(&[cost(1, 5)], &[copy(700)]);
        assert_eq!(pairs(&matches), vec![(1, 700)]);
    }

    #[test]
    fn a_copy_of_another_owner_type_or_efficiency_does_not_fit() {
        let copies = [
            UncostedCopy {
                owner_id: owner(2),
                ..copy(1)
            },
            UncostedCopy {
                blueprint_type_id: 999,
                ..copy(2)
            },
            UncostedCopy {
                material_efficiency: 3,
                ..copy(3)
            },
            UncostedCopy {
                time_efficiency: 6,
                ..copy(4)
            },
        ];
        assert!(plan_copy_cost_attribution(&[cost(1, 5)], &copies).is_empty());
    }

    #[test]
    fn a_copy_seen_before_the_ticket_existed_does_not_fit() {
        let older = UncostedCopy {
            first_seen_at: at(-1),
            ..copy(1)
        };
        assert!(plan_copy_cost_attribution(&[cost(1, 5)], &[older]).is_empty());
    }

    #[test]
    fn a_copy_with_more_runs_than_invented_or_none_reported_does_not_fit() {
        let copies = [
            UncostedCopy {
                licensed_runs: Some(11),
                ..copy(1)
            },
            UncostedCopy {
                licensed_runs: None,
                ..copy(2)
            },
        ];
        assert!(plan_copy_cost_attribution(&[cost(1, 5)], &copies).is_empty());
    }

    #[test]
    fn a_full_copy_is_preferred_to_one_already_used() {
        let copies = [
            UncostedCopy {
                licensed_runs: Some(7),
                ..copy(1)
            },
            copy(2),
        ];
        let matches = plan_copy_cost_attribution(&[cost(1, 5)], &copies);
        assert_eq!(pairs(&matches), vec![(1, 2)]);
        // With nothing better, the used copy takes it.
        let matches = plan_copy_cost_attribution(&[cost(1, 5)], &copies[..1]);
        assert_eq!(pairs(&matches), vec![(1, 1)]);
    }

    #[test]
    fn the_assignees_copy_is_preferred_then_the_lowest_item_id() {
        let copies = [
            UncostedCopy {
                connection_id: Some(character(2)),
                ..copy(1)
            },
            copy(9),
            copy(5),
        ];
        let matches = plan_copy_cost_attribution(&[cost(1, 5)], &copies);
        assert_eq!(pairs(&matches), vec![(1, 5)]);
    }

    #[test]
    fn costs_are_served_oldest_first_and_a_copy_takes_one_cost() {
        let pending = [cost(3, 7), cost(1, 5), cost(2, 6)];
        let matches = plan_copy_cost_attribution(&pending, &[copy(20), copy(10)]);
        // Two copies for three costs: the newest cost stays pending.
        assert_eq!(pairs(&matches), vec![(1, 10), (2, 20)]);
    }

    #[test]
    fn remaining_value_follows_the_runs_left() {
        let ticket = TicketId(Uuid::from_u128(1));
        let cost = |runs_left| {
            BlueprintCopyCost::new(
                Money::parse("1000000").unwrap(),
                10,
                runs_left,
                ticket,
                "ISK-1".to_string(),
            )
            .unwrap()
        };
        assert_eq!(cost(Some(10)).cost_per_run, Money::parse("100000").unwrap());
        assert_eq!(cost(Some(10)).remaining_value, Money::parse("1000000").ok());
        assert_eq!(cost(Some(3)).remaining_value, Money::parse("300000").ok());
        assert_eq!(cost(None).remaining_value, None);
    }
}
