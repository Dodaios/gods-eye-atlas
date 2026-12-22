import { createReadStream } from "node:fs";
import { cp, mkdtemp, readdir, readFile, rm, stat } from "node:fs/promises";
import { createServer, type Server } from "node:http";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { extname, join, normalize } from "node:path";
import { fileURLToPath } from "node:url";
import { expect, Lab, lookAt, mapReady, test } from "./lab";

const built = fileURLToPath(new URL("../../apps/web/dist-public", import.meta.url));
const TYPES: Record<string, string> = { ".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".json": "application/json", ".svg": "image/svg+xml" }; // biome-ignore format: a table
let site: string;
let server: Server;
let url: string;

/** A plain file host, as the public website needs one: it can send parts of a file and nothing else. */
test.beforeAll(async () => {
  site = await mkdtemp(join(tmpdir(), "atlas-site-"));
  await cp(built, site, { recursive: true });
  const lab = await Lab.start("--publish", join(site, "data"));
  await lab.stop();
  server = createServer(async (request, response) => {
    const path = join(site, normalize(new URL(request.url ?? "/", "http://x").pathname).replace(/\/$/, "/index.html"));
    const size = await stat(path).then(
      (s) => s.size,
      () => undefined,
    );
    if (request.method !== "GET" || size === undefined) return response.writeHead(size === undefined ? 404 : 405).end();
    const range = /^bytes=(\d+)-(\d+)$/.exec(request.headers.range ?? "");
    const [start, end] = range ? [Number(range[1]), Math.min(Number(range[2]), size - 1)] : [0, size - 1];
    response.writeHead(range ? 206 : 200, {
      "content-type": TYPES[extname(path)] ?? "application/octet-stream",
      "content-length": end - start + 1,
      ...(range && { "content-range": `bytes ${start}-${end}/${size}` }),
    });
    createReadStream(path, { start, end }).pipe(response);
  });
  await new Promise<void>((ready) => server.listen(0, "127.0.0.1", ready));
  url = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
});
test.afterAll(async () => {
  server.close();
  await rm(site, { recursive: true, force: true });
});

test("the public website shows the map from files alone @engines", async ({ page }) => {
  const asked: string[] = [];
  page.on("request", (r) => asked.push(`${r.method()} ${new URL(r.url()).pathname}`));
  await page.goto(url);
  await mapReady(page);
  await lookAt(page, [10.5, 60.5], 5);
  await expect(page.getByText("Oslo Gardermoen (OSL)")).toBeVisible();
  await page.getByRole("link", { name: "Sources" }).click();
  await expect(page.getByRole("heading", { name: "Sources" })).toBeVisible();
  await expect(page.getByText("USGS Earthquakes")).toBeVisible();
  await expect(page.locator("header nav a")).toHaveCount(2);
  expect(asked.filter((a) => !a.startsWith("GET ") || a.includes("/api/"))).toEqual([]);
});

test("nothing private is in the public files", async () => {
  const files = (await readdir(site, { recursive: true })).filter((f) => /\.(js|json|html|css)$/.test(f));
  expect(files.length).toBeGreaterThan(10);
  for (const f of files) {
    const text = await readFile(join(site, f), "utf8");
    for (const word of ["/api/v1", "/mcp", "Review and approve", "New mission", "API keys", "Argon", "data_dir"])
      expect(text.includes(word), `${f} contains ${word}`).toBe(false);
  }
});
