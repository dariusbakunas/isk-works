# Shopping list

One list per workspace of what is left to buy, across Builds, open Epics,
invention, fits and loose items. What is already bought or on order is taken
off.

- Calculations and the storage port: `crates/iskworks-core/src/shopping_list.rs`,
  with purchases, orders and the buy price in `shopping_list/tracking.rs`
- Service: `crates/iskworks-app/src/shopping_list.rs`, with the items in
  `shopping_list/items.rs`
- Storage: `crates/iskworks-storage/src/shopping_list.rs`, tables
  `shopping_lists`, `shopping_list_entries` and `shopping_list_lines`
- Routes: `apps/iskworks-api/src/routes/shopping_list.rs`
- Window: `web/iskworks-web/src/features/shopping-list/`
- Add buttons: `web/iskworks-web/src/components/shopping-list/`

## Entries

| Kind | Lines | Quantity | Adding it again |
|---|---|---|---|
| `build` | none: projected on every read | 1; the Build's own runs count | counts from now |
| `invention` | sent with the request, per attempt | attempts | a second entry |
| `fit` | read from the saved fit, per ship | ships | replaces the lines, adds ships |
| `items` | one per type; one such entry per workspace | per line | adds to the line |

Only a plan's root Build can be added, and at most 50 of them. A fit's lines
are its hull, modules, drones and cargo (`fit_needs`). Loaded charges are left
out, because a fit doesn't say how many it takes.

## How stock is shared

Every read starts from one pool: the owner's stock minus active reservations.

1. Open Epics take what Runway gives them, oldest first. They do so even when
   the list hides them (`includeEpics: false`).
2. Entries follow by the time they were added. A Build is projected with
   `IndustryService::project_build_materials` against the same pool, so stock
   of an intermediate also shrinks what its producer needs. Invention and fits
   take each line from the pool.

Loose items come on top of stock, because adding one by hand often means
restocking. The only stock they take is what was bought since they were added
and recorded in Inventory, as far as nothing else has taken it. Without that,
recording a purchase would put the item back on the list. Stock that arrives
any other way, such as a contract or a manual adjustment, doesn't count, so
those items are taken off by hand.

So two Builds that need 100 each with 100 in stock are 100 short together. A
component with Full scope ignores stock, as in the planner.

For every item, `needed = fromStock + bought + onOrder + toBuy`.

## What is bought or on order

What stock leaves missing is covered by purchases first, then by open buy
orders. Neither covers more than is missing, so extra units show only in the
item's `purchases` and `orders`. Both are known per item, not per entry, so
they don't change an entry's or Epic's `shortItems`.

- **Bought** (`market_purchases`): personal market buys that aren't in
  Inventory, because they were never recorded or the recording was reverted.
  Only buys since the item was first needed count: the earliest `added_at` of
  the entries that need it, or `created_at` of the Epics. A loose item has its
  own time, which adding more of it doesn't change. Recording the purchase in
  Finance moves it from `bought` to `fromStock`.
- **On order**: what remains on open personal buy orders, at any location.

Corporation orders and purchases aren't counted. With Epics hidden, purchases
and orders cover only what is still shown, so `toBuy` can look too low.

Orders sync every 20 minutes and purchases every 30, so right after an order
fills its units can be in both or in neither. `synced` gives the time of the
character that synced longest ago. `synced.ordersNotAllowed` names the
characters that never granted access to their orders.

## When a Build becomes an Epic

A Build entry stops counting once an Epic was created from it after it was
added, because the Epic's own demand takes over. This is worked out on read:
canceling the Epic brings the entry back, completing it does not, and adding
the Build again makes it count from now. Entries that don't count are left out
of the response and are deleted when the list is cleared.

## When a Build can't be planned

The entry gets a `problem`, adds nothing, and `totals.incomplete` is true. The
projection runs on a copy of the pool that is kept only on success, so a broken
Build never holds on to stock. A Build whose data can't be read counts as
one of these; the storage error goes to the log only.

The projection runs with `IndustryService::quantities_only`, which skips the
price lookups the planner would otherwise do for every step.

## Prices

The list has its own market, which is the workspace's default until one is
set. The estimated cost walks the sell orders for `toBuy` units. With too few
for sale, the cost covers only those and `partialEstimate` is true. With none,
it is null and the item is counted in `unpricedCount`. Reading the list
registers what is left to buy or on order for market coverage, like a fit's
cost does.

`suggestedBuyPrice` is one price step above the best buy order that reaches the
list's station or structure (`shopping_buy_price`). It reads the whole region's
orders, since a buy order elsewhere can reach that far, with the same range
rule as Market Orders. The characters' own orders never compete. If one of them
already comes first, `ownOrderLeads` is true and there is no suggestion. There
is none either without a competing order, or when the market is a whole region.

## The window

The list is a tool window (`shopping-list`), opened from the rail, ⌘K or a
"View list" link. It stores only what is expanded. The data is read again on
open, after every change, and when the app regains focus; nothing polls.

`shoppingListChanged()` tells everything that shows the list to read it again,
so a page's add button and the open window stay in step.

- **Copy for Multibuy** copies `Name<TAB>quantity` for each item with something
  left to buy. **Send to shipping calculator** sends the same items.
- An opened item shows the suggested price and the quantity to copy into a buy
  order, who needs it, its open orders, and its purchases. **Record in Finance**
  opens Transactions filtered to the item, from the oldest purchase counted.
- The footer shows `synced`. Characters in `ordersNotAllowed` are named in a
  hint with **Refresh permissions**.
- **Done** takes an entry off the list. An invention, fit or item entry stays
  until then, because the list can't tell that its materials were used up.
- Items added by hand have no row under "What it's for". Their quantity is
  changed on the item itself, under "Added by you".
- Switching Epics on or off saves the market shown along with it, so from then
  on the list no longer follows a change of the workspace's default market.

## Where things are added

| Place | Adds |
|---|---|
| Build toolbar | The root Build, after saving unsaved edits |
| Invention option details | The option at its 90% attempts |
| Fit header | One ship of the saved fit; hidden while editing |
| Type Info header | One unit; published items only |

`AddToShoppingList` confirms in place and never opens the window by itself. The
Build button also shows when the Build is already listed. It asks
`GET /api/shopping-list/builds`, which doesn't work out what the Builds need.
Runway only opens the list, since open Epics are already on it.
