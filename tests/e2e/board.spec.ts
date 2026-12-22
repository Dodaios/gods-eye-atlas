import type { Page } from "@playwright/test";
import { clickAt, expect, Lab, mapReady, record, test } from "./lab";

const cards = (page: Page) => page.locator(".react-flow__node");
const card = (page: Page, text: string | RegExp) => cards(page).filter({ hasText: text });
/** The same clock before and after a restart, so that the imitated providers say the same. */
const AT = ["--at", "2026-12-22T09:00:00Z"];

async function newBoard(page: Page, lab: Lab, title: string) {
  await page.goto(`${lab.url}/#/board`);
  await page.getByRole("button", { name: "New board" }).click();
  const dialog = page.getByRole("dialog");
  await dialog.getByRole("textbox").first().fill(title);
  await dialog.getByRole("button", { name: "Create" }).click();
  await expect(page.getByText("Nothing on this board yet")).toBeVisible();
}
/** Chooses an entry on the map and adds it to the board in use. */
async function pin(page: Page, lab: Lab, title: string, board: string) {
  const { geometry } = await record(lab, "earthquake", title);
  await page.goto(`${lab.url}/#/map`);
  await mapReady(page);
  await clickAt(page, geometry.coordinates, 9);
  const heading = page.getByRole("heading", { name: new RegExp(title) });
  const entry = page.getByRole("complementary", { name: "In view" }).getByRole("button", { name: new RegExp(title) });
  // Where others lie at the same place, a list is shown first.
  await expect(heading.or(entry).first()).toBeVisible();
  if (!(await heading.isVisible())) await entry.click();
  await expect(heading).toBeVisible();
  await page.getByRole("button", { name: `Add to “${board}”` }).click();
  await expect(page.getByText("On the board:")).toBeVisible();
}
async function choose(page: Page, ...texts: string[]) {
  await card(page, texts[0] as string).click();
  await page.keyboard.down("Shift");
  // The board notices the key between two frames; nobody clicks faster than that.
  await page.waitForTimeout(150);
  for (const t of texts.slice(1)) await card(page, t).click();
  await page.keyboard.up("Shift");
}

test("two depths are compared, linked to both inputs, undone, and still there after a restart @engines", async ({
  page,
  watch,
}) => {
  watch.allow(/ERR_|Could not connect|NetworkError|Failed to load|Load failed|access control/);
  const lab = await Lab.start(...AT);
  try {
    await newBoard(page, lab, "Two earthquakes");
    await pin(page, lab, "Zone Example A", "Two earthquakes");
    await pin(page, lab, "Zone Example B", "Two earthquakes");
    await page.goto(`${lab.url}/#/board`);
    await page
      .getByRole("link", { name: /Two earthquakes/ })
      .click()
      .catch(() => {});
    // Both entries and the source that they share
    await expect(cards(page)).toHaveCount(3);

    await choose(page, "Zone Example A", "Zone Example B");
    await page.getByRole("button", { name: "Compare" }).click();
    const dialog = page.getByRole("dialog");
    await dialog.getByRole("combobox").selectOption({ label: "Depth (km)" });
    await dialog.getByRole("button", { name: "Calculate" }).click();
    // 35 km and 112 km
    await expect(card(page, /77/)).toBeVisible();
    await expect(cards(page)).toHaveCount(4);
    await expect(page.locator(".react-flow__edge")).toHaveCount(4);

    await page.getByRole("button", { name: "Undo" }).click();
    await expect(cards(page)).toHaveCount(3);
    await page.getByRole("button", { name: "Redo" }).click();
    await expect(cards(page)).toHaveCount(4);
    await expect(page.locator(".react-flow__edge")).toHaveCount(4);

    const places = () =>
      cards(page).evaluateAll((all) => all.map((e) => `${e.dataset.id} ${(e as HTMLElement).style.transform}`).sort());
    const before = await places();
    await expect(page.getByText("Saving …")).toHaveCount(0);
    await lab.restart();
    await page.reload();
    await expect(cards(page)).toHaveCount(4);
    expect(await places()).toEqual(before);
    await expect(card(page, /77/)).toBeVisible();
  } finally {
    await lab.stop();
  }
});

test("cards are written, dragged, connected, grouped and arranged @engines", async ({ page, lab }) => {
  await newBoard(page, lab, "Handwork");
  const add = async (kind: string, title: string) => {
    await page.getByRole("button", { name: "Add", exact: true }).click();
    await page.getByRole("button", { name: kind, exact: true }).click();
    // The new card is chosen and its title is ready to be typed.
    await expect(page.getByRole("textbox", { name: "Title" })).toHaveValue("Untitled");
    await page.getByRole("textbox", { name: "Title" }).fill(title);
    await page.getByRole("textbox", { name: "Title" }).blur();
    await expect(card(page, title)).toBeVisible();
  };
  await add("Question", "What happened?");
  await add("Hypothesis", "It was the wind");

  const from = await card(page, "It was the wind").boundingBox();
  if (!from) throw new Error("the card is not visible");
  await page.mouse.move(from.x + 60, from.y + 40);
  await page.mouse.down();
  await page.mouse.move(from.x + 160, from.y + 140, { steps: 8 });
  await page.mouse.up();
  const to = await card(page, "It was the wind").boundingBox();
  expect(Math.abs((to?.x ?? 0) - from.x - 100)).toBeLessThan(25);

  await choose(page, "What happened?", "It was the wind");
  // A plain click on one of several chosen cards means this one alone.
  await card(page, "What happened?").click();
  await expect(page.getByRole("button", { name: "Connect" })).toBeDisabled();
  await choose(page, "What happened?", "It was the wind");
  await page.getByRole("button", { name: "Connect" }).click();
  const dialog = page.getByRole("dialog");
  await expect(dialog.getByText(/There is no “causes”/)).toBeVisible();
  await dialog.getByLabel(/^Why/).fill("The gauge fell when it turned");
  await dialog.getByRole("button", { name: "Connect" }).click();
  await expect(page.locator(".react-flow__edge")).toHaveCount(1);

  await choose(page, "What happened?", "It was the wind");
  await page.getByRole("button", { name: "Group", exact: true }).click();
  await page.getByRole("dialog").getByRole("textbox").first().fill("Weather");
  await page.getByRole("dialog").getByRole("button", { name: "Group" }).click();
  await expect(cards(page)).toHaveCount(3);
  await page.getByRole("button", { name: "Undo" }).click();
  await expect(cards(page)).toHaveCount(2);
  await page.getByRole("button", { name: "Arrange" }).click();
  await expect(page.getByText("Saving …")).toHaveCount(0);
  await page.reload();
  await expect(cards(page)).toHaveCount(2);
  await expect(page.locator(".react-flow__edge")).toHaveCount(1);
});

test("the board, the map beside it and the knowledge graph show the same entry", async ({ page, lab }) => {
  await newBoard(page, lab, "Side by side");
  await pin(page, lab, "Zone Example B", "Side by side");
  await page.goto(`${lab.url}/#/board`);
  await page
    .getByRole("link", { name: /Side by side/ })
    .click()
    .catch(() => {});
  await page.getByRole("button", { name: "Map", exact: true }).click();
  await expect(page.locator(".board-map canvas").first()).toBeVisible();
  await card(page, "Zone Example B").click();
  await expect(
    page.getByRole("complementary", { name: "Details" }).getByRole("heading", { name: /Zone Example B/ }),
  ).toBeVisible();

  await page.goto(`${lab.url}/#/graph`);
  await page.locator(".react-flow__node").filter({ hasText: "Zone Example B" }).click();
  await expect(page.getByRole("complementary", { name: "Details" }).getByText("Side by side")).toBeVisible();
  await page.getByText("Table", { exact: true }).click();
  await expect(page.getByRole("table").getByText(/Zone Example B/)).toBeVisible();
});
