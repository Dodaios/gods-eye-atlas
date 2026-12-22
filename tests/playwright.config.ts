import { defineConfig, devices } from "@playwright/test";

// The map needs WebGL 2. Machines without a graphics card draw it with SwiftShader.
const chromium = { args: ["--use-angle=swiftshader", "--enable-unsafe-swiftshader"] };

/** `pnpm --dir tests e2e` needs `atlas-lab` and both web builds; see CONTRIBUTING.md. */
export default defineConfig({
  testDir: "e2e",
  // Every worker runs an installation of its own, and drawing maps in software is slow.
  workers: process.env.CI ? 1 : 2,
  timeout: 60_000,
  expect: { timeout: 10_000 },
  retries: 0,
  forbidOnly: !!process.env.CI,
  reporter: [["list"], ["html", { open: "never" }]],
  use: {
    locale: "en-GB",
    timezoneId: "Europe/Berlin",
    viewport: { width: 1440, height: 900 },
    screenshot: "only-on-failure",
  },
  projects: [
    { name: "chromium", use: { ...devices["Desktop Chrome"], viewport: { width: 1440, height: 900 }, launchOptions: chromium } },
    // The other engines repeat what depends on the engine: drawing, dragging, layout, streams.
    {
      name: "firefox",
      grep: /@engines/,
      use: {
        ...devices["Desktop Firefox"],
        viewport: { width: 1440, height: 900 },
        // Without a graphics card Firefox draws maps only when it is told to, and only with a window:
        // use `xvfb-run` where there is no screen.
        launchOptions: { headless: false, firefoxUserPrefs: { "webgl.force-enabled": true } },
      },
    },
    { name: "webkit", grep: /@engines/, use: { ...devices["Desktop Safari"], viewport: { width: 1440, height: 900 } } },
  ],
});
