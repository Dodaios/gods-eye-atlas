import { readFile } from "node:fs/promises";
import type { Page } from "@playwright/test";
import { expect, Lab, mapReady, test } from "./lab";

test("the live feed pauses, keeps the reader's place and catches up @engines", async ({ page, lab }) => {
  await page.goto(`${lab.url}/#/feed`);
  const log = page.getByRole("log");
  await expect(log.getByRole("article").first()).toBeVisible();
  const newest = async () => log.getByRole("article").first().innerText();
  await page.getByRole("button", { name: "Pause" }).click();
  const before = await newest();
  const created = await fetch(`${lab.url}/api/v1/boards`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: '{"title":"Made elsewhere"}',
  });
  expect(created.ok).toBe(true);
  await expect(page.getByRole("button", { name: /\d+ new/ })).toBeVisible();
  expect(await newest()).toBe(before);
  await page.getByRole("button", { name: /\d+ new/ }).click();
  await expect.poll(newest).toContain("Made elsewhere");
  await page.getByText("System", { exact: true }).click();
  await page.getByText("All", { exact: true }).click();
  await expect(log.getByRole("article").first()).toBeVisible();
});

test("an official forecast and an own one are shown apart, with tested accuracy", async ({ page, lab }) => {
  await page.goto(`${lab.url}/#/forecasts`);
  await page.getByPlaceholder("Find a series").or(page.getByLabel("Find a series")).first().fill("Kaub");
  await page.getByRole("complementary").getByText("Kaub").click();
  await expect(page.getByRole("heading", { name: "Official forecast" })).toBeVisible();
  await expect(page.getByRole("heading", { name: "Own statistical forecast" })).toBeVisible();
  await expect(page.getByRole("region", { name: "Accuracy by lead time" }).first()).toBeVisible();
  await page.getByRole("button", { name: "Table" }).first().click();
  await expect(page.getByRole("columnheader", { name: /Measured/ })).toBeVisible();
});

const parks = {
  type: "FeatureCollection",
  features: [
    { type: "Feature", geometry: { type: "Point", coordinates: [8.4, 50.4] }, properties: { name: "North Park", area_ha: 12 } },
    { type: "Feature", geometry: { type: "Point", coordinates: [8.7, 50.1] }, properties: { name: "South Park", area_ha: 7 } },
  ],
};

test("a file is described, approved, shown and removed without a trace", async ({ page, lab }) => {
  page.on("dialog", (d) => d.accept());
  await page.goto(`${lab.url}/#/integrations`);
  await page.getByRole("button", { name: "File import" }).click();
  const dialog = page.getByRole("dialog");
  await dialog.locator('input[type="file"]').setInputFiles({
    name: "parks.geojson",
    mimeType: "application/geo+json",
    buffer: Buffer.from(JSON.stringify(parks)),
  });
  await expect(dialog.getByText("2 entries understood, 0 left out")).toBeVisible();
  await dialog.getByRole("button", { name: "Save as draft" }).click();
  const row = page.locator(".integration").filter({ hasText: "parks" });
  // Nothing of a draft is stored yet.
  expect(await stored(lab)).toBe(0);
  await row.getByRole("button", { name: "Review and approve" }).click();
  await page.getByRole("dialog").getByRole("button", { name: "Approve" }).click();
  await expect(page.getByText("2 entries taken over, 0 left out")).toBeVisible();
  expect(await stored(lab)).toBe(2);

  await page.goto(`${lab.url}/#/map`);
  await mapReady(page);
  await expect(page.getByRole("complementary", { name: "In view" }).getByText("North Park")).toBeVisible();

  await page.goto(`${lab.url}/#/integrations`);
  await row.getByRole("button", { name: "Delete parks" }).click();
  await expect(row).toHaveCount(0);
  await expect.poll(() => stored(lab)).toBe(0);
});
const stored = async (lab: Lab) => {
  const response = await fetch(`${lab.url}/api/v1/records?source_ids=file-parks`);
  return response.ok ? ((await response.json()) as { items: unknown[] }).items.length : 0;
};

test("a dataset of a catalogue is connected without the column that must stay private", async ({ page, lab }) => {
  await page.goto(`${lab.url}/#/integrations`);
  await page.getByRole("button", { name: "Data catalogue" }).click();
  const dialog = page.getByRole("dialog");
  await dialog.getByLabel("Address of the portal").fill(`${lab.providers}/catalog`);
  await dialog.getByLabel("Search for").fill("road");
  await dialog.getByRole("button", { name: "Search", exact: true }).click();
  await expect(dialog.getByText("2 datasets, the first 2 are shown")).toBeVisible();
  const old = dialog.getByRole("listitem").filter({ hasText: "Old road plans" });
  await expect(old).toContainText("No licence stated");
  await expect(old.getByRole("button")).toHaveCount(0);
  await dialog.getByRole("button", { name: "Use Works (CSV)" }).click();

  const code = page.getByRole("dialog").getByLabel("Description (JSON)");
  const manifest = JSON.parse(await code.inputValue());
  expect(manifest.license).toMatchObject({ name: "CC BY 4.0", attribution: "City of Lab" });
  expect(manifest.policy).toMatchObject({ classification: "private", public_web: false });
  // The operator decides what is kept: the contact is nobody's business.
  delete manifest.mapping.attributes.contact;
  await code.fill(JSON.stringify(manifest, null, 2));
  await page.getByRole("dialog").getByRole("button", { name: "Preview" }).click();
  await expect(page.getByText("2 entries understood, 0 left out")).toBeVisible();
  await page.getByRole("dialog").getByRole("button", { name: "Save as draft" }).click();
  const row = page.locator(".integration").filter({ hasText: "Road works" });
  await row.getByRole("button", { name: "Review and approve" }).click();
  await page.getByRole("dialog").getByRole("button", { name: "Approve" }).click();
  await expect(row.getByText("Active", { exact: true })).toBeVisible();
  await fetch(`${lab.url}/api/v1/sources/${manifest.id}/refresh`, { method: "POST" });

  await page.goto(`${lab.url}/#/map`);
  await mapReady(page);
  // The list shows the newest entries first, and other layers have many that are newer.
  for (const layer of ["Water levels", "Earthquakes", "UV index"])
    await page.getByRole("switch", { name: layer, exact: true }).click();
  await page.getByRole("complementary", { name: "In view" }).getByText("Bridge closed").click();
  await expect(page.getByRole("heading", { name: "Bridge closed" })).toBeVisible();
  await expect(page.getByText("office@example.org")).toHaveCount(0);
  const kept = await (await fetch(`${lab.url}/api/v1/records?source_ids=${manifest.id}`)).text();
  expect(kept).toContain("Bridge closed");
  expect(kept).not.toContain("office@example.org");
});

test("limits for background work are explained and kept", async ({ page, lab, watch }) => {
  // One of the values below is refused on purpose.
  watch.allow(/400 .*\/settings\/load/);
  const total = (await (await fetch(`${lab.url}/api/v1/load`)).json()).now.total_memory_mb as number;
  await page.goto(`${lab.url}/#/settings`);
  const memory = page.getByLabel("Wait below this much free memory (MB)");
  const save = page.locator("form").filter({ has: memory }).getByRole("button", { name: "Save" });
  await memory.fill(String(total + 1000));
  await save.click();
  await expect(page.getByText(`this computer has only ${total} MB of memory`)).toBeVisible();
  // More than can be free, so missions have to wait from now on.
  await memory.fill(String(total - 1));
  await save.click();
  await page.goto(`${lab.url}/#/agents/missions`);
  await expect(page.getByText("so missions wait", { exact: false })).toBeVisible();
  await fetch(`${lab.url}/api/v1/settings/load`, {
    method: "PUT",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ min_free_memory_mb: 0, max_cpu_percent: 100 }),
  });
  await page.reload();
  await expect(page.getByText("so missions wait", { exact: false })).toHaveCount(0);
});

test("a key works within its rights only, and not a moment longer", async ({ page, lab }) => {
  page.on("dialog", (d) => d.accept());
  await page.goto(`${lab.url}/#/settings`);
  await page.getByText("API keys", { exact: true }).click();
  await page.getByRole("button", { name: "New key" }).click();
  const dialog = page.getByRole("dialog");
  await dialog.getByRole("textbox").first().fill("Test script");
  // Without a source the key could read nothing.
  await expect(dialog.getByRole("button", { name: "Create key" })).toBeDisabled();
  await dialog.getByText("USGS Earthquakes").click();
  await dialog.getByRole("button", { name: "Create key" }).click();
  await expect(dialog.getByText("Copy it now.", { exact: false })).toBeVisible();
  const secret = await dialog
    .locator("code, pre, input")
    .first()
    .evaluate((e) => (e as HTMLInputElement).value ?? e.textContent ?? "");
  const status = async (path: string) =>
    (await fetch(`${lab.url}/api/v1${path}`, { headers: { authorization: `Bearer ${secret}` } })).status;
  expect([await status("/records?limit=1"), await status("/boards"), await status("/keys")]).toEqual([200, 403, 403]);
  await page.keyboard.press("Escape");
  await expect(page.getByText(secret)).toHaveCount(0);
  await page.getByRole("button", { name: "Revoke" }).first().click();
  await expect(page.getByText("Revoked", { exact: true })).toBeVisible();
  expect(await status("/records?limit=1")).toBe(401);
});

async function mission(page: Page, lab: Lab) {
  await page.goto(`${lab.url}/#/agents`);
  await page.getByText("Missions", { exact: true }).click();
  await page.getByRole("button", { name: "New mission" }).first().click();
  const dialog = page.getByRole("dialog");
  await dialog.getByRole("textbox", { name: "Title" }).fill("Low water on the Rhine");
  await dialog.getByRole("textbox", { name: "What should it watch?" }).fill("How does the level at Kaub develop?");
  await dialog.getByRole("combobox", { name: "Time series to forecast" }).selectOption({ label: "Kaub, Water level" });
  await dialog.getByRole("button", { name: "Start mission" }).click();
}

test("a mission works by itself, survives a restart, and stays cancelled", async ({ page, watch }) => {
  watch.allow(/ERR_|Failed to load/);
  page.on("dialog", (d) => d.accept());
  const lab = await Lab.start();
  try {
    await mission(page, lab);
    await expect(page.getByText("recalculated and confirmed").first()).toBeVisible({ timeout: 30_000 });
    await page.getByRole("button", { name: "Pause" }).click();
    await expect(page.getByText("Paused", { exact: true }).first()).toBeVisible();
    await lab.restart();
    const state = async () => ((await (await fetch(`${lab.url}/api/v1/missions`)).json()) as { state: string }[])[0]?.state;
    expect(await state()).toBe("PAUSED");
    await page.goto(`${lab.url}/#/agents`);
    await page.reload();
    await page.getByText("Missions", { exact: true }).click();
    await page.getByText("Low water on the Rhine").first().click();
    await page.getByRole("button", { name: "Resume" }).click();
    await expect.poll(state).toMatch(/WAITING|RUNNING|QUEUED/);
    await page.getByRole("button", { name: "Cancel mission" }).click();
    await expect.poll(state).toBe("CANCELLED");
    await lab.restart();
    await page.waitForTimeout(1500);
    expect(await state()).toBe("CANCELLED");
  } finally {
    await lab.stop();
  }
});

test("a board leaves the program as a report with its sources", async ({ page, lab }) => {
  await page.goto(`${lab.url}/#/board`);
  await page.getByRole("button", { name: "New board" }).click();
  await page.getByRole("dialog").getByRole("textbox").first().fill("Report me");
  await page.getByRole("dialog").getByRole("button", { name: "Create" }).click();
  await page.getByRole("button", { name: "Add", exact: true }).click();
  await page.getByRole("button", { name: "Question", exact: true }).click();
  await page.getByRole("textbox", { name: "Title" }).fill("Is this exported?");
  await page.getByRole("textbox", { name: "Title" }).blur();
  await expect(page.getByText("Saving …")).toHaveCount(0);
  await page.getByRole("button", { name: "Export" }).click();
  const [download] = await Promise.all([page.waitForEvent("download"), page.getByText("Report (Markdown)").click()]);
  const text = await readFile(await download.path(), "utf8");
  expect(text).toContain("# Report me");
  expect(text).toContain("Is this exported?");
});
