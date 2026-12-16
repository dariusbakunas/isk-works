//! The whole universe's stargate graph, for courier routes and "near
//! system" searches. About 8k systems and 14k gates: built once per process
//! for the active SDE import and rebuilt when a new import becomes active.

use std::sync::Arc;

use iskworks_core::market_orders::JumpGraph;
use iskworks_sde::{SdeError, SdeReadRepository};
use tokio::sync::Mutex;
use uuid::Uuid;

pub struct UniverseJumpGraph {
    sde: Arc<dyn SdeReadRepository>,
    cached: Mutex<Option<(Uuid, Arc<JumpGraph>)>>,
}

impl UniverseJumpGraph {
    #[must_use]
    pub fn new(sde: Arc<dyn SdeReadRepository>) -> Self {
        Self {
            sde,
            cached: Mutex::new(None),
        }
    }

    /// The graph of the active SDE import, or `None` when no SDE is
    /// imported. Concurrent callers wait for one build rather than each
    /// reading every gate.
    pub async fn graph(&self) -> Result<Option<Arc<JumpGraph>>, SdeError> {
        let Some(active) = self.sde.active_sde().await? else {
            return Ok(None);
        };
        let mut cached = self.cached.lock().await;
        if let Some((import_id, graph)) = cached.as_ref() {
            if *import_id == active.import_id {
                return Ok(Some(Arc::clone(graph)));
            }
        }
        let graph = Arc::new(JumpGraph::from_edges(self.sde.stargate_edges().await?));
        *cached = Some((active.import_id, Arc::clone(&graph)));
        Ok(Some(graph))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex as StdMutex;

    use async_trait::async_trait;
    use chrono::Utc;
    use iskworks_sde::{ActiveSde, FakeSdeRead, ImportCounts};

    use super::*;

    struct CountingSde {
        import_id: StdMutex<Option<Uuid>>,
        edges: StdMutex<Vec<(i64, i64)>>,
        edge_reads: StdMutex<usize>,
    }

    impl CountingSde {
        fn new(import: u128, edges: Vec<(i64, i64)>) -> Self {
            Self {
                import_id: StdMutex::new(Some(Uuid::from_u128(import))),
                edges: StdMutex::new(edges),
                edge_reads: StdMutex::new(0),
            }
        }
    }

    #[async_trait]
    impl FakeSdeRead for CountingSde {
        async fn active_sde(&self) -> Result<Option<ActiveSde>, SdeError> {
            Ok(
                (*self.import_id.lock().unwrap()).map(|import_id| ActiveSde {
                    import_id,
                    source_version: "test".to_string(),
                    source_label: "test".to_string(),
                    source_checksum: "test".to_string(),
                    completed_at: Utc::now(),
                    counts: ImportCounts::default(),
                }),
            )
        }

        async fn stargate_edges(&self) -> Result<Vec<(i64, i64)>, SdeError> {
            *self.edge_reads.lock().unwrap() += 1;
            Ok(self.edges.lock().unwrap().clone())
        }
    }

    #[tokio::test]
    async fn the_graph_is_built_once_per_import_and_rebuilt_on_a_new_one() {
        let sde = Arc::new(CountingSde::new(1, vec![(1, 2)]));
        let universe = UniverseJumpGraph::new(sde.clone());

        let first = universe.graph().await.unwrap().unwrap();
        let again = universe.graph().await.unwrap().unwrap();
        assert!(Arc::ptr_eq(&first, &again));
        assert_eq!(*sde.edge_reads.lock().unwrap(), 1);
        assert_eq!(first.shortest_route(1, 3, 10), None);

        *sde.import_id.lock().unwrap() = Some(Uuid::from_u128(2));
        *sde.edges.lock().unwrap() = vec![(1, 2), (2, 3)];
        let rebuilt = universe.graph().await.unwrap().unwrap();
        assert_eq!(*sde.edge_reads.lock().unwrap(), 2);
        assert_eq!(rebuilt.shortest_route(1, 3, 10).unwrap().jumps, 2);
    }

    #[tokio::test]
    async fn no_imported_sde_has_no_graph() {
        let sde = Arc::new(CountingSde::new(1, Vec::new()));
        *sde.import_id.lock().unwrap() = None;
        let universe = UniverseJumpGraph::new(sde.clone());
        assert!(universe.graph().await.unwrap().is_none());
        assert_eq!(*sde.edge_reads.lock().unwrap(), 0);
    }
}
