# Demo workspace and screenshots

Two scripts fill a workspace with fictional industry data and take the README screenshots, with no
EVE account involved:

- `seed.mjs` logs in through the dev-only login, connects the ESI fixture character, and creates
  facilities, Build plans, inventory, Epics with Board tickets, a fit, a planetary plan and calendar
  entries, all through the API.
- `capture.mjs` opens the pages in Playwright and writes PNGs to `docs/images/screenshots/`.

The character, structures, stock and tickets are made up. EVE's static data and public market
prices are real, and the worker fetches the prices from public ESI, which needs no sign-in.

## Running it

Use a database of its own, never one that holds real account data: the API below runs with the
dev login enabled. `.env` needs a `TOKEN_ENCRYPTION_KEY` and any non-empty `EVE_SSO_CLIENT_ID`.

```bash
make db-up
docker compose exec -T db psql -U iskworks -d postgres -c "create database iskworks_demo"
export DATABASE_URL=postgres://iskworks:iskworks@127.0.0.1:5432/iskworks_demo
export ISKWORKS_ESI_MOCK=1 ISKWORKS_ENVIRONMENT_LABEL=
export ISKWORKS_API_ADDR=127.0.0.1:8094 WEB_APP_URL=http://127.0.0.1:5184

make -e sde-import SDE_PATH=/path/to/eve-online-static-data-<version>-jsonl.zip
make fitting-data
```

Then, each in its own terminal with the same exports:

```bash
make -e worker        # first: wait for its adjusted-price refresh to finish
make -e api-dev       # then the API
VITE_API_BASE_URL=http://127.0.0.1:8094 npm --prefix web/iskworks-web run dev -- --port 5184 --strictPort --host 127.0.0.1
```

Start the worker before the API. In fixture mode an API that finds no adjusted prices in the
database caches the fixture's four for an hour, and Build costs then stay incomplete.

```bash
cd web/iskworks-web
node demo/seed.mjs       # about two minutes on a fresh database
node demo/capture.mjs    # every shot, or name some: node demo/capture.mjs board fitting
```

`seed.mjs` skips what already exists, so it is safe to run again. To start over, drop the
database. `DEMO_API_URL` and `DEMO_WEB_URL` point the scripts at other ports.

## Notes

- The fixture character's id is arbitrary and could belong to a real capsuleer, so `capture.mjs`
  never fetches its portrait and shows the mascot in its place.
- Screenshots show whatever Jita prices were at the time, so numbers change between runs.
