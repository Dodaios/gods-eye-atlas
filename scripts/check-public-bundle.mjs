// Fails if a built public website holds code or data that only the private application has.
//
//   node scripts/check-public-bundle.mjs apps/web/dist-public
import { readdirSync, readFileSync } from "node:fs";
import { join, relative } from "node:path";

const folder = process.argv[2];
if (!folder) {
  console.error("usage: node scripts/check-public-bundle.mjs <folder>");
  process.exit(2);
}

// Routes of the server that change something or show what belongs to its operator.
const routes =
  "activity|ai|backups|boards|comparisons|exports|integrations|keys|missions|preferences|session|settings|tools|users|water-changes";

const rules = [
  ["the interface of the server (/api/)", /\/api\/v\d/g],
  ["routes of the private application", new RegExp(`(?<=["'\`])/(?:${routes})(?=["'\`/?#$])`, "g")],
  ["live connections (EventSource, WebSocket)", /\bnew (?:EventSource|WebSocket)\b|\bEventSource\b/g],
  ["requests that change something", /\bmethod:\s*["'`](?:POST|PUT|PATCH|DELETE)["'`]/gi],
  // Files with maps are refused by name below. A library may still name one that is not here.
  ["source maps inside of files", /sourceMappingURL=data:[\w/+.-]+/g],
  ["keys of this application (atlas_…)", /\batlas_[0-9a-f]{16,}/gi],
  [
    "keys of other services",
    /\bsk-[\w-]{20,}|\bAKIA[0-9A-Z]{16}\b|\bAIza[\w-]{35}|\bgh[opsur]_\w{36}|\bgithub_pat_\w{20,}|\bxox[abpr]-[\w-]{10,}|-----BEGIN [A-Z ]*PRIVATE KEY-----/g,
  ],
  ["folders of the computer it was built on", /(?:\/home\/|\/Users\/|[A-Z]:\\\\?Users\\\\?)[\w.-]+/g],
];

const files = readdirSync(folder, { recursive: true, withFileTypes: true })
  .filter((entry) => entry.isFile())
  .map((entry) => join(entry.parentPath, entry.name))
  .sort();
const read = files.map((file) => ({ name: relative(folder, file), text: readFileSync(file, "latin1") }));

const problems = [];
if (!read.some((f) => f.name === "index.html")) problems.push("index.html is missing; is this a built website?");
if (!read.some((f) => f.name.endsWith(".js"))) problems.push("there is no script; is this a built website?");
for (const f of read) {
  if (/\.map$|(^|[\\/])\.env|\.(db|sqlite|key|pem|log)$|\.tsx?$/.test(f.name))
    problems.push(`${f.name} does not belong on a website`);
}

const bytes = read.reduce((sum, f) => sum + f.text.length, 0);
console.log(`${folder}: ${read.length} files, ${(bytes / 1e6).toFixed(1)} MB, searched completely for`);
for (const [what, pattern] of rules) {
  const hits = read.flatMap((f) => [...new Set(f.text.match(pattern) ?? [])].map((hit) => `${f.name}: ${hit.slice(0, 60)}`));
  console.log(`  ${hits.length ? "FOUND" : "ok   "} ${what}`);
  problems.push(...hits);
}
if (problems.length) {
  console.error(`\nNot fit for publishing:\n${problems.map((p) => `  ${p}`).join("\n")}`);
  process.exit(1);
}
console.log("Fit for publishing.");
