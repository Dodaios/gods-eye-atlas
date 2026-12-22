import { clickAt, expect, type Lab, lookAt, mapReady, onMap, record, test } from "./lab";

const layers = (page: import("@playwright/test").Page) => page.getByRole("complementary", { name: "Layers" });
const panel = (page: import("@playwright/test").Page) => page.getByRole("complementary", { name: "In view" });

const layerRow = (page: import("@playwright/test").Page, name: string) =>
  layers(page).locator(".layer-group li").filter({ hasText: name });
/** Close enough for everything that airports report. */
const NORWAY: [number, number] = [10.5, 60.5];

test("the first screen is the world map with data, without an account @engines", async ({ page, lab }) => {
  await page.goto(lab.url);
  await mapReady(page);
  await expect(page.getByRole("link", { name: "World map" })).toHaveAttribute("aria-current", "page");
  await expect(layers(page).getByText("Water levels", { exact: true })).toBeVisible();
  // Invented data never looks like a live source.
  await expect(layers(page).getByText("Simulated").first()).toBeVisible();
  await expect(page.getByText("Live", { exact: true })).toHaveCount(0);
  await expect(layerRow(page, "Earthquakes")).toContainText(/\d+ entries/);
  await expect(panel(page).getByText(/^M \d/).first()).toBeVisible();
  // The canvas really shows something: many different colours.
  const picture = await page.locator(".map-canvas").screenshot();
  expect(picture.length).toBeGreaterThan(60_000);
});

test("an earthquake is chosen on the map and tells where it comes from @engines", async ({ page, lab }) => {
  const quake = await record(lab, "earthquake", "Zone Example A");
  await page.goto(lab.url);
  await mapReady(page);
  await clickAt(page, quake.geometry.coordinates);
  const p = panel(page);
  // Others may lie at the same place; then a list is shown first.
  const entry = p.getByRole("button", { name: /Zone Example A/ });
  await expect(p.getByText("Zone Example A").first()).toBeVisible();
  if (await entry.count()) await entry.click();
  await expect(p.getByRole("heading", { name: /Zone Example A/ })).toBeVisible();
  await expect(p.getByText("35", { exact: true })).toBeVisible();
  await expect(p.getByText("USGS Earthquakes, U.S. Geological Survey")).toBeVisible();
  await expect(p.getByText("Known here since")).toBeVisible();
});

test("a place is found offline and the map goes there", async ({ page, lab }) => {
  await page.goto(lab.url);
  await mapReady(page);
  await page.getByPlaceholder("Find a place").fill("Reykjav");
  await page.getByText("Reykjavík").first().click();
  await expect.poll(() => onMap<number>(page, "zoom")).toBeGreaterThan(5);
  const [lon, lat] = await onMap<[number, number]>(page, "center");
  expect(Math.hypot(lon + 21.9, lat - 64.1)).toBeLessThan(1);
});

test("filters, layers and time change what is listed", async ({ page, lab }) => {
  await page.goto(lab.url);
  await mapReady(page);
  // From afar only strong earthquakes are shown, from here on all of them.
  await lookAt(page, [142, 38], 6);
  const count = async () => Number(/(\d+) entr/.exec((await layerRow(page, "Earthquakes").innerText()) ?? "")?.[1]);
  await expect.poll(count).toBeGreaterThan(50);
  const all = await count();
  await layers(page).getByRole("combobox", { name: "Magnitude from" }).selectOption("4.5");
  await expect.poll(count).toBeLessThan(all / 3);
  const week = await count();
  await page.getByText("30 days", { exact: true }).click();
  // While the layer loads there is no number, so only the comparison is waited for.
  await expect.poll(count).toBeGreaterThanOrEqual(week);
  await layers(page).getByRole("switch", { name: "Earthquakes" }).click();
  await expect(layers(page).getByRole("switch", { name: "Earthquakes" })).toHaveAttribute("aria-checked", "false");
  await expect(panel(page).getByText(/^M \d/)).toHaveCount(0);

  // Back in time: what was not stored yet is called by its name.
  await page.getByRole("slider", { name: "Moment shown" }).focus();
  for (let i = 0; i < 8; i++) await page.keyboard.press("PageDown");
  await expect(
    page.getByText(/In order of events\. Earlier versions were not recorded|As it was known at this time/),
  ).toBeVisible();
  await page.getByRole("button", { name: "Back to now" }).click();
  await expect(page.getByText(/In order of events/)).toHaveCount(0);
});

test("playback moves the moment shown and stops on request", async ({ page, lab }) => {
  await page.goto(lab.url);
  await mapReady(page);
  const moment = page.getByRole("slider", { name: "Moment shown" });
  await page.getByRole("button", { name: "Play", exact: true }).click();
  const first = await moment.getAttribute("aria-valuetext");
  await expect.poll(() => moment.getAttribute("aria-valuetext"), { timeout: 15_000 }).not.toBe(first);
  await page.getByRole("button", { name: "Pause", exact: true }).click();
  const stopped = await moment.getAttribute("aria-valuetext");
  await page.waitForTimeout(1500);
  expect(await moment.getAttribute("aria-valuetext")).toBe(stopped);
});

test("the globe and the weather field can be switched on", async ({ page, lab }) => {
  await page.goto(lab.url);
  await mapReady(page);
  await layers(page).getByText("Precipitation", { exact: true }).click();
  await layers(page).getByRole("switch", { name: "Isobars" }).click();
  await layers(page).getByRole("switch", { name: "Wind arrows" }).click();
  await page.getByRole("button", { name: "Globe", exact: true }).click();
  await expect(page.getByRole("button", { name: "Flat map" })).toBeVisible();
  await mapReady(page);
  await page.getByRole("button", { name: "Flat map" }).click();
  await expect(layers(page).getByText(/Calculated values of a weather model/)).toBeVisible();
});

test("German is chosen once and kept", async ({ page, lab }) => {
  await page.goto(lab.url);
  await page.getByText("DE", { exact: true }).click();
  await expect(page.getByRole("link", { name: "Weltkarte" })).toBeVisible();
  await page.reload();
  await expect(page.getByRole("link", { name: "Forschungstafel" })).toBeVisible();
  await expect(page.locator("html")).toHaveAttribute("lang", "de");
});

const refresh = async (page: import("@playwright/test").Page, name: string) => {
  await page.getByRole("button", { name: `Refresh ${name} now` }).click();
};
const earthquakes = async (lab: Lab) =>
  ((await (await fetch(`${lab.url}/api/v1/records?kinds=earthquake&limit=1000`)).json()) as { items: unknown[] }).items.length;

for (const fault of ["down", "malformed"] as const)
  test(`a provider that is ${fault} loses nothing and recovers`, async ({ page, lab, watch }) => {
    watch.allow(/50[0-9]/);
    const before = await earthquakes(lab);
    await page.goto(`${lab.url}/#/sources`);
    await lab.fault("usgs", fault);
    try {
      await refresh(page, "USGS Earthquakes");
      const row = page.getByRole("listitem").filter({ hasText: "USGS Earthquakes" });
      // The provider was really asked, and its answer was not used.
      await expect(row.getByRole("alert")).toBeVisible();
      await expect(row.getByRole("alert")).not.toContainText("pause");
      expect(await earthquakes(lab)).toBe(before);
      await page.goto(`${lab.url}/#/map`);
      await mapReady(page);
      await expect(layerRow(page, "Earthquakes")).toContainText(/\d+ entries/);
      await lookAt(page, NORWAY, 5);
      // Other sources are not affected.
      await expect(panel(page).getByText("Oslo Gardermoen (OSL)")).toBeVisible();
    } finally {
      await lab.fault("usgs", "none");
    }
    await page.goto(`${lab.url}/#/sources`);
    await refresh(page, "USGS Earthquakes");
    await expect(page.getByRole("status").filter({ hasText: /unchanged|nothing new/ })).toBeVisible();
  });

test("an airport shows the weather there and names no cause", async ({ page, lab }) => {
  await page.goto(lab.url);
  await mapReady(page);
  await lookAt(page, NORWAY, 5);
  await panel(page).getByText("Oslo Gardermoen (OSL)").click();
  const beside = panel(page)
    .locator("section")
    .filter({ has: page.getByRole("heading", { name: "Weather at the airport" }) });
  await expect(beside).toContainText("15 minutes late or more");
  await expect(beside).toContainText("What is usual is known after one day");
  await expect(beside).toContainText("does not make one the reason for the other");
  await expect(beside).toContainText("m/s");
});
