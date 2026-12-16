# Invention

Invention turns a run of a Tech I blueprint copy, some datacores and an
optional decryptor into a chance at a limited-run Tech II blueprint copy.
This page covers the SDE data, the rules in `iskworks_core::invention` and
the quote API, and the page built on them.

## SDE data

### Sources

| SDE file | Table | Kept |
|---|---|---|
| `blueprints.jsonl`, `activities.invention` | `sde_blueprint_activities` (`activity = 'invention'`) | One row per source blueprint, with the job time. |
| | `sde_blueprint_activity_materials` | What one attempt consumes (the datacores). |
| | `sde_blueprint_activity_products` | Each blueprint the source can yield: `quantity` is the runs on the invented copy, `probability` the base chance. |
| | `sde_blueprint_activity_skills` | The skills the job lists, with their level. |
| `blueprints.jsonl`, `activities.copying` | `sde_blueprint_activities` (`activity = 'copying'`) | Copy time of every blueprint that has one. |
| `typeDogma.jsonl` | `sde_decryptors` | The chance multiplier (attribute 1112) and the ME, TE and run modifiers (1113, 1114, 1124) of each decryptor. |

These are the activity tables every recipe lives in (see
[type-info.md](type-info.md)); invention has no tables of its own.

### What is kept and what is not

- **Blueprints only.** A source must be a type in the Blueprint category,
  and the lookups below take published sources only. Ancient relics (Tech III) carry an `invention` activity in the
  same shape and are left out.
- **A product needs a chance.** A product without a `probability` in
  `(0, 1]`, or whose blueprint type is unknown, is dropped. A source left
  with no product is dropped.
- **Products keep SDE order.** A source can yield more than one blueprint
  (Rifter Blueprint yields Jaguar and Wolf); the player picks one per job.
- **Only group 1304 (Generic Decryptor) counts.** Ten other published
  "Decryptors - …" groups carry the same four attributes with values the
  game does not use (multipliers up to 5.0), so the import filters on the
  group, not on the attributes.
- A missing decryptor attribute means no change: a multiplier of 1 or a
  modifier of 0.

### Reads

`SdeReadRepository` has four lookups:

- `has_invention_data()`: false for an import made before this data was
  read.
- `invention_recipe(product_blueprint_type_id)`: the recipe that yields a
  given invented blueprint, with every output of its source. A few outputs
  have two or three sources with identical recipes; the lowest source id is
  returned.
- `decryptors()`: by name.
- `search_inventable_products(query, limit)`: published items whose
  blueprint can be invented, matched on the item's name.

### Notes

- Re-importing the same archive redoes the import when the active import
  has no invention activity
  (`SdeDatasetRequirements::invention`). After deploying this, run
  `make sde-import` again.
- Size, SDE 3482594: 1,003 source blueprints, 1,056 products (931 Tech II,
  125 Structure Tech II), 2,006 material lines, 3,098 skill lines, 3,514
  copy times and 8 decryptors.

## Rules

`iskworks_core::invention` is pure. The formulas were checked against the
in-game industry window (Tristan Blueprint to Nemesis Blueprint, the
fixture in its tests) and against synced invention jobs.

```
chance        = base × (1 + encryption / 40 + Σ other skills / 30) × decryptor
copy          = ME 2 + modifier, TE 4 + modifier, runs base + modifier
job cost base = 0.02 × EIV of the output blueprint × runs
job fee       = base × (cost index + facility tax % + SCC % + alliance %)
attempt cost  = datacores + decryptor + job fee + one run of the T1 copy
cost per copy = attempt cost ÷ chance
cost per run  = cost per copy ÷ runs on the copy
unit cost     = (manufacturing cost per run + cost per run) ÷ output per run
```

- **Skills.** The encryption skill counts at 1/40 per level and every
  other skill the job lists at 1/30. That is usually two science skills.
  Capital module blueprints also list Capital Ship Construction, and it
  counts: synced jobs only match with it included.
- **Chance display.** The game truncates to one decimal (0.4375 reads
  43.7%). `chance_percent_truncated` does the same.
- **EIV** is `Σ base quantity × adjusted price` over the manufacturing
  materials of the blueprint being invented. For the copy fee it is that
  of the blueprint being copied.
- **Cost index.** Invention and copying use their own system cost index,
  not the manufacturing one (`latest_system_cost_index_for`).
- **Structure and rig bonuses.** The invention facility's bonuses
  multiply together. On the fee they reduce the system cost index line
  only; tax and surcharges are charged on the full job cost base. On the
  time they follow Advanced Industry (3% per level).

  ```
  index cost = job cost base × index × (1 − structure cost %) × Π (1 − rig cost %)
  time       = base × (1 − 0.03 × Advanced Industry) × (1 − structure time %) × Π (1 − rig time %)
  ```

  The structure part is the job cost and time reduction of a
  manufacturing profile: an engineering complex's role bonus covers
  invention and copying as well as manufacturing (the same dogma
  attributes, 2601 and 2602). A reaction profile contributes none,
  because a refinery has no science bonus. The rig part is each fitted
  rig's invention bonus (copying bonus for the copy fee), captured on the
  profile for its security class; see
  [facilities](industry-facilities-and-structure-modifiers.md).

  Fixture: a nullsec Raitaru (3% cost, 15% time) with Standup M-Set
  Invention Cost Optimization II (25.2%) and Invention Accelerator II
  (50.4%) charges 26,682 ISK where an unbonused facility charges 31,976,
  and at Advanced Industry 5 takes 06:21:39 instead of 15:05:15.
- **Not modelled.** Outpost conversion rigs ("Upwell … Outpost Rig"),
  which carry their science bonuses in attributes of their own, and the
  copy job's time.
- **Manufacturing cost per run** is a share of one job over all the
  copy's runs at the copy's ME, because material rounding depends on the
  run count. Inputs are priced at the best sell order in the workspace's
  market scope. It is a one-level estimate: sub-components are bought.
- **Attempts.** `expected = ceil(copies ÷ chance)`; the confident figure
  is the fewest attempts that yield the copies with 90% probability.
- **Missing data.** A missing price, cost index or EIV makes a figure
  `null` and the option incomplete. Nothing is replaced with zero, and an
  incomplete option is never marked best.

## API

- `GET /api/invention/products?query=`: items whose blueprint can be
  invented.
- `POST /api/invention/quote`: one option for "no decryptor" and one per
  decryptor. A read; `POST` only for its body.

```json
{ "productTypeId": 11377, "characterId": "…", "skillOverrides": { "23121": 5 },
  "inventionFacilityId": "…", "manufacturingFacilityId": "…", "targetRuns": 100 }
```

- Without a character every skill is taken as level 4.
- The invention facility is any facility profile. Its solar system, tax
  and surcharges are used, and its structure and rig bonuses as described
  above; its manual cost index describes manufacturing and is not.
  Without one the fee is unknown and the time has no facility bonus.
- Without a manufacturing facility the unit cost has materials only
  (`manufacturingInstallationIncluded: false`).
- Both responses carry `inventionDataAvailable`; false means the SDE must
  be imported again.
- The quote registers the facility's solar system for cost indices and
  the priced types for market coverage, so data missing on the first
  request is there on a later one.

## Tickets

An option of a quote can become a Board ticket of kind `invention`.

- `POST /api/invention/tickets` takes `{ quote, decryptorTypeId?,
  attempts, notes?, assigneeCharacterId? }`, where `quote` is the body of
  a quote request. The server runs the quote again and freezes the option
  for that decryptor (none when the id is absent) as the ticket's
  `inventionSnapshot`. A client sends inputs, never figures. Attempts are
  1 to 10,000. An unknown decryptor or a product that cannot be invented
  is 404.
- The ticket's `typeId` is the **invented blueprint**, its `quantity` the
  attempts, its `estimatedUnitCost` one attempt and
  `estimatedLineTotal` all of them. It has no Build and no execution
  snapshot, and is standalone: the database refuses an Epic, a parent
  ticket or an operation on it. It cannot be combined.
- **Jobs.** An In Progress, assigned Invention ticket links its
  assignee's invention jobs by the same rules as production tickets
  (`plan_ticket_job_sync`): ESI reports the invented blueprint as an
  invention job's product and the attempts as its runs. Manual link and
  unlink work the same way. Two open tickets for one blueprint with
  different decryptors cannot be told apart from the job record; the
  oldest ticket claims first.
- **Outcome.** `GET /api/tickets/job-progress` adds `successfulRuns` to a
  linked job once the Jobs history (`character_industry_jobs`) has it,
  which is after ESI reports the job finished.
- **Recording.** `POST /api/tickets/:id/record-invention` takes
  `{ idempotencyKey, attempts, succeeded, decryptorTypeId?, jobFees,
  otherCost?, note? }`; `/preview` takes the same body and records
  nothing. The server works out what was consumed: the snapshot's
  datacores times the attempts, plus one decryptor per attempt. The
  decryptor is the one actually used, which may differ from the planned
  one; the copy's ME, TE and runs follow it. Inputs leave inventory at
  their weighted average, from free stock only. The batch cost is
  `consumed inputs + jobFees + otherCost` (`otherCost` is for what
  inventory does not hold, such as the Tech I copy runs).
- **Copies are not inventory.** Recording posts no output. Each
  successful attempt gets a row in `blueprint_copy_costs` with an equal
  share of the batch cost. With no success the cost is written off: it
  stays on the recording (`invention.writtenOffCost`) and nothing carries
  it. A recording can cover part of the ticket's attempts; the ticket's
  recording summary counts attempts. Reverting a recording gives the
  inputs back and deletes its cost rows.
- **Which copy.** ESI does not say which items a job produced, so a cost
  starts pending and is attached to a synced blueprint copy that fits
  (`plan_copy_cost_attribution`): same owner, type, ME and TE, first seen
  after the ticket was created, runs left no more than the copy started
  with, and no cost yet. A full copy is preferred to a used one, then the
  assignee's, then the lowest item id. Identical copies are
  interchangeable, so which one takes which cost does not matter.
  Attaching runs after a recording and before the Board's tickets and the
  Blueprints library are read; nothing runs in the blueprints sync. A
  copy used up before it was ever synced never gets its cost.
- **Where the cost shows.** A Blueprints library row
  (`GET /api/industry/blueprints`) carries `cost` for such a copy:
  `originalCost`, `originalRuns`, `costPerRun`, `remainingValue`
  (cost per run times the runs left) and the ticket. A recording lists
  `invention.copiesAttached`. Build plans do not use the cost yet.
- **On the web.** The Board shows an Invention ticket's attempts,
  decryptor and copy on its card, with the copies its finished jobs
  yielded; its inspector shows the frozen plan, each job's outcome and
  each recording's copies and cost. **Record invention** starts from the
  finished jobs not yet recorded (attempts, copies, fees shared per
  attempt), lists the decryptors from a quote of the product and previews
  before recording. Blueprints shows the cost left on an invented copy in
  a Cost column and its inspector.

## Page

**Invention** (`/invention`, `features/industry/invention/`) is a
calculator with one action: an option's details end in **Create ticket**,
which sends the page's quote inputs, the option's decryptor, the attempts
(the 90% figure by default) and an assignee (the page's character by
default) to `POST /api/invention/tickets`, then links the new ticket on
the Board. An option without a price can't become a ticket.

- Inputs live in the URL (`product`, `char`, `skills`, `inv`, `mfg`, `runs`,
  `option`), so a comparison can be bookmarked. A picker left alone takes a
  default: the character chosen last on this page (else the first), and
  for the facilities the workspace's facility defaults
  (`GET /api/industry/facility-defaults/for-product`): the invention
  default, and the manufacturing default a new Build of the product would
  get. With no default set, both start on the first manufacturing
  facility. A facility picked here stays in the URL and wins over the
  default. "None" is a choice of its own.
- Each skill the job lists has a level stepper. Changing one re-quotes with
  an override and marks the skill; Reset drops every override.
- The table has one row per option, sorted by unit cost with unpriced rows
  last. Chances are truncated to one decimal like the game's.
- Selecting a row opens its details: the attempt cost line by line (the job
  fee opens into its own lines), the outcome, and the attempts and shopping
  list for the target runs. "Copy shopping list" copies the market items as
  `name quantity` lines, which EVE's multibuy accepts.
