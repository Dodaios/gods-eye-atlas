// Drives the installed desktop app through its real window: node apps/desktop/smoke.mjs [program]
//
// Linux only; needs WebKitWebDriver, a display and a session bus, for example
//   xvfb-run --auto-servernum dbus-run-session -- node apps/desktop/smoke.mjs
// Uses a data folder of its own. SMOKE_KEYRING=1 expects an unlocked keyring; without it, a clear
// refusal is expected. SMOKE_SCREENSHOTS names a folder for pictures.
import assert from "node:assert/strict";
import { execFileSync, spawn, spawnSync } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";

const program = process.argv[2] ?? "/usr/bin/gods-eye-atlas";
const pictures = process.env.SMOKE_SCREENSHOTS;
const home = mkdtempSync(join(tmpdir(), "atlas-smoke-"));
const own = join(home, "data", "local.gods-eye-atlas");
const visited = join(home, "visited");
const driverPort = 4444;

// Stands in for the browser of the system.
mkdirSync(join(home, "bin"));
writeFileSync(join(home, "bin", "xdg-open"), `#!/bin/sh\necho "$1" >> ${visited}\n`);
chmodSync(join(home, "bin", "xdg-open"), 0o755);

const env = { ...process.env, XDG_DATA_HOME: join(home, "data"), PATH: `${join(home, "bin")}:${process.env.PATH}` };
delete env.ATLAS_DATA_DIR;

const step = (text) => console.log(`ok  ${text}`);
const log = () => (existsSync(join(own, "app.log")) ? readFileSync(join(own, "app.log"), "utf8") : "(no log)");

async function until(what, check, seconds = 40) {
  let last;
  for (const end = Date.now() + seconds * 1000; Date.now() < end; await sleep(250)) {
    try {
      const value = await check();
      if (value) return value;
    } catch (e) {
      last = e;
    }
  }
  throw new Error(`${what}: not within ${seconds} seconds${last ? ` (${last.message})` : ""}`);
}

async function driver(method, path, body) {
  const r = await fetch(`http://127.0.0.1:${driverPort}${path}`, { method, body: body && JSON.stringify(body) });
  const { value } = await r.json();
  if (!r.ok) throw new Error(`${path}: ${value.error}: ${value.message}`);
  return value;
}

async function open() {
  const capabilities = { alwaysMatch: { "webkitgtk:browserOptions": { binary: program, args: [] } } };
  const { sessionId } = await driver("POST", "/session", { capabilities });
  const call = (method, path, body) => driver(method, `/session/${sessionId}${path}`, body);
  const run = (script, ...args) => call("POST", "/execute/sync", { script, args });
  return {
    run,
    url: () => call("GET", "/url"),
    title: () => call("GET", "/title"),
    /** A request of the page itself, with the session of the window. */
    request: (method, path, body) =>
      call("POST", "/execute/async", {
        script: `const [method, path, body, done] = arguments;
          fetch(path, { method, headers: { "Content-Type": "application/json" }, body: body && JSON.stringify(body) })
            .then(async (r) => done({ status: r.status, text: await r.text() }), (e) => done({ status: 0, text: String(e) }));`,
        args: [method, path, body ?? null],
      }),
    click: async (selector) => {
      const element = await call("POST", "/element", { using: "css selector", value: selector });
      await call("POST", `/element/${Object.values(element)[0]}/click`, {});
    },
    picture: async (name) => {
      if (!pictures) return;
      mkdirSync(pictures, { recursive: true });
      writeFileSync(join(pictures, `${name}.png`), Buffer.from(await call("GET", "/screenshot"), "base64"));
    },
    quit: () => driver("DELETE", `/session/${sessionId}`),
  };
}

const running = () => {
  const { stdout } = spawnSync("pgrep", ["-f", `^${program}`], { encoding: "utf8" });
  return stdout.split("\n").filter(Boolean).length;
};

const webdriver = spawn("WebKitWebDriver", [`--port=${driverPort}`], {
  env: { ...env, TAURI_AUTOMATION: "true", TAURI_WEBVIEW_AUTOMATION: "true" },
  stdio: "inherit",
});

try {
  await until("WebKitWebDriver", () => driver("GET", "/status"));
  let app = await open();

  await until("the map", () =>
    app.run(`return !!document.querySelector("canvas") &&
      performance.getEntriesByType("resource").filter((r) => r.name.endsWith("world.pmtiles")).length > 1`),
  );
  assert.match(await app.url(), /^http:\/\/127\.0\.0\.1:\d+\//);
  assert.doesNotMatch(await app.url(), /token/);
  assert.equal(await app.run("return document.cookie"), "", "scripts can read the session");
  step(`the map is drawn at ${new URL(await app.url()).origin}, and the token is out of reach`);

  const sources = await app.request("GET", "/api/v1/sources");
  assert.equal(sources.status, 200, sources.text);
  const names = JSON.parse(sources.text).map((s) => s.name);
  assert.ok(names.length >= 5, names.join());
  const shown = await until("a source on the page", () =>
    app.run("return arguments[0].filter((n) => document.body.innerText.includes(n))", names).then((n) => n.length && n),
  );
  step(`${names.length} sources, on the page: ${shown.join(", ")}`);
  await app.picture("map");

  const origin = new URL(await app.url()).origin;
  assert.equal((await fetch(`${origin}/api/v1/sources`)).status, 401, "other programs can read the installation");
  assert.equal((await fetch(`${origin}/open?token=wrong`, { redirect: "manual" })).status, 403);
  step("other programs of this computer are refused");

  const ipc = await app.run(`const t = window.__TAURI_INTERNALS__;
    if (!t) return "absent";
    window.smoke = "waiting";
    t.invoke("plugin:app|version").then(() => { window.smoke = "answered"; }, (e) => { window.smoke = "refused: " + e; });
    return "present";`);
  const verdict =
    ipc === "absent" ? ipc : await until("an answer", () => app.run("return window.smoke !== 'waiting' && window.smoke"));
  assert.match(verdict, /absent|refused/);
  step(`Tauri commands: ${verdict}`);

  await app.run(`const a = Object.assign(document.createElement("a"), { id: "smoke", href: "https://example.org/new", target: "_blank", textContent: "x" });
    a.style = "position:fixed;top:0;left:0;z-index:99999;padding:20px;background:red"; document.body.append(a);`);
  await app.click("#smoke");
  await until(
    "the link in the browser",
    () => existsSync(visited) && readFileSync(visited, "utf8").includes("https://example.org/new"),
  );
  await app.run("document.querySelector('#smoke').remove(); location.href = 'https://example.org/same'");
  await until("the address in the browser", () => readFileSync(visited, "utf8").includes("https://example.org/same"));
  assert.equal(new URL(await app.url()).origin, origin);
  step("links to other websites open in the browser of the system, and the window stays");

  const made = await app.request("POST", "/api/v1/boards", { title: "Smoke test", description: "" });
  assert.equal(made.status, 200, made.text);
  await app.run("localStorage.setItem('smoke', 'kept')");

  const settings = {
    providers: [{ id: "smoke", name: "Smoke", kind: "openai_compatible", base_url: "http://127.0.0.1:9/v1", secret: "smoke" }],
  };
  assert.equal((await app.request("PUT", "/api/v1/ai", settings)).status, 200);
  const stored = await app.request("PUT", "/api/v1/ai/providers/smoke/credential", { value: "a secret" });
  if (process.env.SMOKE_KEYRING) {
    assert.equal(stored.status, 204, stored.text);
    step("a key is stored in the keyring");
  } else {
    assert.equal(stored.status, 400, stored.text);
    assert.match(JSON.parse(stored.text).detail, /keyring/);
    step(`without a keyring: ${JSON.parse(stored.text).detail}`);
  }

  assert.equal(spawnSync(program, { env, timeout: 20_000 }).status, 0, "a second start did not end by itself");
  assert.equal(running(), 1, "there are two instances");
  step("a second start hands over to the first and ends");

  await sleep(1500);
  await app.quit();
  await until("the end of the app", () => running() === 0);
  step("the app has ended");

  app = await open();
  await until("the map after a restart", () => app.run("return !!document.querySelector('canvas')"));
  assert.equal(new URL(await app.url()).origin, origin, "the address has changed");
  assert.match((await app.request("GET", "/api/v1/boards")).text, /Smoke test/);
  assert.equal(await app.run("return localStorage.getItem('smoke')"), "kept");
  step("boards and what the page itself remembers survive a restart");
  if (process.env.SMOKE_KEYRING) {
    const [provider] = JSON.parse((await app.request("GET", "/api/v1/ai")).text).providers;
    assert.equal(provider.credential_present, true);
    assert.equal((await app.request("PUT", "/api/v1/ai/providers/smoke/credential", { value: null })).status, 204);
    step("the key survives a restart and can be removed");
  }
  await app.quit();
  await until("the end of the app", () => running() === 0);

  // Without the driver, as a person would: the window manager asks the window to close.
  if (["openbox", "wmctrl"].every((tool) => spawnSync("which", [tool]).status === 0)) {
    const manager = spawn("openbox", { stdio: "ignore" });
    const child = spawn(program, { env, stdio: "ignore" });
    const ended = new Promise((resolve) => child.on("exit", (code) => resolve(code)));
    const line = await until("the window", () =>
      execFileSync("wmctrl", ["-lG"], { encoding: "utf8" })
        .split("\n")
        .find((l) => l.includes("God's Eye Atlas")),
    );
    console.log(`    window: ${line.replace(/\s+/g, " ")}`);
    await sleep(3000);
    execFileSync("wmctrl", ["-c", "God's Eye Atlas"]);
    assert.equal(await Promise.race([ended, sleep(15_000, "still running")]), 0);
    assert.match(log(), /stopped/);
    manager.kill();
    step("closing the window ends the app cleanly");
  }
  console.log("The desktop app works.");
} catch (e) {
  console.error(`FAILED  ${e.stack}\n\nLog of the app:\n${log()}`);
  process.exitCode = 1;
} finally {
  webdriver.kill();
  rmSync(home, { recursive: true, force: true });
}
