//! The workspace characters' own market orders, synced per connection by the
//! `market_orders` character source.

use std::collections::{HashMap, VecDeque};

mod competition;
mod depth;
mod margin;
mod pricing;

pub use competition::{
    buy_order_reaches, evaluate_order, trades_at_location, BookOrder, BookVisibility,
    CompetitionInput, FreshSource, OrderStanding, StandingStatus, MODIFY_COOLDOWN,
};
pub use depth::{depth, DepthOrder, OrderDepth};
pub use margin::{sell_margin, SellMargin};
pub use pricing::{
    accounting_level, next_price_step, sales_tax_rate, PriceDirection,
    ACCOUNTING_REDUCTION_PER_LEVEL, ACCOUNTING_SKILL_ID, BASE_SALES_TAX,
};

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::{ConnectedCharacterId, MarketOrderSide, StoreError, WorkspaceId};

/// How far a buy order reaches. Sell orders are always `Region` in ESI, but
/// only sell to buyers at their own location.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind", content = "jumps")]
pub enum OrderRange {
    Station,
    SolarSystem,
    /// Up to this many jumps from the order's system (1-40 in game).
    Jumps(u8),
    Region,
}

impl OrderRange {
    /// ESI's spelling: `station`, `solarsystem`, `region` or a jump count.
    #[must_use]
    pub fn from_esi(value: &str) -> Option<Self> {
        match value {
            "station" => Some(Self::Station),
            "solarsystem" => Some(Self::SolarSystem),
            "region" => Some(Self::Region),
            value => value
                .parse::<u8>()
                .ok()
                .filter(|jumps| *jumps > 0)
                .map(Self::Jumps),
        }
    }

    /// The `order_range` integer `market_order_observations` already uses:
    /// station -1, system 0, region 32767, otherwise the jump count.
    #[must_use]
    pub fn as_db_i32(self) -> i32 {
        match self {
            Self::Station => -1,
            Self::SolarSystem => 0,
            Self::Jumps(jumps) => i32::from(jumps),
            Self::Region => 32_767,
        }
    }

    #[must_use]
    pub fn from_db_i32(value: i32) -> Option<Self> {
        match value {
            -1 => Some(Self::Station),
            0 => Some(Self::SolarSystem),
            32_767 => Some(Self::Region),
            value => u8::try_from(value)
                .ok()
                .filter(|jumps| *jumps > 0)
                .map(Self::Jumps),
        }
    }
}

/// Stargate connections between solar systems, for deciding whether a buy
/// order's jump range reaches a location. Gates work both ways, so every
/// edge is walked in both directions.
#[derive(Debug, Clone, Default, Eq, PartialEq)]
pub struct JumpGraph {
    neighbours: HashMap<i64, Vec<i64>>,
}

impl JumpGraph {
    pub fn from_edges(edges: impl IntoIterator<Item = (i64, i64)>) -> Self {
        let mut neighbours: HashMap<i64, Vec<i64>> = HashMap::new();
        for (from, to) in edges {
            neighbours.entry(from).or_default().push(to);
            neighbours.entry(to).or_default().push(from);
        }
        for systems in neighbours.values_mut() {
            systems.sort_unstable();
            systems.dedup();
        }
        Self { neighbours }
    }

    /// No gates at all: the SDE was imported without stargates, so no jump
    /// range can be decided.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.neighbours.is_empty()
    }

    /// Every system within `max_jumps` of `from`, with its shortest jump
    /// count (`from` itself is 0). Systems farther away, or not connected,
    /// are absent.
    #[must_use]
    pub fn jump_distances(&self, from: i64, max_jumps: u8) -> HashMap<i64, u8> {
        let mut distances = HashMap::from([(from, 0_u8)]);
        let mut queue = VecDeque::from([from]);
        while let Some(system) = queue.pop_front() {
            let jumps = distances[&system];
            if jumps >= max_jumps {
                continue;
            }
            for next in self.neighbours.get(&system).into_iter().flatten() {
                if !distances.contains_key(next) {
                    distances.insert(*next, jumps + 1);
                    queue.push_back(*next);
                }
            }
        }
        distances
    }

    /// The shortest stargate route from `from` to `to`, at most `max_jumps`
    /// long. Among equally short routes the one through lower system IDs
    /// wins, so the answer is the same every time. `None` when `to` is
    /// farther away or not connected; a route to the same system has 0
    /// jumps.
    #[must_use]
    pub fn shortest_route(&self, from: i64, to: i64, max_jumps: u32) -> Option<Route> {
        if from == to {
            return Some(Route {
                jumps: 0,
                systems: vec![from],
            });
        }
        let mut parents: HashMap<i64, i64> = HashMap::from([(from, from)]);
        let mut depth: HashMap<i64, u32> = HashMap::from([(from, 0)]);
        let mut queue = VecDeque::from([from]);
        while let Some(system) = queue.pop_front() {
            let jumps = depth[&system];
            if jumps >= max_jumps {
                continue;
            }
            // Neighbours are sorted, and the queue is walked in order, so the
            // first parent found is the lowest-ID one at that distance.
            for next in self.neighbours.get(&system).into_iter().flatten() {
                if parents.contains_key(next) {
                    continue;
                }
                parents.insert(*next, system);
                depth.insert(*next, jumps + 1);
                if *next == to {
                    let mut systems = vec![to];
                    let mut at = to;
                    while at != from {
                        at = parents[&at];
                        systems.push(at);
                    }
                    systems.reverse();
                    return Some(Route {
                        jumps: jumps + 1,
                        systems,
                    });
                }
                queue.push_back(*next);
            }
        }
        None
    }
}

/// A stargate route: `systems` runs from the start to the end, both
/// included, so it has `jumps + 1` entries.
#[derive(Debug, Clone, Eq, PartialEq)]
pub struct Route {
    pub jumps: u32,
    pub systems: Vec<i64>,
}

impl Route {
    /// The lowest security on the route, among systems with a known
    /// security status. `None` when none is known.
    #[must_use]
    pub fn min_security(&self, security: &HashMap<i64, Decimal>) -> Option<Decimal> {
        self.systems
            .iter()
            .filter_map(|system| security.get(system).copied())
            .min()
    }

    /// The route passes a system the game shows below 0.5 (low-sec, null-sec
    /// or wormhole space). `None` when no system's security is known.
    #[must_use]
    pub fn via_low_sec(&self, security: &HashMap<i64, Decimal>) -> Option<bool> {
        self.min_security(security)
            .map(|lowest| displayed_security(lowest) < Decimal::new(5, 1))
    }
}

/// Security status as the game shows it: one decimal, halves rounded away
/// from zero, so 0.45 shows (and counts) as 0.5 high-sec.
#[must_use]
pub fn displayed_security(security: Decimal) -> Decimal {
    security.round_dp_with_strategy(1, rust_decimal::RoundingStrategy::MidpointAwayFromZero)
}

/// One active order as ESI reported it for one connection.
#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
pub struct CharacterMarketOrder {
    pub order_id: i64,
    pub type_id: i64,
    pub region_id: i64,
    pub location_id: i64,
    pub side: MarketOrderSide,
    /// Placed on behalf of the character's corporation.
    pub is_corporation: bool,
    pub price: Decimal,
    pub volume_total: i64,
    pub volume_remain: i64,
    pub min_volume: i64,
    pub range: OrderRange,
    /// Reset by the game whenever the price is modified.
    pub issued_at: DateTime<Utc>,
    pub duration_days: i32,
    /// ISK held for a buy order; `None` on sell orders.
    pub escrow: Option<Decimal>,
}

/// A stored open order with the character that placed it.
#[derive(Debug, Clone, Eq, PartialEq)]
pub struct WorkspaceMarketOrder {
    pub order: CharacterMarketOrder,
    pub connection_id: ConnectedCharacterId,
    pub eve_character_id: i64,
    pub character_name: String,
    pub first_seen_at: DateTime<Utc>,
    /// The last sync that still returned the order.
    pub last_seen_at: DateTime<Utc>,
}

#[async_trait]
pub trait CharacterMarketOrderRepository: Send + Sync {
    /// Makes `orders` the connection's open set as of `observed_at`: they
    /// are inserted or updated (and reopened if they had been closed), and
    /// every other open order of the connection is closed. Closed orders
    /// filled, expired or were cancelled.
    async fn replace_open_orders(
        &self,
        connection_id: ConnectedCharacterId,
        orders: &[CharacterMarketOrder],
        observed_at: DateTime<Utc>,
    ) -> Result<(), StoreError>;

    /// Every open order of the workspace's connected characters.
    async fn open_market_orders(
        &self,
        workspace_id: WorkspaceId,
    ) -> Result<Vec<WorkspaceMarketOrder>, StoreError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn graph(edges: &[(i64, i64)]) -> JumpGraph {
        JumpGraph::from_edges(edges.iter().copied())
    }

    fn sec(text: &str) -> Decimal {
        text.parse().unwrap()
    }

    #[test]
    fn a_route_to_the_same_system_has_no_jumps() {
        let route = graph(&[(1, 2)]).shortest_route(7, 7, 50).unwrap();
        assert_eq!(route.jumps, 0);
        assert_eq!(route.systems, vec![7]);
    }

    #[test]
    fn the_shortest_route_crosses_a_region_border() {
        // 30000142 (The Forge) -> 30000144 -> 30000772 (another region),
        // plus a longer way round.
        let universe = graph(&[
            (30_000_142, 30_000_144),
            (30_000_144, 30_000_772),
            (30_000_142, 30_000_001),
            (30_000_001, 30_000_002),
            (30_000_002, 30_000_772),
        ]);
        let route = universe.shortest_route(30_000_142, 30_000_772, 50).unwrap();
        assert_eq!(route.jumps, 2);
        assert_eq!(route.systems, vec![30_000_142, 30_000_144, 30_000_772]);
    }

    #[test]
    fn equally_short_routes_take_the_lower_system_ids() {
        let diamond = graph(&[(1, 3), (1, 2), (2, 4), (3, 4)]);
        assert_eq!(
            diamond.shortest_route(1, 4, 50).unwrap().systems,
            vec![1, 2, 4]
        );
        assert_eq!(
            diamond.shortest_route(4, 1, 50).unwrap().systems,
            vec![4, 2, 1]
        );
    }

    #[test]
    fn an_unreachable_or_too_far_system_has_no_route() {
        let islands = graph(&[(1, 2), (2, 3), (8, 9)]);
        assert_eq!(islands.shortest_route(1, 9, 50), None);
        assert_eq!(islands.shortest_route(1, 3, 1), None);
        assert_eq!(islands.shortest_route(1, 3, 2).unwrap().jumps, 2);
    }

    #[test]
    fn security_0_45_counts_as_high_sec_but_0_44_does_not() {
        let route = graph(&[(1, 2)]).shortest_route(1, 2, 5).unwrap();
        let borderline = HashMap::from([(1, sec("0.9")), (2, sec("0.45"))]);
        assert_eq!(route.min_security(&borderline), Some(sec("0.45")));
        assert_eq!(route.via_low_sec(&borderline), Some(false));
        let low = HashMap::from([(1, sec("0.9")), (2, sec("0.44"))]);
        assert_eq!(route.via_low_sec(&low), Some(true));
        assert_eq!(route.via_low_sec(&HashMap::new()), None);
        assert_eq!(displayed_security(sec("-0.05")), sec("-0.1"));
    }

    #[test]
    fn jump_distances_follow_a_line_of_systems() {
        let line = graph(&[(1, 2), (2, 3)]);
        assert_eq!(
            line.jump_distances(1, 40),
            HashMap::from([(1, 0), (2, 1), (3, 2)])
        );
    }

    #[test]
    fn jump_distances_take_the_shortest_way_round_a_cycle() {
        // 1-2-3-4-5-1: going backwards from 1 reaches 5 in one jump.
        let cycle = graph(&[(1, 2), (2, 3), (3, 4), (4, 5), (5, 1)]);
        let distances = cycle.jump_distances(1, 40);
        assert_eq!(distances[&5], 1);
        assert_eq!(distances[&4], 2);
        assert_eq!(distances[&3], 2);
    }

    #[test]
    fn jump_distances_stop_at_the_cap() {
        let line = graph(&[(1, 2), (2, 3), (3, 4)]);
        assert_eq!(
            line.jump_distances(1, 2),
            HashMap::from([(1, 0), (2, 1), (3, 2)])
        );
    }

    #[test]
    fn unreachable_and_unknown_systems_are_absent() {
        let islands = graph(&[(1, 2), (3, 4)]);
        assert!(!islands.jump_distances(1, 40).contains_key(&3));
        assert_eq!(islands.jump_distances(99, 40), HashMap::from([(99, 0)]));
    }

    #[test]
    fn a_graph_without_gates_is_empty() {
        assert!(graph(&[]).is_empty());
        assert!(!graph(&[(1, 2)]).is_empty());
    }

    #[test]
    fn order_range_reads_every_esi_spelling() {
        assert_eq!(OrderRange::from_esi("station"), Some(OrderRange::Station));
        assert_eq!(
            OrderRange::from_esi("solarsystem"),
            Some(OrderRange::SolarSystem)
        );
        assert_eq!(OrderRange::from_esi("region"), Some(OrderRange::Region));
        assert_eq!(OrderRange::from_esi("5"), Some(OrderRange::Jumps(5)));
        assert_eq!(OrderRange::from_esi("40"), Some(OrderRange::Jumps(40)));
        assert_eq!(OrderRange::from_esi("0"), None);
        assert_eq!(OrderRange::from_esi("constellation"), None);
    }

    #[test]
    fn order_range_round_trips_the_observation_encoding() {
        for range in [
            OrderRange::Station,
            OrderRange::SolarSystem,
            OrderRange::Jumps(1),
            OrderRange::Jumps(40),
            OrderRange::Region,
        ] {
            assert_eq!(OrderRange::from_db_i32(range.as_db_i32()), Some(range));
        }
        assert_eq!(OrderRange::Station.as_db_i32(), -1);
        assert_eq!(OrderRange::Region.as_db_i32(), 32_767);
        assert_eq!(OrderRange::from_db_i32(-2), None);
    }
}
