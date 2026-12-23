//! The PI Planner: which Planetary Interaction products the planets around a
//! home system can support, and how to set colonies up for them. Pure: the
//! callers load SDE data, the player's density entries and prices.
//!
//! All quantities are per hour and in `f64`; they are estimates.

mod capacity;
mod catalogue;
mod chain;
mod effort;
mod inputs;
mod rank;
mod reach;
mod recommend;
mod saved_plans;
mod solve;
mod template;
mod what_if;
mod yields;

/// Real-SDE catalogue fixtures for tests in this and other crates.
#[cfg(any(test, feature = "test-support"))]
pub mod fixtures;

pub use capacity::{ColonyBudget, ColonyLayout, MAX_HEADS_PER_ECU};
pub use catalogue::{
    command_center_output, PiCatalogue, Recipe, COMMAND_CENTER_LEVELS, IMPORT_TAX_RATIO,
};
pub use chain::{expand, ChainDemand};
pub use effort::{
    buffers, effort, storage_needed, Buffers, ColonyVisit, Effort, EffortSettings, INTERVAL_DAYS,
    LAUNCHPAD_M3, SKYHOOK_M3, STORAGE_M3,
};
pub use inputs::{
    DensityWrite, PiPlannerInputsRepository, PlanetSettingsWrite, StoredDensity,
    StoredPlanetSettings,
};
pub use rank::{
    rank, CandidatePlanet, OutOfReach, PlannerCharacter, PlannerTarget, Prices, RankScenario,
    RankedInput, RankedProduct, Ranking,
};
pub use recommend::{
    recommend, Recommendations, RecommendedFactory, RecommendedPlanet, ResourcePlanets, ScanPlanet,
};
#[cfg(any(test, feature = "test-support"))]
pub use saved_plans::FakePiSavedPlans;
pub use saved_plans::{
    saved_plan_name, set_up_colonies, NewSavedPlan, PiSavedPlansRepository, SavedPlan,
    SavedPlanSummary, SavedPlanUpdate, SAVED_PLAN_NAME_MAX,
};
pub use solve::{
    solve, ColonyRole, FlowEnd, PiPlan, PlannedColony, PlannedFlow, PlannedTarget, SharedHotspot,
    SolveError, TargetOutcome,
};
pub use template::{
    colony_template, ColonyTemplate, TemplateLink, TemplatePin, TemplateRoute, TEMPLATE_PITCH_RAD,
};
pub use what_if::{
    what_ifs, EffortCell, ScanFirst, WhatIfs, GRID_HAUL_DAYS, GRID_RESET_DAYS, SCAN_FIRST,
    SENSITIVITY_POINTS,
};
pub use yields::{
    duration_factor, resolve_yield, DensityEntry, SecurityBand, YieldEstimate, YieldSource,
    HEAD_VALUE_PER_DENSITY_PCT,
};
