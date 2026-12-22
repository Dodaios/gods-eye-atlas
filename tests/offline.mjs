// Opens every page of a running installation and fails if the browser reports a problem or asks
// anybody else. `offline.sh` runs it where there is no network at all.
//
//   node offline.mjs http://127.0.0.1:8787 [folder for pictures]
import assert from "node:assert/strict";
import { chromium } from "@playwright/test";

const [url, pictures] = process.argv.slice(2);
const browser = await chromium.launch({ args: ["--use-angle=swiftshader", "--enable-unsafe-swiftshader"] });
const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
const problems = [];
page.on("pageerror", (e) => problems.push(`uncaught: ${e}`));
page.on("console", (m) => m.type() === "error" && problems.push(`console: ${m.text()}`));
page.on("request", (r) => new URL(r.url()).origin !== url && !/^(data|blob):/.test(r.url()) && problems.push(`asked ${r.url()}`));

await page.goto(url);
await page.waitForFunction(() => document.querySelector(".map-canvas")?.map?.areTilesLoaded(), null, { timeout: 60_000 });
await page.waitForTimeout(1000);
if (pictures) await page.screenshot({ path: `${pictures}/offline-map.png` });
assert.ok(await page.getByText("Offline", { exact: true }).first().isVisible(), "the page says that it is offline");

await page.getByPlaceholder("Find a place").fill("Oslo");
await page.getByRole("option", { name: /^Oslo/ }).first().click();
await page.waitForFunction(() => document.querySelector(".map-canvas").map.getZoom() > 5, null, { timeout: 20_000 });
for (const name of ["board", "feed", "forecasts", "graph", "agents", "sources", "integrations", "settings"]) {
  await page.goto(`${url}/#/${name}`);
  await page.locator("main").waitFor();
  await page.waitForTimeout(500);
  if (pictures && name === "sources") await page.screenshot({ path: `${pictures}/offline-sources.png` });
}
await browser.close();
assert.deepEqual(problems, []);
console.log("every page works, and the browser asked nobody else");
