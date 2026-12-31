use super::*;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct OrderRequirementView {
    #[serde(flatten)]
    requirement: OrderRequirement,
    pub(super) state: RequirementFulfillmentState,
    /// Every non-canceled ticket fulfilling this requirement -- the data
    /// behind e.g. "Isogen x1,400 -- Executing via ACQ-0042". Usually 0 or
    /// 1 entries, but the shape is a list since the domain model supports
    /// N:1 sharing.
    pub(super) linked_tickets: Vec<LinkedTicketRef>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct LinkedTicketRef {
    pub(super) id: TicketId,
    pub(super) display_id: String,
    pub(super) status: TicketStatus,
    pub(super) allocated_quantity: u64,
    /// The requirement's producing step's ticket (a Build/React
    /// requirement), not a fulfillment link. It puts the requirement in
    /// hand (`linked`) whatever its workflow status -- status never
    /// satisfies a frozen requirement.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(super) producer: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct OrderDetailResponse {
    #[serde(flatten)]
    pub(super) order: Order,
    pub(super) status: OrderStatus,
    pub(super) rollup: OrderRequirementRollup,
    pub(super) requirements: Vec<OrderRequirementView>,
    /// Whole-tree (version 2/3) Epics only: the frozen operation DAG,
    /// re-derived from the frozen requirement relation -- one entry per
    /// frozen operation with its production ticket and every requirement
    /// it serves. Absent for a version-1 Epic.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) production_plan: Option<ProductionPlanView>,
    /// Create Epic only: types the new Epic reserved more of than the
    /// client previewed (stock arrived in between). Omitted when empty.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) reuse_increased: Vec<ReuseChange>,
    /// Version-3 Epics: how much of the frozen reuse the Epic holds and
    /// has used.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) inventory: Option<EpicInventorySummary>,
}

#[derive(Debug, Clone, Copy, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct EpicInventorySummary {
    /// Σ frozen `reused_quantity`: what the plan meant to take from stock.
    pub(super) planned_reuse: u64,
    /// Σ active reservations.
    pub(super) reserved: u64,
    /// Σ consumed reservations.
    pub(super) used: u64,
    /// Requirements that reuse stock.
    pub(super) items_planned: u64,
    /// Of those, the ones the Epic holds (or has used) all of.
    pub(super) items_held: u64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ProductionPlanView {
    root_occurrence_key: String,
    /// Deterministic build order: `(stage, occurrence_key)`.
    operations: Vec<PlanOperationView>,
    dependencies: Vec<OperationDependency>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct PlanOperationView {
    #[serde(flatten)]
    operation: PlanOperation,
    /// Longest producer chain beneath this operation (`0` = consumes no
    /// produced operation). Ordering evidence only -- never readiness.
    stage: u32,
    /// The one production ticket generated for this operation.
    ticket_id: Option<TicketId>,
    ticket_display_id: Option<String>,
    ticket_status: Option<TicketStatus>,
    /// Every frozen requirement this operation serves (its consumers'
    /// rows naming it as `child_occurrence_key`) -- one per demand edge.
    served_requirement_ids: Vec<OrderRequirementId>,
}

/// The frozen operation DAG view of a whole-tree Epic -- `None` for a
/// version-1 Epic (no operations). A corrupt stored relation is a typed
/// `OrderError::CorruptProductionGraph`.
pub(super) fn production_plan_view(
    operations: Vec<PlanOperation>,
    requirements: &[OrderRequirement],
    tickets: &[Ticket],
) -> Result<Option<ProductionPlanView>, OrderError> {
    if operations.is_empty() {
        return Ok(None);
    }
    let dag = derive_operation_dag(
        operations
            .iter()
            .map(|operation| operation.occurrence_key.as_str()),
        requirements.iter().filter_map(|requirement| {
            Some(FrozenDemandEdge {
                consumer: requirement.operation_occurrence_key.as_deref()?,
                producer: requirement.child_occurrence_key.as_deref()?,
                dependency_id: requirement.dependency_id.as_deref(),
            })
        }),
    )?;
    let mut by_key: HashMap<String, PlanOperation> = operations
        .into_iter()
        .map(|operation| (operation.occurrence_key.clone(), operation))
        .collect();
    let views = dag
        .order
        .iter()
        .filter_map(|key| {
            let operation = by_key.remove(key)?;
            let ticket = tickets.iter().find(|ticket| {
                ticket.executes(operation.order_id, key) && ticket.status != TicketStatus::Canceled
            });
            Some(PlanOperationView {
                stage: dag.stages.get(key).copied().unwrap_or_default(),
                ticket_id: ticket.map(|ticket| ticket.id),
                ticket_display_id: ticket.map(|ticket| ticket.display_id.clone()),
                ticket_status: ticket.map(|ticket| ticket.status),
                served_requirement_ids: {
                    let mut ids: Vec<OrderRequirementId> = requirements
                        .iter()
                        .filter(|requirement| {
                            requirement.child_occurrence_key.as_deref() == Some(key.as_str())
                        })
                        .map(|requirement| requirement.id)
                        .collect();
                    ids.sort_by_key(|id| id.0);
                    ids
                },
                operation,
            })
        })
        .collect();
    Ok(Some(ProductionPlanView {
        root_occurrence_key: dag.root_occurrence_key,
        operations: views,
        dependencies: dag.dependencies,
    }))
}

/// `fulfillments_per_requirement` must have exactly one entry per
/// `requirements` element, in the same order (each entry the requirement's
/// non-canceled linked tickets).
///
/// `held` is the stock the Epic holds per requirement (reserved + used,
/// see `requirement_reservation_totals`); a requirement that holds its
/// whole `required_quantity` is satisfied, however its tickets stand --
/// that is how recorded producer output satisfies a Build/React
/// requirement. Ticket status alone never does.
pub(super) fn order_detail_response(
    order: &Order,
    requirements: Vec<OrderRequirement>,
    fulfillments_per_requirement: Vec<Vec<LinkedTicketRef>>,
    held: &HashMap<OrderRequirementId, u64>,
) -> OrderDetailResponse {
    debug_assert_eq!(requirements.len(), fulfillments_per_requirement.len());
    let states: Vec<RequirementFulfillmentState> = requirements
        .iter()
        .zip(&fulfillments_per_requirement)
        .map(|(requirement, linked)| {
            let fulfillments: Vec<(TicketStatus, u64)> = linked
                .iter()
                .filter(|ticket| !ticket.producer)
                .map(|ticket| (ticket.status, ticket.allocated_quantity))
                .collect();
            let holds_all =
                held.get(&requirement.id).copied().unwrap_or(0) >= requirement.required_quantity;
            match derive_requirement_state(requirement, &fulfillments) {
                RequirementFulfillmentState::NeedsAction | RequirementFulfillmentState::Linked
                    if holds_all =>
                {
                    RequirementFulfillmentState::Satisfied
                }
                RequirementFulfillmentState::NeedsAction
                    if linked.iter().any(|ticket| ticket.producer) =>
                {
                    RequirementFulfillmentState::Linked
                }
                state => state,
            }
        })
        .collect();
    let mut rollup = compute_order_rollup(&states);
    rollup.ready_to_start = count_ready_to_start(&requirements, &states);
    let status = derive_order_status(order, &states);
    let requirement_views = requirements
        .into_iter()
        .zip(states)
        .zip(fulfillments_per_requirement)
        .map(
            |((requirement, state), linked_tickets)| OrderRequirementView {
                requirement,
                state,
                linked_tickets,
            },
        )
        .collect();
    OrderDetailResponse {
        order: order.clone(),
        status,
        rollup,
        requirements: requirement_views,
        production_plan: None,
        reuse_increased: Vec::new(),
        inventory: None,
    }
}

/// Something an Epic still waits for, as the MCP overview tells it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UnmetRequirement {
    pub(crate) name: String,
    pub(crate) kind: RequirementKind,
    /// How many the plan buys or makes, beyond what it takes from stock.
    pub(crate) quantity: u64,
    pub(crate) reason: UnmetReason,
    /// The ticket it waits on.
    pub(crate) ticket: Option<String>,
}

/// In the order an Epic's list shows them: what the user can act on first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum UnmetReason {
    /// The producing ticket is complete, but the Epic doesn't hold the whole
    /// output, usually because it was never recorded as inventory.
    OutputNotHeld,
    NoTicket,
    TicketTodo,
    TicketInProgress,
}

/// The requirements that aren't satisfied yet, one entry per item and ticket.
pub(super) fn unmet_requirements(requirements: &[OrderRequirementView]) -> Vec<UnmetRequirement> {
    let mut unmet: Vec<UnmetRequirement> = Vec::new();
    for view in requirements
        .iter()
        .filter(|view| !view.state.is_satisfied())
    {
        let (reason, ticket) = waits_on(view);
        let requirement = &view.requirement;
        let listed = unmet.iter_mut().find(|listed| {
            listed.name == requirement.captured_name
                && listed.kind == requirement.kind
                && listed.reason == reason
                && listed.ticket.as_deref() == ticket
        });
        match listed {
            Some(listed) => {
                listed.quantity = listed.quantity.saturating_add(requirement.fresh_quantity);
            }
            None => unmet.push(UnmetRequirement {
                name: requirement.captured_name.clone(),
                kind: requirement.kind,
                quantity: requirement.fresh_quantity,
                reason,
                ticket: ticket.map(ToString::to_string),
            }),
        }
    }
    unmet.sort_by_key(|unmet| unmet.reason);
    unmet
}

fn waits_on(view: &OrderRequirementView) -> (UnmetReason, Option<&str>) {
    if view.state == RequirementFulfillmentState::NeedsAction {
        return (UnmetReason::NoTicket, None);
    }
    view.linked_tickets
        .iter()
        .filter_map(|ticket| {
            let reason = match ticket.status {
                TicketStatus::Todo => UnmetReason::TicketTodo,
                TicketStatus::InProgress => UnmetReason::TicketInProgress,
                TicketStatus::Complete if ticket.producer => UnmetReason::OutputNotHeld,
                // A finished purchase already counts; the rest is elsewhere.
                TicketStatus::Complete | TicketStatus::Canceled => return None,
            };
            Some((reason, Some(ticket.display_id.as_str())))
        })
        .min_by_key(|(reason, _)| *reason)
        .unwrap_or((UnmetReason::NoTicket, None))
}

#[cfg(test)]
mod tests {
    use iskworks_core::FulfillmentScope;
    use uuid::Uuid;

    use super::*;

    fn view(
        name: &str,
        kind: RequirementKind,
        state: RequirementFulfillmentState,
        tickets: &[(&str, TicketStatus)],
    ) -> OrderRequirementView {
        OrderRequirementView {
            requirement: OrderRequirement {
                id: OrderRequirementId::new(),
                order_id: OrderId(Uuid::from_u128(1)),
                type_id: name.len() as i64,
                captured_name: name.into(),
                kind,
                source_build_id: None,
                required_quantity: 12,
                fulfillment_scope: FulfillmentScope::Missing,
                reused_quantity: 2,
                fresh_quantity: 10,
                estimated_unit_cost: None,
                estimated_line_total: None,
                reused_line_total: None,
                operation_occurrence_key: None,
                child_occurrence_key: None,
                inventory_unit_basis: None,
                child_produced_quantity: None,
                child_consumed_quantity: None,
                child_surplus_quantity: None,
                child_surplus_retained_basis: None,
                child_consumed_cost: None,
                dependency_id: None,
                price_evidence: None,
            },
            state,
            linked_tickets: tickets
                .iter()
                .map(|(display_id, status)| LinkedTicketRef {
                    id: TicketId::new(),
                    display_id: (*display_id).into(),
                    status: *status,
                    allocated_quantity: 10,
                    producer: kind != RequirementKind::Buy,
                })
                .collect(),
        }
    }

    #[test]
    fn what_an_epic_waits_for_says_why_with_the_actionable_first() {
        use RequirementFulfillmentState::{InventorySatisfied, Linked, NeedsAction, Satisfied};
        use RequirementKind::{Build, Buy, React};
        let unmet = unmet_requirements(&[
            view("In stock", Buy, InventorySatisfied, &[]),
            view(
                "Done",
                Build,
                Satisfied,
                &[("MFG-1", TicketStatus::Complete)],
            ),
            view(
                "Running",
                React,
                Linked,
                &[("RXN-2", TicketStatus::InProgress)],
            ),
            view("Planned", Buy, Linked, &[("ACQ-3", TicketStatus::Todo)]),
            // Bought in part: the rest needs a new ticket.
            view(
                "Partly",
                Buy,
                NeedsAction,
                &[("ACQ-4", TicketStatus::Complete)],
            ),
            view("Vexor", Build, Linked, &[("MFG-5", TicketStatus::Complete)]),
        ]);
        let shown: Vec<_> = unmet
            .iter()
            .map(|unmet| (unmet.name.as_str(), unmet.reason, unmet.ticket.as_deref()))
            .collect();
        assert_eq!(
            shown,
            [
                ("Vexor", UnmetReason::OutputNotHeld, Some("MFG-5")),
                ("Partly", UnmetReason::NoTicket, None),
                ("Planned", UnmetReason::TicketTodo, Some("ACQ-3")),
                ("Running", UnmetReason::TicketInProgress, Some("RXN-2")),
            ]
        );
    }

    #[test]
    fn an_item_several_steps_need_is_listed_once() {
        let isogen = || {
            view(
                "Isogen",
                RequirementKind::Buy,
                RequirementFulfillmentState::NeedsAction,
                &[],
            )
        };
        let unmet = unmet_requirements(&[isogen(), isogen()]);
        assert_eq!(unmet.len(), 1);
        assert_eq!(unmet[0].quantity, 20);
    }
}
