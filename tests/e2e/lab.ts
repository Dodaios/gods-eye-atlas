import { type ChildProcess, spawn } from "node:child_process";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { fileURLToPath } from "node:url";
import { test as base, expect, type Page } from "@playwright/test";

const root = fileURLToPath(new URL("../../", import.meta.url));

/** A running installation with imitated providers. */
export class Lab {
  url = "";
  /** Where the imitated providers answer. */
  providers = "";
  private process?: ChildProcess;
  private constructor(
    private readonly dir: string,
    private readonly args: string[],
  ) {}

  static async start(...args: string[]) {
    const lab = new Lab(await mkdtemp(join(tmpdir(), "atlas-e2e-")), args);
    await lab.run("127.0.0.1:0");
    return lab;
  }

  private async run(addr: string) {
    const binary = process.env.ATLAS_LAB ?? join(root, "target/debug/atlas-lab");
    const child = spawn(
      binary,
      ["--addr", addr, "--data-dir", this.dir, "--web-dir", join(root, "apps/web/dist"), ...this.args],
      {
        stdio: ["ignore", "pipe", "inherit"],
      },
    );
    this.process = child;
    [this.url, this.providers] = await new Promise<[string, string]>((resolve, reject) => {
      child.once("error", reject);
      child.once("exit", (code) => reject(new Error(`atlas-lab ended with ${code}`)));
      createInterface({ input: child.stdout }).on("line", (line) => {
        const found = /^atlas (\S+) providers (\S+)/.exec(line);
        if (found) resolve([found[1] as string, found[2] as string]);
      });
    });
  }

  private async halt() {
    const child = this.process;
    if (!child || child.exitCode !== null) return;
    const ended = new Promise((done) => child.once("exit", done));
    child.kill("SIGTERM");
    await ended;
  }

  /** Ends the program and starts it again at the same address with what it had stored. */
  async restart() {
    await this.halt();
    await this.run(new URL(this.url).host);
  }

  async stop() {
    await this.halt();
    await rm(this.dir, { recursive: true, force: true });
  }

  /** Breaks or repairs one of the imitated providers. */
  async fault(
    provider: "usgs" | "pegel" | "avinor" | "dwd" | "adsb" | "opensky" | "camera",
    fault: "down" | "malformed" | "none",
  ) {
    const response = await fetch(`${this.providers}/fault/${provider}/${fault}`, { method: "POST" });
    expect(response.status).toBe(204);
  }
}

/** What must never happen on any page. A test names the refusals that it provokes itself. */
export type Watch = { allow: (pattern: RegExp) => void };

export const test = base.extend<{ watch: Watch }, { lab: Lab }>({
  lab: [
    // biome-ignore lint/correctness/noEmptyPattern: Playwright reads the names of the fixtures from here
    async ({}, use) => {
      const lab = await Lab.start();
      await use(lab);
      await lab.stop();
    },
    { scope: "worker" },
  ],
  watch: [
    async ({ page }, use) => {
      const problems: string[] = [];
      const allowed: RegExp[] = [];
      page.on("pageerror", (e) => problems.push(`uncaught: ${e}`));
      page.on("console", (m) => {
        if (m.type() === "error") problems.push(`console: ${m.text()} ${m.location().url}`);
      });
      // The program itself never makes the browser contact anybody else.
      page.on("request", (r) => {
        const { protocol, hostname } = new URL(r.url());
        if (protocol.startsWith("http") && hostname !== "127.0.0.1") problems.push(`contacted ${r.url()}`);
      });
      await use({ allow: (pattern) => allowed.push(pattern) });
      expect(problems.filter((p) => !allowed.some((a) => a.test(p)))).toEqual([]);
    },
    { auto: true },
  ],
});
export { expect };

/** Waits until the map has drawn everything it has. */
export async function mapReady(page: Page) {
  await page.waitForFunction(
    () => {
      const map = (document.querySelector(".map-canvas") as unknown as { map?: MapLike } | null)?.map;
      return map?.getLayer("picked-point") && map.loaded() && map.areTilesLoaded();
    },
    null,
    { timeout: 40_000 },
  );
}
type MapLike = {
  getLayer(id: string): unknown;
  loaded(): boolean;
  areTilesLoaded(): boolean;
  project(at: [number, number]): { x: number; y: number };
  jumpTo(to: object): void;
  getCenter(): { lng: number; lat: number };
  getZoom(): number;
};

export const onMap = <T>(page: Page, what: "center" | "zoom") =>
  page.evaluate((w) => {
    const { map } = document.querySelector(".map-canvas") as unknown as { map: MapLike };
    const c = map.getCenter();
    return w === "zoom" ? map.getZoom() : [c.lng, c.lat];
  }, what) as Promise<T>;

/** Looks at a place from a distance: 0 is the whole Earth, 14 a street. */
export async function lookAt(page: Page, at: [number, number], zoom: number) {
  await page.evaluate(
    ([center, z]) => {
      const { map } = document.querySelector(".map-canvas") as unknown as { map: MapLike };
      map.jumpTo({ center, zoom: z });
    },
    [at, zoom] as const,
  );
  await page.waitForTimeout(300);
  await mapReady(page);
}

/** Moves the map and clicks at a position on Earth, as a person would. */
export async function clickAt(page: Page, at: [number, number], zoom = 6) {
  const p = await page.evaluate(
    ([center, z]) => {
      const { map } = document.querySelector(".map-canvas") as unknown as { map: MapLike };
      map.jumpTo({ center, zoom: z });
      return map.project(center as [number, number]);
    },
    [at, zoom] as const,
  );
  await page.waitForTimeout(300);
  await mapReady(page);
  await page.locator(".map-canvas").click({ position: p });
}

export type Found = { id: string; title: string; geometry: { coordinates: [number, number] } };

/** An entry by its title, from the same interface that programs use. */
export async function record(lab: Lab, kind: string, title: string): Promise<Found> {
  const response = await fetch(`${lab.url}/api/v1/records?kinds=${kind}&limit=1000`);
  const { items } = (await response.json()) as { items: Found[] };
  const found = items.find((i) => i.title.includes(title));
  if (!found) throw new Error(`no ${kind} called ${title}`);
  return found;
}
