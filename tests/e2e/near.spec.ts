import { expect, type Lab, lookAt, mapReady, test } from "./lab";

type Page = import("@playwright/test").Page;
const layers = (page: Page) => page.getByRole("complementary", { name: "Layers" });
const panel = (page: Page) => page.getByRole("complementary", { name: "In view" });
const row = (page: Page, name: string) => layers(page).locator(".layer-group li").filter({ hasText: name });
const KAUB: [number, number] = [7.76, 50.08];

test("the closer one looks, the more there is", async ({ page, lab }) => {
  await page.goto(lab.url);
  await mapReady(page);
  // The whole Earth: everything that flies, strong earthquakes, and nothing that would only be a blot.
  await expect(row(page, "Aircraft in the air")).toContainText("1500 entries");
  await expect(row(page, "Water levels")).toContainText("From Continent on");
  await expect(row(page, "River cameras")).toContainText("From Region on");
  await expect(panel(page).getByText("Kaub", { exact: false })).toHaveCount(0);

  const plan = layers(page).locator("details").filter({ hasText: "What you see: World" });
  await plan.locator("summary").click();
  await expect(plan.locator("li").filter({ hasText: /^Region/ })).toContainText("River cameras");
  await expect(plan.locator("li").filter({ hasText: /^Street/ })).toContainText("buildings and street names");
  await plan.getByRole("button", { name: "Continent" }).click();
  await expect(layers(page).getByText("What you see: Continent")).toBeVisible();

  await lookAt(page, KAUB, 9);
  await expect(layers(page).getByText("What you see: City")).toBeVisible();
  await expect(row(page, "Water levels")).toContainText(/\d+ entr/);
  await expect(panel(page).getByText("Ferry landing, Lab")).toBeVisible();
  await lookAt(page, KAUB, 7);
  // The coarse report about the whole Earth gives way to the exact one about this place.
  await expect(row(page, "Aircraft with flight numbers")).toContainText("13 entries");
  await expect(row(page, "Aircraft in the air")).toContainText("1499 entries");
});

test("aircraft have the number of their flight and nothing that leads to people @engines", async ({ page, lab }) => {
  await page.goto(lab.url);
  await mapReady(page);
  await lookAt(page, KAUB, 7);
  const near = panel(page).locator("section").filter({ hasText: "Aircraft with flight numbers" });
  await near.getByRole("button", { name: "Show more" }).click();
  await expect(near.getByText("LAB105")).toBeVisible();
  await expect(near.getByRole("button", { name: /^Aircraft\s/ })).toHaveCount(1);
  for (const hidden of ["LNPRIV", "SECRET1", "LN-LAB"]) await expect(page.getByText(hidden)).toHaveCount(0);
  await near.getByText("LAB105").click();
  await expect(panel(page).getByRole("heading", { name: "LAB105" })).toBeVisible();
  await expect(panel(page).getByText("A320")).toBeVisible();
  // What is not kept cannot be collected either.
  await expect(panel(page).getByRole("button", { name: /board/i })).toHaveCount(0);
  const kept = await (await fetch(`${lab.url}/api/v1/records?kinds=aircraft`)).json();
  expect(kept.items).toEqual([]);
});

test("a camera of an authority shows what it sees now @engines", async ({ page, lab }) => {
  await page.goto(lab.url);
  await mapReady(page);
  await lookAt(page, KAUB, 11);
  await panel(page).getByText("Ferry landing, Lab").click();
  const picture = page.getByRole("img", { name: "Current picture of the camera Ferry landing, Lab" });
  const wide = () => picture.evaluate((i: HTMLImageElement) => i.naturalWidth);
  await expect.poll(wide).toBe(160);
  await expect(panel(page).getByText("stored nowhere")).toBeVisible();
  const answer = page.waitForResponse((r) => r.url().includes("/preview?view=1"));
  await panel(page).getByText("2", { exact: true }).click();
  expect((await answer).headers()["cache-control"]).toBe("no-store");
  await expect.poll(wide).toBe(160);
});

test("a camera that is down says so and comes back", async ({ page, lab, watch }) => {
  watch.allow(/50[0-9]/);
  await page.goto(lab.url);
  await mapReady(page);
  await lookAt(page, KAUB, 11);
  await lab.fault("camera", "down");
  try {
    await page.waitForTimeout(16_000); // Until then the last picture is shown to everybody who asks.
    await panel(page).getByText("Bridge, Lab").click();
    await expect(panel(page).getByText("This camera sends no picture at the moment.")).toBeVisible();
  } finally {
    await lab.fault("camera", "none");
  }
  // For three seconds a failure counts for every click, so that nobody floods a camera that is down.
  await expect(async () => {
    await panel(page).getByRole("button", { name: "New picture" }).click();
    await expect(panel(page).getByText(/Asked for at/)).toBeVisible({ timeout: 1500 });
  }).toPass({ timeout: 15_000 });
});

test("a source without a general permission waits for a decision", async ({ page, lab }) => {
  await page.goto(lab.url);
  await mapReady(page);
  await lookAt(page, KAUB, 10);
  const waiting = row(page, "Cameras with conditions");
  await expect(waiting).toContainText("Off until somebody has read the conditions");
  // Beside the map it is said as well, but only where these cameras are.
  await expect(panel(page).getByText("There is more here.", { exact: false })).toHaveCount(1);
  expect(await cameras(lab)).toBe(0);
  await waiting.getByRole("button", { name: "Read the conditions" }).click();
  const dialog = page.getByRole("dialog");
  await expect(dialog.getByText("has to ask the authority of Lab first")).toBeVisible();
  await dialog.getByRole("button", { name: "Leave it off" }).click();
  expect(await cameras(lab)).toBe(0);
  await waiting.getByRole("button", { name: "Read the conditions" }).click();
  await dialog.getByRole("button", { name: "I have read them, switch on" }).click();
  await expect(dialog).toHaveCount(0);
  await expect(panel(page).getByText("There is more here.", { exact: false })).toHaveCount(0);
  await expect.poll(() => cameras(lab), { timeout: 20_000 }).toBe(2);
  await expect(waiting).toContainText("2 entries", { timeout: 20_000 });
});
const cameras = async (lab: Lab) =>
  (await (await fetch(`${lab.url}/api/v1/records?source_ids=ask-cameras`)).json()).items.length as number;

test("streets come through the program and only where somebody looks", async ({ page, lab }) => {
  const asked: string[] = [];
  page.on("request", (r) => r.url().includes("/tiles/") && asked.push(new URL(r.url()).pathname));
  await page.goto(lab.url);
  await mapReady(page);
  expect(asked).toEqual([]);
  await lookAt(page, KAUB, 12);
  const roads = () =>
    page.evaluate(() => {
      const { map } = document.querySelector(".map-canvas") as unknown as {
        map: { queryRenderedFeatures: (o: object) => unknown[] };
      };
      return map.queryRenderedFeatures({ layers: ["roads-large"] }).length;
    });
  await expect.poll(roads).toBeGreaterThan(0);
  expect(asked.length).toBeLessThan(60);
  expect(asked.every((a) => a.startsWith("/api/v1/tiles/streets/"))).toBe(true);
  await expect(page.getByRole("link", { name: "Data from OpenStreetMap" })).toBeVisible();
});
