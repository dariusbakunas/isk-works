//! Shared application-service layer consumed by both `iskworks-api` and
//! `iskworks-worker`.
//!
//! Axum-free by construction: this crate never depends on `iskworks-api`
//! or any HTTP framework. It holds the orchestration services that are not
//! HTTP-specific -- `PublicMarketService`, `EsiApplicationService`,
//! `CharacterSyncService`, `CharacterRosterService`, the build-planning
//! coordinators (`BuildPreviewCoordinator` and friends), and the ESI/market
//! ports they define.

mod build_graph;
mod build_materials;
mod build_preview;
mod build_worksheet;
mod calendar;
mod character_roster;
mod character_sync;
mod contracts;
mod descendant_production_configuration;
mod esi_service;
mod evidence_refresh;
mod execution_plan;
mod fittings;
mod invention;
mod jobs;
mod manual_sync_gate;
mod market_orders;
mod operation_metrics;
mod order_plan;
mod pi_planner;
mod planetary;
mod price_demand;
mod public_contracts;
mod public_market;
mod shopping_list;
mod skill_plans;
mod skills_catalogue;
mod sync_metrics;
mod ticket_jobs;
mod type_info;
mod universe_graph;

pub use build_graph::{BuildGraphCoordinator, BuildGraphError};
pub use build_materials::{BuildMaterialsCoordinator, BuildMaterialsError, BuildMaterialsSummary};
pub use build_preview::{BuildPlanningDeps, BuildPreviewCoordinator, BuildPreviewError};
pub use build_worksheet::{BuildWorksheetCoordinator, BuildWorksheetError};
pub use calendar::{CalendarEntriesService, CalendarMilestone, CalendarRange, CalendarService};
pub use character_roster::{
    CharacterDetail, CharacterRosterEntry, CharacterRosterService, IndustryJobDto,
    SkillQueueEntryDto,
};
pub use character_sync::{AccessTokenProvider, CharacterSyncOutcome, CharacterSyncService};
pub use contracts::{
    ContractBidLine, ContractDetail, ContractItemLine, ContractListRow, ContractLocation,
    ContractParty, ContractsError, ContractsOverview, ContractsService, EntityNameSource,
    ItemsSummary, RouteSystem,
};
pub use descendant_production_configuration::{
    DescendantProductionConfigurationCoordinator, DescendantProductionConfigurationError,
};
#[cfg(any(test, feature = "test-support"))]
pub use esi_service::FakeLinkTransport;
pub use esi_service::{
    AuthorizationStart, AutomaticEiv, EsiApplicationError, EsiApplicationService,
    EsiSyncDispatcher, MarketAccessResolution, MarketAccessResolver, SystemCostIndex,
};
pub use evidence_refresh::{EvidenceRefreshSchedule, EvidenceRefreshService};
pub use execution_plan::{ExecutionPlanCoordinator, ExecutionPlanError};
pub use fittings::{
    AttributeView, CatalogueItem, CatalogueQuery, CatalogueView, ExplainedSource, FitAssetsView,
    FitCostLine, FitCostView, FitDetail, FitItemView, FitListPilot, FitPilot, FitPreview,
    FitStatsView, FitSummary, FitTextPreview, FitType, FittingService, PilotChoice, PilotHeadline,
};
pub use invention::{
    invention_ticket_snapshot, InventionProductSearch, InventionQuoteCommand,
    InventionQuoteResponse, InventionQuoteView, InventionService, InventionSkillRole,
    InventionSkillView, InventionTicketPlan, MAX_INVENTION_TICKET_ATTEMPTS,
};
pub use jobs::{
    ActiveJobs, JobCharacter, JobCharacterSnapshot, JobHistoryView, JobSlots, JobView,
    JobsCharacterSource, JobsService, JobsSyncState, SlotUsage,
};
pub use manual_sync_gate::manual_sync_wait_seconds;
pub use market_orders::{
    compare_urgency, BookUnavailable, DepthOrder, EsiStructureLocationResolver,
    MarketOrderLocation, MarketOrderLocationKind, MarketOrderRow, MarketOrdersError,
    MarketOrdersOverview, MarketOrdersService, MarketOrdersSummary, OrderDepth,
    StructureLocationResolver, TraderCharacter, TraderCharacterSource,
};
pub use order_plan::{OrderPlanCoordinator, OrderPlanError};
pub use pi_planner::{
    traded_types as pi_planner_traded_types, DensityWriteDto, PiPlannerError, PiPlannerService,
    PlanetSettingsWriteDto, PlannerCharacterSkillsDto, PlannerPlanetsDto, PlannerProductDto,
    PlannerRankingDto, PlannerScenarioDto, PlannerSolutionDto, RecommendationsDto,
    MAX_PLANNER_RADIUS,
};
pub use pi_planner::{
    PiSavedPlansService, SavePlanRequestDto, SavedPlanDto, SavedPlanSummaryDto, SavedPlanUpdateDto,
    SAVED_PLAN_SNAPSHOT_VERSION,
};
#[cfg(any(test, feature = "test-support"))]
pub use planetary::FakePlanetaryCharacters;
pub use planetary::{
    ExportDto, ExtractorDto, ImportDto, PlanetDto, PlanetaryCharacter, PlanetaryCharacterDto,
    PlanetaryCharacterSource, PlanetaryOverview, PlanetaryService, PlanetarySyncDto, StorageDto,
};
pub use price_demand::register_price_demand;
pub use public_contracts::{
    ContractIngestSettings, ContractPassReport, ListRunReport, OfferedSummary, PublicContractBid,
    PublicContractDetail, PublicContractIngest, PublicContractItemLine, PublicContractRow,
    PublicContractSearchPage, PublicContractsError, PublicContractsService, PublicCourier,
    RegionCoverage, SearchRequest,
};
pub use public_market::PublicMarketService;
pub use shopping_list::{
    ListedBuildView, ShoppingEntryView, ShoppingItemSourceView, ShoppingItemView,
    ShoppingListError, ShoppingListService, ShoppingListView, ShoppingMarketView,
    ShoppingTotalsView,
};
pub use skill_plans::{
    CharacterPlanProgress, ImportedSkillPlan, PlanTextPreview, SkillPlanDetail, SkillPlanEntryView,
    SkillPlanHeader, SkillPlanProgress, SkillPlanService, SkillPlanSummary,
};
#[cfg(any(test, feature = "test-support"))]
pub use skills_catalogue::FakeSkillsCharacters;
pub use skills_catalogue::{
    SkillCatalogueCharacter, SkillCatalogueResponse, SkillCatalogueService, SkillsCharacter,
    SkillsCharacterSource,
};
pub use sync_metrics::init_metrics as init_sync_metrics;
pub use ticket_jobs::{IndustryJobsSynced, TicketJobError, TicketJobService};
pub use type_info::{
    MetaGroupList, NamedId, TypeActivityOutcome, TypeBasics, TypeBlueprint, TypeBlueprintActivity,
    TypeIndustry, TypeInfoService, TypeInfoView, TypeListItem, TypeMaterialGroup, TypePrice,
    TypeProducer, TypeQuantity, UsedInItem, UsedInPage, UsedWithSummary, UsedWithView,
    MAX_USED_IN_LIMIT,
};
pub use universe_graph::UniverseJumpGraph;
