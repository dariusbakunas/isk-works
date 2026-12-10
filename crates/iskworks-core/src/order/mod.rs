//! Build -> Order (Epic) -> Board domain model: the Order/Ticket types, the
//! frozen whole-tree plan, pure derived-state functions (allocation,
//! recording, ticket planning, freeze), and the `OrderRepository` port the
//! storage crate implements.
//!
//! Not glob-re-exported at the crate root; callers use
//! `iskworks_core::order::X`.

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::invention::InventedCopy;
use crate::{
    AcquisitionProgressUpdate, AcquisitionRun, AcquisitionRunId, AcquisitionRunItem, BuildId,
    ConnectedCharacterId, FulfillmentScope, InventoryEventId, InventoryEventKind, Money,
    MoneyDelta, OwnerId, PriceSnapshotId, PriceSourceId, TaskExecutionSnapshot, WorkspaceId,
};

mod aggregate;
mod allocation;
mod combine;
mod consumption;
mod copy_cost;
mod epic_completion;
mod freeze;
mod frozen_execution_plan;
mod plan;
mod recording;
mod repository;
mod reservation;
mod ticket;
mod ticket_job_match;
mod ticket_plan;

pub use aggregate::*;
pub use allocation::*;
pub use combine::*;
pub use consumption::*;
pub use copy_cost::*;
pub use epic_completion::*;
pub use freeze::*;
pub use frozen_execution_plan::*;
pub use plan::*;
pub use recording::*;
pub use repository::*;
pub use reservation::*;
pub use ticket::*;
pub use ticket_job_match::*;
pub use ticket_plan::*;
