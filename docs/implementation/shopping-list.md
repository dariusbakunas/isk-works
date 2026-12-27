# Shopping list

One list per workspace of what is left to buy. It works like a cart: adding a
Build, open Epic, invention or fit works out what it is missing at that moment,
and those quantities stay until the user changes them. Later changes to stock,
the Build or the Epic don't touch the list.

- Calculations and the storage port: `crates/iskworks-core/src/shopping_list.rs`,
  with purchases and the buy price in `shopping_list/tracking.rs`
- Service: `crates/iskworks-app/src/shopping_list.rs`, with the items in
  `shopping_list/items.rs`
- Storage: `crates/iskworks-storage/src/shopping_list.rs`, tables
  `shopping_lists`, `shopping_list_entries` and `shopping_list_lines`
- Routes: `apps/iskworks-api/src/routes/shopping_list.rs`
- Window: `web/iskworks-web/src/features/shopping-list/`
- Add buttons: `web/iskworks-web/src/components/shopping-list/`

## Entries

| Kind | Added as | Quantity | Adding it again |
|---|---|---|---|
| `build` | what its saved plan is missing | times added | adds what one more is missing |
| `invention` | the request's lines × attempts, less stock | attempts | a second entry |
| `fit` | the saved fit's needs × ships, less stock | ships | adds more ships |
| `epic` | what it still needs, less its reservations and stock | 1 | adds only what is newly missing |
| `items` | the quantities given; one such entry per workspace | per line | adds to the line |

Only a plan's root Build can be added. One that can't be planned is refused with
the reason. A fit's needs are its hull, modules, drones and cargo (`fit_needs`).
Loaded charges are left out, because a fit doesn't say how many it takes.

There is only one of an Epic, so adding it twice must not double it
(`epic_missing`). An Epic whose Build has been on the list since before the
Epic was made is refused too: both would list the same materials.

An entry stays when its Build, fit or Epic is deleted.

## Stock is counted once

Every add looks at the stock nothing has a claim on yet (`shopping_pool`):

1. The owner's stock minus active reservations.
2. Minus what open Epics get from it, as in Runway, whether or not they are on
   the list. When an Epic is being added, its own share stays in.
3. Minus what the list already counts on (`shopping_claims`): each line's
   `from_stock`, and what was bought for it.

So of two Builds that need 100 each with 100 in stock, the second is 100 short.
A Build's `from_stock` includes components it would otherwise make, so lines
exist for types it doesn't have to buy (`quantity` 0).

Two kinds have no claims on the list. Loose items are bought on top of stock.
Epics' claims are known without the list; the same goes for a Build that became
an Epic after it was added.

Claims last as long as the entry, so an entry whose work is done should be
removed. Otherwise the next add counts too little stock and lists too much.

## Buying

A line has a `quantity` and how much of it was ticked off (`bought`). Ticking an
item off covers all of it that is on the list at that moment, so adding more
later shows only the new units. The rest is `toBuy`.

Orders and purchases are shown next to an item, but never change it:

- **Orders:** open personal buy orders, at any location.
- **Purchases** (`unrecorded_purchases`): personal market buys since the item
  was put on the list that aren't in Inventory, because they were never recorded
  or the recording was reverted.

Corporation orders and purchases aren't shown. Orders sync every 20 minutes and
purchases every 30. `synced` gives the time of the character that synced longest
ago. `synced.ordersNotAllowed` names the characters that never granted access to
their orders.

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
- The checkbox ticks an item off; **Mark all bought** ticks off everything left.
- An opened item shows the suggested price and the quantity to copy into a buy
  order, what it is for, its open orders, and its purchases. The quantity can be
  changed for each thing it is for. **Record in Finance** opens Transactions
  filtered to the item, from the oldest purchase shown.
- **Remove** takes an entry off with everything it added.
- The footer shows `synced`. Characters in `ordersNotAllowed` are named in a
  hint with **Refresh permissions**.

## Where things are added

| Place | Adds |
|---|---|
| Build toolbar | The root Build, after saving unsaved edits; the Epic when one is selected |
| Runway's Epic cards | The Epic, when it is short |
| Invention option details | The option at its 90% attempts |
| Fit header | One ship of the saved fit; hidden while editing |
| Type Info header | One unit; published items only |

`AddToShoppingList` confirms in place and never opens the window by itself. Each
click adds once more. The Build button also shows how often the Build is on the
list, from `GET /api/shopping-list/builds`, which prices nothing.
