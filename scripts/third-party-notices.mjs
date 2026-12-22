// Collects the licence texts of everything that is shipped with the programs, for the file that
// people can open under Settings:
//
//   node scripts/third-party-notices.mjs            writes the file
//   node scripts/third-party-notices.mjs --check    fails if a dependency is missing in it
import { execFileSync } from "node:child_process";
import { existsSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("..", import.meta.url));
const target = join(root, "apps/web/public/third-party-licences.txt");
const run = (command, args) =>
  JSON.parse(
    execFileSync(command, args, { cwd: root, encoding: "utf8", maxBuffer: 1 << 29, stdio: ["ignore", "pipe", "ignore"] }),
  );

const wanted = /^(licen[cs]e|copying|copyright|notice|unlicense|ofl)/i;
function texts(folder) {
  if (!folder || !existsSync(folder)) return [];
  return readdirSync(folder, { withFileTypes: true })
    .filter((f) => f.isFile() && wanted.test(f.name))
    .map((f) => readFileSync(join(folder, f.name), "utf8").replace(/\r\n/g, "\n").trim())
    .filter(Boolean);
}

/** Crates that end up in a program, without what is only used for building and testing. */
function crates(manifest) {
  const m = run("cargo", ["metadata", "--format-version", "1", "--locked", "--manifest-path", manifest]);
  const packages = new Map(m.packages.map((p) => [p.id, p]));
  const nodes = new Map(m.resolve.nodes.map((n) => [n.id, n]));
  const seen = new Set();
  const visit = (id) => {
    if (seen.has(id)) return;
    seen.add(id);
    for (const d of nodes.get(id)?.deps ?? []) if (d.dep_kinds.some((k) => k.kind === null)) visit(d.pkg);
  };
  for (const id of m.workspace_members) if (!/lab|example/.test(packages.get(id).name)) visit(id);
  return [...seen]
    .map((id) => packages.get(id))
    .filter((p) => p.source)
    .map((p) => ({
      name: p.name,
      version: p.version,
      licence: p.license ?? "see text",
      url: p.repository,
      texts: texts(dirname(p.manifest_path)),
    }));
}

function modules() {
  const list = run("pnpm", ["--dir", "apps/web", "licenses", "list", "--prod", "--json"]);
  return Object.values(list)
    .flat()
    .flatMap((p) =>
      p.versions.map((version, i) => ({ name: p.name, version, licence: p.license, url: p.homepage, texts: texts(p.paths[i]) })),
    );
}

// Parts of other works that were copied into this repository.
const copied = [
  {
    name: "wetterdienst",
    version: "(places of the UV index)",
    licence: "MIT",
    url: "https://github.com/earthobservations/wetterdienst",
    texts: [readFileSync(join(root, "data/licences/wetterdienst.txt"), "utf8").trim()],
  },
];

const found = new Map();
for (const p of [...crates("Cargo.toml"), ...crates("apps/desktop/src-tauri/Cargo.toml"), ...modules(), ...copied])
  found.set(`${p.name} ${p.version}`, p);
const all = [...found.values()].sort((a, b) => a.name.localeCompare(b.name, "en") || a.version.localeCompare(b.version, "en"));

if (process.argv.includes("--check")) {
  const shipped = existsSync(target) ? readFileSync(target, "utf8") : "";
  const missing = all.filter((p) => !shipped.includes(`\n${p.name} ${p.version} (`));
  if (missing.length) {
    console.error(`run scripts/third-party-notices.mjs; missing: ${missing.map((p) => `${p.name} ${p.version}`).join(", ")}`);
    process.exit(1);
  }
  console.log(`${all.length} packages are named`);
  process.exit(0);
}

// The same text is printed once, below the packages that use it.
const groups = new Map();
for (const p of all)
  for (const text of p.texts.length ? p.texts : [`No licence text comes with this package. Its licence is ${p.licence}.`]) {
    const key = text.replace(/\s+/g, " ");
    if (!groups.has(key)) groups.set(key, { text, users: [] });
    groups.get(key).users.push(`${p.name} ${p.version}`);
  }
const line = "=".repeat(80);
writeFileSync(
  target,
  `God's Eye Atlas contains the following works of other people. Map and place data: Natural Earth,
public domain. Data of the sources belongs to their providers; see “Data sources” in the program.

${all.map((p) => `${p.name} ${p.version} (${p.licence})${p.url ? ` ${p.url}` : ""}`).join("\n")}
${[...groups.values()].map((g) => `\n${line}\n${g.users.join(", ")}\n${line}\n\n${g.text}\n`).join("")}`,
);
console.log(`${all.length} packages, ${groups.size} texts, ${Math.round(readFileSync(target).length / 1000)} kB`);
