# Public contract search

ESI has no contract search, so ISK Works copies every outstanding public
contract of each region someone searches, then searches its copy. The copy
is shared by every workspace, like public market books.

## Ingest (worker)

The worker's `contracts` loop (`PublicContractIngest`, every 60 s) does two
things per pass:

1. **List refresh.** For each covered region whose refresh is due (every
   30 minutes, ESI's cache time), it reads every page of
   `/contracts/public/{region}/` and upserts the contracts (loans are
   dropped). A run that read every page completes: contracts it didn't see
   count a miss, and a contract is **gone** after two misses in a row, or at
   once if it has expired. One miss proves nothing, because contracts shift
   between pages while they are read. A run that fails part-way stores what
   it read, marks nothing gone and backs off. A complete run also fills each
   contract's `start_system_id`: stations from the active SDE, structures
   from any workspace that has resolved them.
2. **Items.** For each covered region, up to 500 contracts whose items are
   due, newest first, read `/contracts/public/items/{id}/` once (items never
   change). `204`, `404` and an empty cached `200` mean the contract is gone.
   A `400` means it isn't an item contract and is never asked again.
   Couriers are never asked: their `400` costs error budget. Other failures
   back off and give up after 5 tries.

A rate-limit, error-limit or downtime answer stops the pass before its next
request, and no contract is charged a failure for it. Requests use their own
4 permits (`ISKWORKS_WORKER_CONTRACT_CONCURRENCY`).

A region is covered while someone has searched it within 7 days; after that
it goes dormant and isn't refreshed. Gone contracts are deleted after 7
days, and a dormant region's contracts after 30 (both in the ESI GC pass).
A first fill of The Forge (about 32,000 contracts) takes about an hour.

## Search (API)

`GET /api/contracts/search` (`PublicContractsService::search`) registers
demand for every searched region, then runs one query per page
(`PgPublicContractRepository::search`):

- **Types.** `exact` matches contracts that offer only one of the types
  and ask for nothing (`single_type_id`, set when the items are stored).
  `contains` matches any contract offering one of them. Groups, categories
  and market groups are expanded to their published types first.
- **Blueprints.** The filters (copy or original, minimum ME, TE and runs)
  apply to the matching offered item. Originals pass a runs minimum.
- **Near system.** The system and everything within `maxJumps` (at most 20)
  by stargate, across region borders, filters `start_system_id`. Each row
  shows its jumps.
- Contracts that ask for items in return are hidden unless
  `excludeWanted=false`. Item exchanges and auctions show only once their
  items are stored, and gone or expired contracts never show.
- **Paging.** Results come in pages of 50 with a keyset cursor
  (`sort~key~contract_id`). A page link from another sort is refused.

## Valuation

A row's estimate is Σ offered `quantity × average_price` minus the same sum
over the asked-for items. Only types with a price count; the others are
listed in `unpricedTypeIds`. `average_price` is ESI's own estimate from
`/markets/prices/`, refreshed every 6 h for every type, so search never
registers market demand. The estimate is `null` when a blueprint copy is
offered (copies have no meaningful average price) or when nothing is
priced. `vsMarket = price / estimate − 1`, so negative is cheaper than the
estimate. The vs-market sort computes every candidate's estimate in the
query: about 160 ms for all of The Forge, a few ms for a type search.

## Detail

`GET /api/contracts/public/{id}` shows one contract until it is pruned,
gone or not. Every line, offered and asked for, has its average price and
the workspace's lowest sell in its default market scope. Demand is
registered for those few types, never for blueprints. An auction's bids are
read from ESI when it is opened and kept for 300 s.

`GET /api/contracts/public/regions` lists each covered region with when its
list was last read in full (`listedAt`, null while it is first indexed),
its contract count and its items still pending.
