import AxeBuilder from "@axe-core/playwright";
import { expect, mapReady, test } from "./lab";

const PAGES = ["map", "board", "feed", "forecasts", "graph", "agents", "sources", "integrations", "settings"];
const SIZES = [[1920, 1080], [1440, 900], [1366, 768], [1024, 768], [768, 1024], [390, 844], [360, 800]] as const; // biome-ignore format: a list of sizes

// Every second size in German, whose words are longer.
for (const [width, height] of SIZES)
  test(`every workspace fits ${width}×${height}${width === 1440 ? " @engines" : ""}`, async ({ page, lab }) => {
    await page.setViewportSize({ width, height });
    await page.goto(lab.url);
    await mapReady(page);
    if ([1366, 768, 390].includes(width)) await page.getByText("DE", { exact: true }).click();
    for (const name of PAGES) {
      await page.goto(`${lab.url}/#/${name}`);
      await expect(page.locator("main")).toBeVisible();
      await page.waitForTimeout(500);
      const found = await page.evaluate(() => ({
        tooWide: document.documentElement.scrollWidth - innerWidth,
        outside: [...document.querySelectorAll("button, h1, h2, h3, label, nav a")]
          .filter((e) => {
            const b = e.getBoundingClientRect();
            return b.width > 0 && b.right > innerWidth + 1 && !e.closest(".react-flow, .table-box, .toolbar");
          })
          .map((e) => e.textContent),
      }));
      expect({ name, ...found }).toEqual({ name, tooWide: 0, outside: [] });
    }
  });

for (const [width, height] of [[1440, 900], [390, 844]] as const) // biome-ignore format: a list of sizes
  test(`no known accessibility problem at ${width}×${height}`, async ({ page, lab }) => {
    await page.setViewportSize({ width, height });
    for (const name of PAGES) {
      await page.goto(`${lab.url}/#/${name}`);
      await expect(page.locator("main")).toBeVisible();
      await page.waitForTimeout(700);
      const { violations } = await new AxeBuilder({ page })
        .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"])
        .analyze();
      expect(violations.map((v) => `${name}: ${v.id} ${v.nodes[0]?.target}`)).toEqual([]);
    }
  });

test("the program can be used with the keyboard alone", async ({ page, lab }) => {
  await page.goto(lab.url);
  await mapReady(page);
  for (
    let i = 0;
    i < 40 && !(await page.getByRole("switch", { name: "Earthquakes" }).evaluate((e) => e === document.activeElement));
    i++
  )
    await page.keyboard.press("Tab");
  await expect(page.getByRole("switch", { name: "Earthquakes" })).toBeFocused();
  await page.keyboard.press("Space");
  await expect(page.getByRole("switch", { name: "Earthquakes" })).toHaveAttribute("aria-checked", "false");
});
