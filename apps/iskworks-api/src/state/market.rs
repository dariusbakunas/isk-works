//! `AppState`'s market dependencies: the [`MarketDeps`] group, its
//! `with_*` builders and accessors.

use super::AppState;
use crate::error::ApiError;
use iskworks_app::PublicMarketService;
use iskworks_core::{
    AdjustedPriceRepository, MarketError, MarketRepository, MarketService, OpportunityQueryService,
};
use std::sync::{Arc, OnceLock};

/// Market data: stored and public order books, adjusted prices and the Market Orders read model.
#[derive(Clone, Default)]
pub(crate) struct MarketDeps {
    pub(crate) market_repository: Option<Arc<dyn MarketRepository>>,
    pub(super) adjusted_price_repository: Option<Arc<dyn AdjustedPriceRepository>>,
    pub(super) public_market_service: Option<Arc<PublicMarketService>>,
    pub(super) market_orders_service: Option<Arc<iskworks_app::MarketOrdersService>>,
    pub(super) opportunity_freshness: iskworks_core::OpportunityEvidenceFreshness,
    /// Built on first use and shared by every clone of the state, so a
    /// request doesn't rebuild them. Builders must not run after the first
    /// request (they don't: `main.rs` finishes the state before serving).
    built_market_orders_service: Arc<OnceLock<Arc<iskworks_app::MarketOrdersService>>>,
    built_opportunity_service: Arc<OnceLock<Arc<OpportunityQueryService>>>,
    /// The copied public contracts: ingest port (demand, coverage) and
    /// search reads, one Postgres repository behind both.
    pub(super) public_contract_repositories: Option<(
        Arc<dyn iskworks_core::public_contract::PublicContractRepository>,
        Arc<dyn iskworks_core::public_contract::PublicContractSearchRepository>,
    )>,
    pub(super) public_contracts_service: Option<Arc<iskworks_app::PublicContractsService>>,
    built_public_contracts_service: Arc<OnceLock<Arc<iskworks_app::PublicContractsService>>>,
}

impl AppState {
    /// For tests: the Market Orders read model with fake sources.
    #[must_use]
    pub fn with_market_orders_service(
        mut self,
        service: Arc<iskworks_app::MarketOrdersService>,
    ) -> Self {
        self.market.market_orders_service = Some(service);
        self
    }

    /// The Opportunities freshness windows, read once at startup
    /// (`ApiConfig::opportunity_freshness`). Unset, the core defaults apply.
    #[must_use]
    pub fn with_opportunity_freshness(
        mut self,
        freshness: iskworks_core::OpportunityEvidenceFreshness,
    ) -> Self {
        self.market.opportunity_freshness = freshness;
        self
    }

    #[must_use]
    pub fn with_market_repository(mut self, repository: Arc<dyn MarketRepository>) -> Self {
        self.market.market_repository = Some(repository);
        self
    }

    #[must_use]
    pub fn with_adjusted_price_repository(
        mut self,
        repository: Arc<dyn AdjustedPriceRepository>,
    ) -> Self {
        self.market.adjusted_price_repository = Some(repository);
        self
    }

    #[must_use]
    pub fn with_public_market_service(mut self, service: PublicMarketService) -> Self {
        self.market.public_market_service = Some(Arc::new(service));
        self
    }

    #[must_use]
    pub fn with_public_contract_repository<R>(mut self, repository: Arc<R>) -> Self
    where
        R: iskworks_core::public_contract::PublicContractRepository
            + iskworks_core::public_contract::PublicContractSearchRepository
            + 'static,
    {
        self.market.public_contract_repositories = Some((repository.clone(), repository));
        self
    }

    /// For tests: public contract search with fake sources.
    #[must_use]
    pub fn with_public_contracts_service(
        mut self,
        service: Arc<iskworks_app::PublicContractsService>,
    ) -> Self {
        self.market.public_contracts_service = Some(service);
        self
    }

    /// Public contract search, built from the public contract, market and
    /// SDE stores (unless a test injected it). Needs EVE SSO, which names
    /// issuers and resolves structures.
    pub(crate) fn public_contracts_service(
        &self,
    ) -> Result<Arc<iskworks_app::PublicContractsService>, ApiError> {
        if let Some(service) = &self.market.public_contracts_service {
            return Ok(service.clone());
        }
        if let Some(service) = self.market.built_public_contracts_service.get() {
            return Ok(service.clone());
        }
        let (contracts, search) = self
            .market
            .public_contract_repositories
            .clone()
            .ok_or_else(|| {
                ApiError::Store(iskworks_core::StoreError::Persistence(
                    "Public contract storage is unavailable.".to_string(),
                ))
            })?;
        let esi_service = self.esi_service()?;
        let market = self.market_repository()?;
        let service = iskworks_app::PublicContractsService::new(
            contracts,
            search,
            market.clone(),
            self.sde_repository.clone(),
            esi_service.clone(),
            Arc::new(iskworks_app::UniverseJumpGraph::new(
                self.sde_repository.clone(),
            )),
            esi_service.transport(),
        )
        .with_structure_resolver(Arc::new(
            iskworks_app::EsiStructureLocationResolver::new(esi_service, market),
        ));
        Ok(self
            .market
            .built_public_contracts_service
            .get_or_init(|| Arc::new(service))
            .clone())
    }

    pub(crate) fn market_repository(&self) -> Result<Arc<dyn MarketRepository>, ApiError> {
        self.market.market_repository.clone().ok_or_else(|| {
            ApiError::Market(MarketError::Persistence(
                "Market persistence is unavailable.".to_string(),
            ))
        })
    }

    /// The Market Orders read model, built from the ESI, market and
    /// inventory stores (unless a test injected one). Structure resolution
    /// is added when EVE SSO is configured.
    pub(crate) fn market_orders_service(
        &self,
    ) -> Result<Arc<iskworks_app::MarketOrdersService>, ApiError> {
        if let Some(service) = &self.market.market_orders_service {
            return Ok(service.clone());
        }
        if let Some(service) = self.market.built_market_orders_service.get() {
            return Ok(service.clone());
        }
        let esi = self
            .esi
            .esi_repository
            .clone()
            .ok_or(ApiError::ServiceUnavailable(
                "Market order persistence is unavailable.",
            ))?;
        let market = self.market_repository()?;
        let mut service = iskworks_app::MarketOrdersService::new(
            esi.clone(),
            esi,
            market.clone(),
            self.sde_repository.clone(),
            self.inventory_repository()?,
        );
        if let Some(esi_service) = &self.esi.esi_service {
            service = service.with_structure_resolver(Arc::new(
                iskworks_app::EsiStructureLocationResolver::new(esi_service.clone(), market),
            ));
        }
        Ok(self
            .market
            .built_market_orders_service
            .get_or_init(|| Arc::new(service))
            .clone())
    }

    pub(crate) fn market_service(&self) -> Result<MarketService, ApiError> {
        Ok(MarketService::new(self.market_repository()?))
    }

    pub(crate) fn adjusted_price_repository(
        &self,
    ) -> Result<Arc<dyn AdjustedPriceRepository>, ApiError> {
        self.market
            .adjusted_price_repository
            .clone()
            .ok_or(ApiError::ServiceUnavailable(
                "Adjusted-price persistence is unavailable.",
            ))
    }

    pub(crate) fn invention_service(&self) -> Result<iskworks_app::InventionService, ApiError> {
        let mut service = iskworks_app::InventionService::new(
            self.sde_repository.clone(),
            self.industry_repository()?,
            self.market_repository()?,
            self.adjusted_price_repository()?,
        );
        if let Some(characters) = self.character_views.skills_characters.clone() {
            service = service.with_characters(characters);
        }
        Ok(service)
    }

    pub(crate) fn opportunity_service(&self) -> Result<Arc<OpportunityQueryService>, ApiError> {
        if let Some(service) = self.market.built_opportunity_service.get() {
            return Ok(service.clone());
        }
        let service = OpportunityQueryService::new(
            self.industry_repository()?,
            self.sde_repository.clone(),
            self.market_repository()?,
            self.adjusted_price_repository()?,
        )
        .with_freshness(self.market.opportunity_freshness);
        Ok(self
            .market
            .built_opportunity_service
            .get_or_init(|| Arc::new(service))
            .clone())
    }

    pub(crate) fn public_market_service(&self) -> Result<Arc<PublicMarketService>, ApiError> {
        self.market.public_market_service.clone().ok_or_else(|| {
            ApiError::Market(MarketError::Persistence(
                "Public ESI market pricing is unavailable.".to_string(),
            ))
        })
    }
}
