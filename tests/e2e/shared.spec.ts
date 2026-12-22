import type { Page } from "@playwright/test";
import { expect, Lab, test } from "./lab";

let lab: Lab;
test.beforeAll(async () => {
  // The address is part of the settings of a shared installation, so it is fixed.
  lab = await Lab.start("--shared");
});
test.afterAll(() => lab.stop());

async function signIn(page: Page, name: string, password: string) {
  await page.locator(".sign-in input").nth(0).fill(name);
  await page.locator(".sign-in input").nth(1).fill(password);
  await page.getByRole("button", { name: "Sign in" }).click();
}
const PASSWORD = "correct horse battery";

test("nothing is shown before the sign-in, and a wrong password is refused", async ({ page, watch }) => {
  watch.allow(/40[13]/);
  await page.goto(lab.url);
  await expect(page.locator(".sign-in")).toBeVisible();
  await expect(page.getByText("Earthquakes")).toHaveCount(0);
  expect((await fetch(`${lab.url}/api/v1/records`)).status).toBe(401);
  await signIn(page, "admin", "wrong password 123");
  await expect(page.getByRole("alert")).toBeVisible();
  await signIn(page, "admin", PASSWORD);
  await expect(page.getByRole("link", { name: "Integrations" })).toBeVisible();
});

test("an administrator adds a person, who sees only what the role allows", async ({ page, watch }) => {
  watch.allow(/401|40[03]/);
  await page.goto(`${lab.url}/#/settings`);
  await signIn(page, "admin", PASSWORD);
  await page.goto(`${lab.url}/#/settings`);
  await page.getByText("People", { exact: true }).click();
  await page.getByRole("button", { name: "Add person" }).click();
  const dialog = page.getByRole("dialog");
  await dialog.locator("input").first().fill("maria");
  const password = dialog.locator('input[type="password"]').first();
  await password.fill("short");
  await dialog.getByRole("button").last().click();
  await expect(dialog).toBeVisible();
  await password.fill("a much longer password");
  await dialog.getByRole("button").last().click();
  await expect(dialog).toHaveCount(0);
  await expect(page.getByText("maria")).toBeVisible();

  await page.getByText("General", { exact: true }).click();
  await page.getByRole("button", { name: "Sign out" }).click();
  await signIn(page, "maria", "a much longer password");
  await expect(page.getByRole("link", { name: "World map" })).toBeVisible();
  await expect(page.getByRole("link", { name: "Integrations" })).toHaveCount(0);
  await page.goto(`${lab.url}/#/board`);
  await expect(page.getByRole("button", { name: "New board" })).toHaveCount(0);
  const answer = await page.evaluate(
    async () =>
      (await fetch("/api/v1/boards", { method: "POST", headers: { "content-type": "application/json" }, body: '{"title":"x"}' }))
        .status,
  );
  expect(answer).toBe(403);
});
