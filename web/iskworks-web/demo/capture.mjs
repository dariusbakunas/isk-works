// Takes the README screenshots from the seeded demo workspace.
// Run after demo/seed.mjs (see demo/README.md): node demo/capture.mjs [name…]

import { mkdir, readFile } from "node:fs/promises";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "@playwright/test";
import { API_URL, DEMO_LOGIN, WEB_URL, login } from "./client.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const OUT_DIR = resolve(here, process.env.DEMO_OUT_DIR ?? "../../../docs/images/screenshots");
const VIEWPORT = { width: 1440, height: 900 };

const api = await login();
const builds = await api.get("/api/builds");
const buildId = (name) => builds.find((build) => build.name === name).id;
const [fit] = await api.get("/api/fittings");
const [piPlan] = await api.get("/api/planetary/plans");

/** `prepare` runs after the page settles, before the shot; `target` narrows
 * the shot to one element. */
const SHOTS = [
  { name: "overview", path: "/" },
  { name: "build-worksheet", path: `/builds/${buildId("Ishtar")}` },
  {
    // Seen through its Epic: what it reserved from stock, what is still short.
    name: "build-plan",
    path: `/builds/${buildId("Ishtar")}?view=plan`,
    prepare: (page) => page.getByLabel("Epic").selectOption({ index: 1 }),
  },
  {
    name: "build-graph",
    path: `/builds/${buildId("Ishtar")}?view=graph`,
    target: (page) => page.locator(".react-flow"),
    prepare: async (page) => {
      await page.getByText("Loading graph").waitFor({ state: "hidden" });
      await page.getByRole("button", { name: "Expand dependencies for Photon Microprocessor" }).click();
      await page.getByRole("button", { name: "Fit graph" }).click();
    },
  },
  { name: "board", path: "/board" },
  { name: "fitting", path: `/fittings/${fit.id}` },
  { name: "planetary-plan", path: `/planetary/plans/${piPlan.id}` },
  {
    name: "market",
    path: "/market",
    prepare: async (page) => {
      await page.getByPlaceholder("Search items...").fill("Ishtar");
      await page.getByText("Ishtar", { exact: true }).first().click();
    },
  },
];

const only = process.argv.slice(2);
const shots = only.length > 0 ? SHOTS.filter((shot) => only.includes(shot.name)) : SHOTS;

await mkdir(OUT_DIR, { recursive: true });
const browser = await chromium.launch();
const context = await browser.newContext({ viewport: VIEWPORT, deviceScaleFactor: 2, colorScheme: "dark" });

// The session cookie, for both the page and its API calls.
await context.request.post(`${API_URL}/api/auth/dev/login`, { data: DEMO_LOGIN, headers: { origin: WEB_URL } });

// The fixture character's id is arbitrary and may belong to a real capsuleer,
// so its portrait is never fetched: the mascot stands in.
const mascot = await readFile(resolve(here, "../src/assets/mascot.png"));
await context.route("https://images.evetech.net/characters/**", (route) =>
  route.fulfill({ contentType: "image/png", body: mascot }),
);

const page = await context.newPage();
for (const shot of shots) {
  await page.goto(`${WEB_URL}${shot.path}`, { waitUntil: "networkidle" });
  await shot.prepare?.(page);
  await page.waitForLoadState("networkidle");
  await page.evaluate(() => document.fonts.ready);
  await page.waitForTimeout(500);
  await (shot.target?.(page) ?? page).screenshot({ path: resolve(OUT_DIR, `${shot.name}.png`) });
  console.log("•", shot.name);
}
await browser.close();
