use super::*;
use crate::error::{EpicReusePreview, ReservationDriftDetail, ReuseLine};

/// Whole-tree Epic freeze. `command` is the *same*
/// `PreviewBuildPlanCommand` overlay body Materials/Graph/Worksheet/
/// cost-projection already take (facility selections, fulfillment scopes,
/// manual prices, pricing policy, ...) -- the frontend already maintains
/// this live overlay for those views, and Create Epic freezes the
/// *current* live plan rather than the persisted Build's last-saved
/// configuration.
///
/// `order_requirements` (every depth) and `order_plan_operations` (root +
/// every active Build/Reaction descendant) come from **one** allocation-aware
/// walk (`OrderPlanCoordinator::freeze`, reusing
/// `materials_with_planning_cost_for_overlay` as-is) -- never a second
/// planning engine, never independent per-child re-derivation.
///
/// The Order's own financial summary (`price_snapshot`,
/// `estimated_material_cost`, `expected_revenue`, `estimated_margin`,
/// `missing_price_count`) and the root ticket's `execution_snapshot`
/// come from `frozen.revision` -- the *same* `OrderPlanCoordinator::freeze`
/// call's sell-side-enriched `BuildPlanRevision`, built from the identical
/// `BuildCostProjection` the whole-tree freeze itself used (see
/// `order_plan.rs`'s own doc). No second, independent planning calculation
/// (e.g. `calculate_epic_snapshot`) runs on this path. The one extra read is `frozen.revision`'s own root-level
/// preview pass (`IndustryService::preview_plan`), needed because
/// `expected_revenue` is sell-side evidence (an output sale price) the
/// materials/cost projection never resolves.
///
/// Only the root operation gets a ticket here (the final product, with
/// the frozen execution snapshot). Every other active operation (each
/// descendant the allocator did not prune as fully-covered) is frozen but
/// has no ticket until one is created on demand
/// (`POST /api/orders/:id/operations/:occurrence_key/ticket`), sized to its
/// own `produced_quantity` and parented to its owning operation's ticket.
/// Acquisition tickets for `Buy` requirements are likewise created on
/// demand through the per-requirement / bulk routes below, which own the
/// Acquisition batching-key semantics.
///
/// Whole-tree shared `PlanningInventory`: guaranteed
/// by construction -- `freeze_order_plan` reduces the *one* allocation-aware
/// walk's own output, and that walk already draws every boundary from one
/// shared pool (`PlanningInventory`), so a physical stock split
/// across root + child can never be double-counted here.
pub(super) async fn create_order(
    State(state): State<AppState>,
    Path(build_id): Path<uuid::Uuid>,
    Json(request): Json<CreateOrderRequest>,
) -> Result<Response, ApiError> {
    let (workspace_id, owner_id) = workspace_context(&state).await?;
    let build_id = BuildId(build_id);
    let build = state
        .industry_repository()?
        .get_build(workspace_id, build_id)
        .await?;

    let frozen = state
        .order_plan_coordinator()?
        .freeze(workspace_id, owner_id, build_id, request.command)
        .await?;

    // Reservation drift: the client confirmed the reuse it previewed. Less
    // reuse now means more to buy or build than the user agreed to, so
    // refuse with the fresh preview; more reuse is strictly less work, so
    // proceed and report it.
    let reuse_increased = match &request.reservation {
        Some(reservation) => {
            let expected =
                reservation
                    .expected_reuse
                    .iter()
                    .fold(BTreeMap::new(), |mut reuse, line| {
                        *reuse.entry(line.type_id).or_insert(0_u64) += line.quantity;
                        reuse
                    });
            let comparison = compare_reuse(&expected, &reuse_by_type(&frozen.requirements));
            if !comparison.decreased.is_empty() {
                return Err(ApiError::ReservationDrift(ReservationDriftDetail {
                    preview: EpicReusePreview::of(&frozen.requirements),
                    decreased: comparison.decreased,
                    shortfalls: Vec::new(),
                }));
            }
            comparison.increased
        }
        None => Vec::new(),
    };
    // Every Epic reserves what its frozen plan reuses: an Epic that froze
    // reuse without holding it would let the next plan count the same
    // stock (the double-planning reservations exist to prevent).
    let preview = EpicReusePreview::of(&frozen.requirements);
    let root_operation = frozen
        .operations
        .first()
        .ok_or_else(|| {
            ApiError::Industry(iskworks_core::IndustryError::Validation(
                "build plan produced no root operation".to_string(),
            ))
        })?
        .clone();

    // `frozen.revision` is the one sell-side-enriched
    // `BuildPlanRevision` `OrderPlanCoordinator::freeze` already built from
    // the *same* `BuildCostProjection` the whole-tree freeze itself used
    // (see `order_plan.rs`'s own doc) -- no second, independent
    // `calculate_epic_snapshot` call. Its `estimated_material_cost` /
    // `missing_price_count` / `pricing_complete` / `estimated_margin` /
    // facility installation cost are all root-`PlanOperation`-derived;
    // `expected_revenue` (and `snapshot`/`blueprint`/`facility` identity)
    // come from that one root-level preview's own live-overlay-driven
    // resolution, never the persisted Build's last-saved configuration.
    let root_execution_snapshot = frozen.revision.to_task_execution_snapshot();
    let root_kind = match build.recipe {
        BuildRecipe::Manufacturing(_) => TicketKind::Manufacturing,
        BuildRecipe::Reaction(_) => TicketKind::Reaction,
    };
    debug_assert!(
        matches!(root_kind, TicketKind::Manufacturing)
            == matches!(root_operation.activity, MaterialActivity::Manufacturing),
        "root operation activity must match the source Build's own recipe kind"
    );

    let now = Utc::now();
    let order = Order {
        id: OrderId::new(),
        workspace_id,
        owner_id,
        source_build_id: Some(build.id),
        source_build_revision: build.revision,
        display_name: format!("Manufacture {}", build.name),
        runs: root_operation.runs,
        recipe_fingerprint: frozen.revision.recipe_fingerprint.clone(),
        price_snapshot_id: frozen.revision.snapshot.id,
        estimated_material_cost: frozen.revision.estimated_material_cost,
        expected_revenue: frozen.revision.expected_revenue,
        estimated_margin: frozen.revision.estimated_margin,
        missing_price_count: frozen.revision.missing_price_count,
        created_at: now,
        updated_at: now,
        started_at: None,
        completed_at: None,
        canceled_at: None,
        archived_at: None,
        // Planning snapshot version 3: one operation, many requirements.
        // (Versions 1 and 2 are older Epics, still read but never written.)
        planning_snapshot_version: 3,
    };

    // One ticket per active operation (root + every non-fully-covered
    // Build/Reaction descendant), each carrying its own operation's
    // requirements as prerequisites -- duplicated from `frozen.requirements`
    // (new ids), the same "frozen requirement mirrored onto the ticket"
    // convention the root ticket already used.
    let mut plan_tickets = Vec::with_capacity(frozen.operations.len());
    // Only the root is ticketed up front; the other steps' tickets are
    // created on demand from the frozen operations.
    for operation in frozen
        .operations
        .iter()
        .filter(|operation| operation.occurrence_key.starts_with(ROOT_OCCURRENCE_PREFIX))
    {
        let prerequisites: Vec<NewTicketPrerequisite> = frozen
            .requirements
            .iter()
            .filter(|requirement| {
                requirement.operation_occurrence_key.as_deref()
                    == Some(operation.occurrence_key.as_str())
            })
            .map(requirement_to_prerequisite)
            .collect();
        let kind = match operation.activity {
            MaterialActivity::Manufacturing => TicketKind::Manufacturing,
            MaterialActivity::Reaction => TicketKind::Reaction,
        };
        // By key, not by a NULL parent: a version-3 fan-in operation has
        // no single parent either.
        let is_root = operation.occurrence_key.starts_with(ROOT_OCCURRENCE_PREFIX);
        let (market_region_id, market_location_id, price_source_id, execution_snapshot) = if is_root
        {
            // The snapshot is not persisted yet at this point (it, the
            // order, and every ticket are all written together in one
            // `create_order_plan` transaction below) -- derive the market
            // scope from the in-memory snapshot's own material lines
            // rather than `get_material_scope_for_snapshot`, which reads
            // `price_snapshot_items` back from storage and would see no
            // rows yet. Same selection rule that query encodes: the first
            // material-role line with a resolved market region.
            let market_scope = frozen
                .revision
                .snapshot
                .items
                .iter()
                .find(|item| {
                    item.item_role == iskworks_core::PlannerItemRole::Material
                        && item.market_region_id.is_some()
                })
                .map(|item| MarketScope {
                    region_id: item.market_region_id.expect("checked by find above"),
                    location_id: item.market_location_id,
                });
            (
                market_scope.map(|scope| scope.region_id),
                market_scope.and_then(|scope| scope.location_id),
                frozen.revision.snapshot.price_source_id,
                Some(root_execution_snapshot.clone()),
            )
        } else {
            (None, None, None, None)
        };

        plan_tickets.push(NewPlanTicket {
            ticket: NewTicket {
                id: TicketId::new(),
                workspace_id,
                owner_id,
                order_id: Some(order.id),
                kind,
                type_id: Some(operation.product_type_id),
                captured_name: operation.product_name.clone(),
                quantity: Some(operation.produced_quantity),
                source_build_id: Some(operation.build_id),
                estimated_unit_cost: None,
                estimated_line_total: operation.material_component_cost,
                market_region_id,
                market_location_id,
                price_source_id,
                notes: String::new(),
                assignee_character_id: None,
                execution_snapshot,
                prerequisites,
                occurrence_key: Some(operation.occurrence_key.clone()),
                parent_ticket_id: None, // resolved by the repository from `parent_occurrence_key`
                produced_quantity: Some(operation.produced_quantity),
                material_component_cost: operation.material_component_cost,
                own_installation_cost: operation.own_installation_cost,
                total_production_cost: operation.total_production_cost,
                plan_evidence: Some(operation.evidence.clone()),
                invention_snapshot: None,
            },
            parent_occurrence_key: operation.parent_occurrence_key.clone(),
        });
    }

    // The repository resolves `parent_ticket_id` against tickets inserted
    // earlier, so consumers must precede producers: a canonical DAG's op
    // order need not, so order it by descending dependency stage (root
    // first).
    let dag = derive_operation_dag(
        frozen
            .operations
            .iter()
            .map(|operation| operation.occurrence_key.as_str()),
        frozen.requirements.iter().filter_map(|requirement| {
            Some(FrozenDemandEdge {
                consumer: requirement.operation_occurrence_key.as_deref()?,
                producer: requirement.child_occurrence_key.as_deref()?,
                dependency_id: requirement.dependency_id.as_deref(),
            })
        }),
    )?;
    plan_tickets.sort_by_key(|planned| {
        let key = planned.ticket.occurrence_key.clone().unwrap_or_default();
        (
            std::cmp::Reverse(dag.stages.get(&key).copied().unwrap_or_default()),
            key,
        )
    });
    let repository = state.order_repository()?;
    let plan_result = repository
        .create_order_plan(NewOrderPlan {
            order,
            price_snapshot: frozen.revision.snapshot,
            operations: frozen.operations,
            requirements: frozen.requirements,
            tickets: plan_tickets,
            reservation: Some(NewPlanReservation {
                stages: dag.stages.clone(),
            }),
        })
        .await;
    let plan_result = match plan_result {
        Ok(plan_result) => plan_result,
        Err(OrderError::ReservationShortfall(shortfalls)) => {
            return Err(ApiError::ReservationDrift(ReservationDriftDetail {
                preview,
                decreased: Vec::new(),
                shortfalls,
            }));
        }
        Err(error) => return Err(error.into()),
    };

    // A freshly created Order has no fulfillment links yet by construction
    // (`create_order_plan` links requirements to tickets only through
    // `operation_occurrence_key`/prerequisites, never through
    // `order_requirement_fulfillments`), so every requirement's state is
    // InventorySatisfied or NeedsAction -- no need to query fulfillments
    // back out.
    let empty_fulfillments = vec![Vec::new(); plan_result.requirements.len()];
    let production_plan = production_plan_view(
        plan_result.operations,
        &plan_result.requirements,
        &plan_result.tickets,
    )?;
    // Create Epic reserves only the frozen reuse, which never exceeds a
    // requirement's need (a fully reused one is already InventorySatisfied).
    let mut response = order_detail_response(
        &plan_result.order,
        plan_result.requirements,
        empty_fulfillments,
        &HashMap::new(),
    );
    response.production_plan = production_plan;
    response.reuse_increased = reuse_increased;
    Ok((StatusCode::CREATED, Json(response)).into_response())
}

/// `POST /api/builds/:build_id/orders` body: the live overlay command
/// (flattened, so a bare command still works) plus, optionally, the reuse
/// the client previewed. The Epic always reserves its frozen reuse.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct CreateOrderRequest {
    #[serde(flatten)]
    command: PreviewBuildPlanCommand,
    /// The previewed reuse to hold the freeze to (less reuse now -> 409
    /// drift). Absent: nothing to compare; the Epic still reserves, and a
    /// shortfall under the lock is still a 409.
    #[serde(default)]
    reservation: Option<CreateOrderReservation>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct CreateOrderReservation {
    /// The per-type reuse the client previewed and the user confirmed.
    #[serde(default)]
    expected_reuse: Vec<ExpectedReuse>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ExpectedReuse {
    type_id: i64,
    quantity: u64,
}

impl EpicReusePreview {
    fn of(requirements: &[NewOrderRequirement]) -> Self {
        let names: BTreeMap<i64, &str> = requirements
            .iter()
            .map(|requirement| (requirement.type_id, requirement.captured_name.as_str()))
            .collect();
        Self {
            reuse: reuse_by_type(requirements)
                .into_iter()
                .map(|(type_id, quantity)| ReuseLine {
                    type_id,
                    type_name: names.get(&type_id).copied().unwrap_or_default().to_string(),
                    quantity,
                })
                .collect(),
        }
    }
}

/// `POST /api/builds/:build_id/orders/preview`: run the same freeze Create
/// Epic would, persist nothing, and return the per-type reuse the dialog
/// shows (and later sends back as `expectedReuse`).
pub(super) async fn preview_order(
    State(state): State<AppState>,
    Path(build_id): Path<uuid::Uuid>,
    Json(command): Json<PreviewBuildPlanCommand>,
) -> Result<Json<EpicReusePreview>, ApiError> {
    let (workspace_id, owner_id) = workspace_context(&state).await?;
    let build_id = BuildId(build_id);
    state
        .industry_repository()?
        .get_build(workspace_id, build_id)
        .await?;
    let frozen = state
        .order_plan_coordinator()?
        .freeze(workspace_id, owner_id, build_id, command)
        .await?;
    Ok(Json(EpicReusePreview::of(&frozen.requirements)))
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct OrderSummaryResponse {
    #[serde(flatten)]
    order: Order,
    status: OrderStatus,
    rollup: OrderRequirementRollup,
}

#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum ArchivedFilter {
    #[default]
    Active,
    Archived,
    All,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ListOrdersQuery {
    #[serde(default)]
    archived: ArchivedFilter,
}

/// Board-scoped listing: the derived Epic `status`/`rollup` every card
/// needs (`OrderStatus` is still the Epic-lifecycle enum -- Blocked/Ready
/// there mean "requirements unmet/met", a separate axis from a Ticket's
/// user-controlled workflow status), without the full
/// `requirements`/`linkedTickets` detail
/// only the Order detail page needs. Reuses `fetch_order_detail` per order
/// rather than a separate derivation path -- N+1 queries, acceptable at
/// this app's single-workspace scale (same precedent as the existing
/// Board's "fetch everything once" ticket/run loading).
///
/// `archived` filters in-memory (small, personal-scale dataset, same
/// precedent as `list_tickets`'s own `showBatched` filtering) rather than
/// in SQL -- default `active` (`archivedAt IS NULL`): the Board shows only
/// active work by default.
pub(super) async fn list_orders(
    State(state): State<AppState>,
    Query(query): Query<ListOrdersQuery>,
) -> Result<Json<Vec<OrderSummaryResponse>>, ApiError> {
    let (workspace_id, owner_id) = workspace_context(&state).await?;
    let summaries = epic_summaries(&state, workspace_id, owner_id, query.archived)
        .await?
        .into_iter()
        .map(|epic| OrderSummaryResponse {
            order: epic.order,
            status: epic.status,
            rollup: epic.rollup,
        })
        .collect();
    Ok(Json(summaries))
}

/// An Epic with its derived status and requirement counts.
pub(crate) struct EpicSummary {
    pub(crate) order: Order,
    pub(crate) status: OrderStatus,
    pub(crate) rollup: OrderRequirementRollup,
    pub(crate) unmet: Vec<UnmetRequirement>,
}

/// The Epics behind the Board's list and the MCP overview.
pub(crate) async fn epic_summaries(
    state: &AppState,
    workspace_id: iskworks_core::WorkspaceId,
    owner_id: iskworks_core::OwnerId,
    archived: ArchivedFilter,
) -> Result<Vec<EpicSummary>, ApiError> {
    let repository = state.order_repository()?;
    let orders: Vec<Order> = repository
        .list_orders(workspace_id, owner_id)
        .await?
        .into_iter()
        .filter(|order| match archived {
            ArchivedFilter::Active => order.archived_at.is_none(),
            ArchivedFilter::Archived => order.archived_at.is_some(),
            ArchivedFilter::All => true,
        })
        .collect();
    let mut data = load_order_detail_data(&*repository, workspace_id, &orders).await?;
    let mut summaries = Vec::with_capacity(orders.len());
    for order in &orders {
        let detail = order_detail(order, &mut data)?;
        summaries.push(EpicSummary {
            order: detail.order,
            status: detail.status,
            rollup: detail.rollup,
            unmet: unmet_requirements(&detail.requirements),
        });
    }
    Ok(summaries)
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OrderTicketSummary {
    #[serde(flatten)]
    pub(crate) ticket: Ticket,
    /// Every currently-unmet prerequisite of this ticket -- the derived
    /// dependency/blocker read model. Empty for a `Complete` or `Canceled`
    /// ticket, which has nothing left to wait on (completing its Epic
    /// releases the reservations that met its prerequisites), and for
    /// Acquisition/Generic tickets, which have no prerequisites.
    pub(crate) blocked_by: Vec<TicketBlockerRef>,
    /// This ticket's own frozen material need -- empty for Acquisition,
    /// populated for Manufacturing/Reaction regardless of status (the
    /// Required Materials table stays visible after the ticket unblocks).
    pub(crate) prerequisites: Vec<TicketPrerequisite>,
    /// Derived accounting/execution state from the ticket's explicit
    /// inventory recordings -- `Some` for Acquisition/Manufacturing/
    /// Reaction/Invention, `None` for Generic (which has no recording contract at
    /// all -- absence here means "not applicable", not "missing").
    /// Orthogonal to `status`: a `complete` ticket may still be
    /// `notRecorded`.
    pub(crate) recording: Option<TicketRecordingSummary>,
    pub(crate) recordings: Vec<TicketInventoryRecording>,
}

/// Every standalone `order::Ticket` the caller owns. Fetches everything and
/// lets the Board filter client-side, matching the same "small,
/// personal-scale dataset" convention used elsewhere -- no `archived`
/// query param here either. A fixed handful of reads however many tickets
/// there are: per-ticket lookups made the Board slow once it held ~100.
pub(super) async fn list_order_tickets(
    State(state): State<AppState>,
) -> Result<Json<Vec<OrderTicketSummary>>, ApiError> {
    let (workspace_id, owner_id) = workspace_context(&state).await?;
    // So an invention recording reports the copies found since.
    state.attach_copy_costs(workspace_id).await;
    Ok(Json(
        ticket_summaries(&state, workspace_id, owner_id).await?,
    ))
}

/// The tickets behind the Board and the MCP `list_tickets` tool. Only reads.
pub(crate) async fn ticket_summaries(
    state: &AppState,
    workspace_id: iskworks_core::WorkspaceId,
    owner_id: iskworks_core::OwnerId,
) -> Result<Vec<OrderTicketSummary>, ApiError> {
    let repository = state.order_repository()?;
    let tickets = repository.list_tickets(workspace_id, owner_id).await?;
    let ticket_ids: Vec<TicketId> = tickets.iter().map(|ticket| ticket.id).collect();

    let mut prerequisites_by_ticket: HashMap<TicketId, Vec<TicketPrerequisite>> = HashMap::new();
    for prerequisite in repository
        .list_ticket_prerequisites_for_tickets(&ticket_ids)
        .await?
    {
        prerequisites_by_ticket
            .entry(prerequisite.ticket_id)
            .or_default()
            .push(prerequisite);
    }
    let mut recordings_by_ticket: HashMap<TicketId, Vec<TicketInventoryRecording>> = HashMap::new();
    for recording in repository
        .list_ticket_inventory_recordings_for_tickets(&ticket_ids)
        .await?
    {
        recordings_by_ticket
            .entry(recording.ticket_id)
            .or_default()
            .push(recording);
    }
    // A combined ticket's prerequisites name the Epics they serve.
    let order_ids: Vec<OrderId> = tickets
        .iter()
        .filter_map(|ticket| ticket.order_id)
        .chain(
            prerequisites_by_ticket
                .values()
                .flatten()
                .filter_map(|prerequisite| prerequisite.order_id),
        )
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    let held_by_order =
        held_requirement_keys_by_order(&*repository, workspace_id, &order_ids).await?;

    // What each open ticket still waits on. A finished ticket waits on
    // nothing. Otherwise derived independently of the open lane (To Do /
    // In Progress) it sits in.
    let unheld_by_ticket: HashMap<TicketId, Vec<TicketPrerequisite>> = tickets
        .iter()
        .filter(|ticket| {
            !matches!(
                ticket.status,
                TicketStatus::Complete | TicketStatus::Canceled
            )
        })
        .map(|ticket| {
            let prerequisites = prerequisites_by_ticket
                .get(&ticket.id)
                .map(Vec::as_slice)
                .unwrap_or_default();
            (
                ticket.id,
                unheld_prerequisites(&held_by_order, ticket.order_id, prerequisites),
            )
        })
        .collect();
    let unheld_ids: Vec<TicketPrerequisiteId> = unheld_by_ticket
        .values()
        .flatten()
        .map(|prerequisite| prerequisite.id)
        .collect();
    let links = repository
        .list_ticket_prerequisite_fulfillments_for_prerequisites(&unheld_ids)
        .await?;
    // Fulfilling tickets are almost always the caller's own, already
    // loaded; anything else is looked up on its own.
    let mut fulfilling: HashMap<TicketId, (String, TicketStatus)> = tickets
        .iter()
        .map(|ticket| (ticket.id, (ticket.display_id.clone(), ticket.status)))
        .collect();
    let mut fulfillments_by_prerequisite: HashMap<
        TicketPrerequisiteId,
        Vec<(TicketId, String, TicketStatus, u64)>,
    > = HashMap::new();
    for link in links {
        if !fulfilling.contains_key(&link.fulfilling_ticket_id) {
            let ticket = repository
                .get_ticket(workspace_id, link.fulfilling_ticket_id)
                .await?;
            fulfilling.insert(ticket.id, (ticket.display_id, ticket.status));
        }
        let (display_id, status) = &fulfilling[&link.fulfilling_ticket_id];
        let entry = fulfillments_by_prerequisite
            .entry(link.ticket_prerequisite_id)
            .or_default();
        if *status != TicketStatus::Canceled {
            entry.push((
                link.fulfilling_ticket_id,
                display_id.clone(),
                *status,
                link.allocated_quantity,
            ));
        }
    }

    // A made component's ticket is linked by its frozen step, as in
    // `order_detail`, not by a fulfillment row.
    let mut producers: HashMap<(OrderId, String), (TicketId, String, TicketStatus)> =
        HashMap::new();
    for ticket in &tickets {
        if ticket.status == TicketStatus::Canceled {
            continue;
        }
        for operation in &ticket.operations {
            producers
                .entry((operation.order_id, operation.occurrence_key.clone()))
                .or_insert_with(|| (ticket.id, ticket.display_id.clone(), ticket.status));
        }
    }

    let mut summaries = Vec::with_capacity(tickets.len());
    for ticket in tickets {
        let prerequisites = prerequisites_by_ticket
            .remove(&ticket.id)
            .unwrap_or_default();
        let blocked_by = unheld_by_ticket
            .get(&ticket.id)
            .map(|unheld| {
                let mut blockers = derive_ticket_blockers(unheld, &fulfillments_by_prerequisite);
                name_producers(&mut blockers, unheld, ticket.order_id, &producers);
                blockers
            })
            .unwrap_or_default();
        // Derived recording summary. Acquisition: requested = ticket
        // quantity, recorded = Σ recorded_quantity. Manufacturing/Reaction:
        // requested = execution_snapshot.runs (frozen at creation for the
        // ticket's intended output), recorded = Σ runs_completed. A null
        // snapshot means a legacy ticket created before the plan was frozen
        // -- it falls back to the recorded amount, so its state can only be
        // NotRecorded or Recorded, never Partial.
        let recordings = recordings_by_ticket.remove(&ticket.id).unwrap_or_default();
        let recording = match ticket.kind {
            TicketKind::Acquisition => {
                let recorded: u64 = recordings
                    .iter()
                    .filter(|recording| recording.reverted_at.is_none())
                    .filter_map(|recording| recording.recorded_quantity)
                    .sum();
                // `quantity` is guaranteed `Some` for every Acquisition
                // ticket (`tickets_quantity_required_unless_generic`).
                Some(derive_recording_summary(
                    ticket.quantity.unwrap_or_default(),
                    recorded,
                ))
            }
            TicketKind::Manufacturing | TicketKind::Reaction => {
                Some(production_recording_summary(&ticket, &recordings))
            }
            // In attempts: the ticket's quantity against those recorded.
            TicketKind::Invention => {
                let recorded: u64 = recordings
                    .iter()
                    .filter(|recording| recording.reverted_at.is_none())
                    .filter_map(|recording| recording.runs_completed)
                    .sum();
                Some(derive_recording_summary(
                    ticket.quantity.unwrap_or_default(),
                    recorded,
                ))
            }
            // Generic has no recording contract at all -- "not recorded"
            // would misleadingly imply something is missing.
            TicketKind::Generic => None,
        };
        summaries.push(OrderTicketSummary {
            ticket,
            blocked_by,
            prerequisites,
            recording,
            recordings,
        });
    }
    Ok(summaries)
}

/// Names the ticket of the step that makes each blocker, where no fulfillment
/// names one. It stays a blocker even when that ticket is complete: only the
/// output the Epic holds meets the need.
fn name_producers(
    blockers: &mut [TicketBlockerRef],
    prerequisites: &[TicketPrerequisite],
    ticket_order_id: Option<OrderId>,
    producers: &HashMap<(OrderId, String), (TicketId, String, TicketStatus)>,
) {
    for blocker in blockers {
        if blocker.representative_fulfilling_ticket_id.is_some() {
            continue;
        }
        let producer = prerequisites
            .iter()
            .find(|prerequisite| prerequisite.id == blocker.prerequisite_id)
            .filter(|prerequisite| prerequisite.kind != RequirementKind::Buy)
            .and_then(|prerequisite| {
                let order_id = prerequisite.epic(ticket_order_id)?;
                let key = prerequisite.child_occurrence_key.clone()?;
                producers.get(&(order_id, key))
            });
        if let Some((id, display_id, status)) = producer {
            blocker.representative_fulfilling_ticket_id = Some(*id);
            blocker.representative_fulfilling_ticket_display_id = Some(display_id.clone());
            blocker.representative_fulfilling_ticket_status = Some(*status);
        }
    }
}

pub(super) async fn get_order(
    State(state): State<AppState>,
    Path(order_id): Path<uuid::Uuid>,
) -> Result<Json<OrderDetailResponse>, ApiError> {
    let (workspace_id, _owner_id) = workspace_context(&state).await?;
    let response = fetch_order_detail(&state, workspace_id, OrderId(order_id)).await?;
    Ok(Json(response))
}

/// Shared by `get_order` and the lifecycle actions below, which all need
/// the same derived `OrderStatus` -- `start_order` to guard `Ready`,
/// `complete_order` to guard `InProgress`, and both to return the
/// post-transition detail view without a second, separate response-shape
/// computation.
pub(super) async fn fetch_order_detail(
    state: &AppState,
    workspace_id: iskworks_core::WorkspaceId,
    order_id: OrderId,
) -> Result<OrderDetailResponse, ApiError> {
    let repository = state.order_repository()?;
    let order = repository.get_order(workspace_id, order_id).await?;
    let orders = [order];
    let mut data = load_order_detail_data(&*repository, workspace_id, &orders).await?;
    order_detail(&orders[0], &mut data)
}

/// Everything `order_detail` derives Epics' detail views from, loaded in
/// a fixed handful of reads however many Epics there are -- so the Board's
/// Epic list costs the same few queries as one Epic's detail.
pub(super) struct OrderDetailData {
    requirements: HashMap<OrderId, Vec<OrderRequirement>>,
    tickets: HashMap<OrderId, Vec<Ticket>>,
    operations: HashMap<OrderId, Vec<PlanOperation>>,
    fulfillments: HashMap<OrderRequirementId, Vec<OrderRequirementFulfillment>>,
    /// The tickets those fulfillments link to, wherever they live.
    linked_tickets: HashMap<TicketId, Ticket>,
    /// Version-3 Epics' requirements only.
    reservation_totals: HashMap<OrderRequirementId, RequirementReservationTotals>,
}

pub(super) async fn load_order_detail_data(
    repository: &dyn OrderRepository,
    workspace_id: iskworks_core::WorkspaceId,
    orders: &[Order],
) -> Result<OrderDetailData, ApiError> {
    let order_ids: Vec<OrderId> = orders.iter().map(|order| order.id).collect();
    let mut requirements: HashMap<OrderId, Vec<OrderRequirement>> = HashMap::new();
    for requirement in repository
        .list_order_requirements_for_orders(&order_ids)
        .await?
    {
        requirements
            .entry(requirement.order_id)
            .or_default()
            .push(requirement);
    }
    let mut tickets: HashMap<OrderId, Vec<Ticket>> = HashMap::new();
    for ticket in repository
        .list_tickets_for_orders(workspace_id, &order_ids)
        .await?
    {
        // A combined ticket belongs to every Epic it executes operations of.
        for order_id in ticket.epics() {
            tickets.entry(order_id).or_default().push(ticket.clone());
        }
    }
    let mut operations: HashMap<OrderId, Vec<PlanOperation>> = HashMap::new();
    for operation in repository
        .list_order_plan_operations_for_orders(&order_ids)
        .await?
    {
        operations
            .entry(operation.order_id)
            .or_default()
            .push(operation);
    }
    let requirement_ids: Vec<OrderRequirementId> = requirements
        .values()
        .flatten()
        .map(|requirement| requirement.id)
        .collect();
    let mut fulfillments: HashMap<OrderRequirementId, Vec<OrderRequirementFulfillment>> =
        HashMap::new();
    for link in repository
        .list_order_requirement_fulfillments_for_requirements(&requirement_ids)
        .await?
    {
        fulfillments
            .entry(link.order_requirement_id)
            .or_default()
            .push(link);
    }
    let linked_ids: Vec<TicketId> = fulfillments
        .values()
        .flatten()
        .map(|link| link.ticket_id)
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    let linked_tickets: HashMap<TicketId, Ticket> = if linked_ids.is_empty() {
        HashMap::new()
    } else {
        repository
            .get_tickets(workspace_id, &linked_ids)
            .await?
            .into_iter()
            .map(|ticket| (ticket.id, ticket))
            .collect()
    };
    let reserving: Vec<OrderId> = orders
        .iter()
        .filter(|order| order.planning_snapshot_version >= 3)
        .map(|order| order.id)
        .collect();
    let reservation_totals = if reserving.is_empty() {
        HashMap::new()
    } else {
        repository
            .requirement_reservation_totals_for_orders(workspace_id, &reserving)
            .await?
            .into_iter()
            .map(|totals| (totals.requirement_id, totals))
            .collect()
    };
    Ok(OrderDetailData {
        requirements,
        tickets,
        operations,
        fulfillments,
        linked_tickets,
        reservation_totals,
    })
}

/// One Epic's detail view from already-loaded `data`, taking that Epic's
/// rows out of it.
pub(super) fn order_detail(
    order: &Order,
    data: &mut OrderDetailData,
) -> Result<OrderDetailResponse, ApiError> {
    let requirements = data.requirements.remove(&order.id).unwrap_or_default();
    let order_tickets = data.tickets.remove(&order.id).unwrap_or_default();

    let mut fulfillments_per_requirement = Vec::with_capacity(requirements.len());
    for requirement in &requirements {
        let links = data
            .fulfillments
            .remove(&requirement.id)
            .unwrap_or_default();
        let mut linked = Vec::with_capacity(links.len());
        for link in links {
            let ticket = data
                .linked_tickets
                .get(&link.ticket_id)
                .ok_or(iskworks_core::order::OrderError::TicketNotFound)?;
            if ticket.status != TicketStatus::Canceled {
                linked.push(LinkedTicketRef {
                    id: ticket.id,
                    display_id: ticket.display_id.clone(),
                    status: ticket.status,
                    allocated_quantity: link.allocated_quantity,
                    producer: false,
                });
            }
        }
        // A produced (Build/React) requirement is fulfilled by its frozen
        // producer step's ticket, linked by occurrence key rather than a
        // fulfillment row: count it, so the requirement reads as in hand
        // (and later satisfied) once the step has a ticket.
        if requirement.kind != RequirementKind::Buy {
            if let Some(producer) = requirement.child_occurrence_key.as_deref().and_then(|key| {
                order_tickets.iter().find(|ticket| {
                    ticket.executes(requirement.order_id, key)
                        && ticket.status != TicketStatus::Canceled
                })
            }) {
                if !linked.iter().any(|link| link.id == producer.id) {
                    linked.push(LinkedTicketRef {
                        id: producer.id,
                        display_id: producer.display_id.clone(),
                        status: producer.status,
                        allocated_quantity: requirement.fresh_quantity,
                        producer: true,
                    });
                }
            }
        }
        fulfillments_per_requirement.push(linked);
    }

    let operations = data.operations.remove(&order.id).unwrap_or_default();
    let production_plan = if operations.is_empty() {
        None
    } else {
        production_plan_view(operations, &requirements, &order_tickets)?
    };
    let mut held: HashMap<OrderRequirementId, u64> = HashMap::new();
    let inventory = if order.planning_snapshot_version >= 3 {
        let mut summary = EpicInventorySummary {
            planned_reuse: requirements.iter().map(|r| r.reused_quantity).sum(),
            ..EpicInventorySummary::default()
        };
        held = requirements
            .iter()
            .filter_map(|requirement| data.reservation_totals.remove(&requirement.id))
            .map(|totals| {
                summary.reserved += totals.reserved;
                summary.used += totals.consumed;
                (totals.requirement_id, totals.reserved + totals.consumed)
            })
            .collect();
        // Units of different items don't add up to anything meaningful;
        // count items (requirements reusing stock) instead.
        for requirement in requirements.iter().filter(|r| r.reused_quantity > 0) {
            summary.items_planned += 1;
            if held.get(&requirement.id).copied().unwrap_or(0) >= requirement.reused_quantity {
                summary.items_held += 1;
            }
        }
        Some(summary)
    } else {
        None
    };
    let mut response =
        order_detail_response(order, requirements, fulfillments_per_requirement, &held);
    response.production_plan = production_plan;
    response.inventory = inventory;
    Ok(response)
}

/// Starting is only valid once every requirement is satisfied
/// (`OrderStatus::Ready`) -- a *derived* precondition the repository
/// itself can't check (see `OrderRepository`'s own doc), so this route
/// computes the Epic's detail view and guards on its `status` first.
///
/// The stored-state half of the rule (not yet started, completed or
/// canceled) is enforced again, atomically, by the repository's guarded
/// `UPDATE`, so two concurrent starts cannot both succeed. The requirement
/// half is advisory: it reads the requirements as of this request.
///
/// Starting changes nothing but the Epic row, so the response is the
/// detail already loaded, with the started Epic and its new status.
pub(super) async fn start_order(
    State(state): State<AppState>,
    Path(order_id): Path<uuid::Uuid>,
) -> Result<Json<OrderDetailResponse>, ApiError> {
    let (workspace_id, _owner_id) = workspace_context(&state).await?;
    let order_id = OrderId(order_id);
    let mut detail = fetch_order_detail(&state, workspace_id, order_id).await?;
    if detail.status != OrderStatus::Ready {
        return Err(iskworks_core::order::OrderError::OrderNotStartable.into());
    }
    let order = state
        .order_repository()?
        .start_order(workspace_id, order_id)
        .await?;
    detail.status = iskworks_core::order::derive_order_status(&order, &[]);
    detail.order = order;
    Ok(Json(detail))
}

/// Completing is only valid from `OrderStatus::InProgress`: started, and
/// neither completed nor canceled. That is purely stored state, so the
/// repository's guarded `UPDATE` is the whole check, atomic with the write
/// (`OrderNotCompletable`, or `OrderNotFound`).
///
/// It is a **purely organizational** transition -- it stamps
/// `completed_at` and releases what the Epic still holds. Final production
/// output is posted by the root Manufacturing ticket's explicit
/// `record-production`, never by Order completion, so this route consumes
/// no requirements and posts no production output. Workflow status and
/// recording state are independent: a Complete Order may have an
/// unrecorded root ticket, and a recorded root ticket may sit under a
/// still-open Order.
pub(super) async fn complete_order(
    State(state): State<AppState>,
    Path(order_id): Path<uuid::Uuid>,
) -> Result<Json<OrderDetailResponse>, ApiError> {
    let (workspace_id, _owner_id) = workspace_context(&state).await?;
    let order_id = OrderId(order_id);
    state
        .order_repository()?
        .complete_order(workspace_id, order_id)
        .await?;
    // Completing releases reservations, so the detail is loaded afterwards.
    Ok(Json(
        fetch_order_detail(&state, workspace_id, order_id).await?,
    ))
}

/// Cancellation is a purely stored-state precondition (see
/// `OrderStore::cancel_order`'s own doc) -- unlike `start_order`/
/// `complete_order`, no derived-status guard needs computing here first.
pub(super) async fn cancel_order(
    State(state): State<AppState>,
    Path(order_id): Path<uuid::Uuid>,
) -> Result<Json<OrderDetailResponse>, ApiError> {
    let (workspace_id, _owner_id) = workspace_context(&state).await?;
    let order_id = OrderId(order_id);
    state
        .order_repository()?
        .cancel_order(workspace_id, order_id)
        .await?;
    Ok(Json(
        fetch_order_detail(&state, workspace_id, order_id).await?,
    ))
}

pub(super) async fn archive_order(
    State(state): State<AppState>,
    Path(order_id): Path<uuid::Uuid>,
) -> Result<Json<OrderDetailResponse>, ApiError> {
    let (workspace_id, _owner_id) = workspace_context(&state).await?;
    let order_id = OrderId(order_id);
    state
        .order_repository()?
        .archive_order(workspace_id, order_id)
        .await?;
    Ok(Json(
        fetch_order_detail(&state, workspace_id, order_id).await?,
    ))
}

pub(super) async fn restore_order(
    State(state): State<AppState>,
    Path(order_id): Path<uuid::Uuid>,
) -> Result<Json<OrderDetailResponse>, ApiError> {
    let (workspace_id, _owner_id) = workspace_context(&state).await?;
    let order_id = OrderId(order_id);
    state
        .order_repository()?
        .restore_order(workspace_id, order_id)
        .await?;
    Ok(Json(
        fetch_order_detail(&state, workspace_id, order_id).await?,
    ))
}

/// Permanently delete an Epic/Order and its frozen plan. Member tickets are
/// detached and their inventory recordings/history survive. `204` on
/// success, `404` if it does not exist.
pub(super) async fn delete_order(
    State(state): State<AppState>,
    Path(order_id): Path<uuid::Uuid>,
) -> Result<StatusCode, ApiError> {
    let (workspace_id, _owner_id) = workspace_context(&state).await?;
    state
        .order_repository()?
        .delete_order(workspace_id, OrderId(order_id))
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
