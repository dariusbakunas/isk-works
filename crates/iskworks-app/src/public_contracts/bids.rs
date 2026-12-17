//! Live auction bids for the detail view: read from ESI on open and kept
//! for ESI's 300 s cache time, never fetched in the background.

use std::collections::HashMap;

use chrono::{DateTime, Duration, Utc};
use iskworks_esi::PublicContractBidObservation;

/// ESI's cache time for `/contracts/public/bids/`.
pub(super) const BIDS_TTL: Duration = Duration::seconds(300);

#[derive(Default)]
pub(crate) struct BidCache {
    entries: HashMap<i64, (DateTime<Utc>, Vec<PublicContractBidObservation>)>,
}

impl BidCache {
    pub(super) fn get(
        &self,
        contract_id: i64,
        now: DateTime<Utc>,
    ) -> Option<Vec<PublicContractBidObservation>> {
        self.entries
            .get(&contract_id)
            .filter(|(read_at, _)| now - *read_at < BIDS_TTL)
            .map(|(_, bids)| bids.clone())
    }

    pub(super) fn put(
        &mut self,
        contract_id: i64,
        bids: Vec<PublicContractBidObservation>,
        now: DateTime<Utc>,
    ) {
        self.entries
            .retain(|_, (read_at, _)| now - *read_at < BIDS_TTL);
        self.entries.insert(contract_id, (now, bids));
    }
}
