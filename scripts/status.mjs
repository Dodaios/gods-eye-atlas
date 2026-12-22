// Writes the summary of docs/acceptance.json into docs/STATUS.md; with --check it only compares.
import { readFileSync, writeFileSync } from "node:fs";

const file = new URL("../docs/STATUS.md", import.meta.url);
const { items } = JSON.parse(readFileSync(new URL("../docs/acceptance.json", import.meta.url), "utf8"));
const cell = (s) => String(s || "–").replaceAll("|", "\\|");
const count = (s) => items.filter((i) => i.status === s).length;
const states = ["PASS", "SIMULATED", "NOT_TESTED", "BLOCKED", "FAIL", "NOT_APPLICABLE"];
const table = [
  `${items.length} requirements: ${states
    .filter(count)
    .map((s) => `${count(s)} ${s}`)
    .join(", ")}.`,
  "",
  "<details><summary>All of them</summary>",
  "",
  "| | Requirement | What happens | Status | What remains |",
  "|---|---|---|---|---|",
  ...items.map((i) => `| ${i.id} | ${cell(i.requirement)} | ${cell(i.actual)} | **${i.status}** | ${cell(i.remaining_risk)} |`),
  "",
  "</details>",
].join("\n");
const [start, end] = ["<!-- matrix: written by scripts/status.mjs -->", "<!-- /matrix -->"];
const before = readFileSync(file, "utf8");
const at = [before.indexOf(start), before.indexOf(end)];
if (at.includes(-1)) throw new Error("the marks are missing in docs/STATUS.md");
const after = `${before.slice(0, at[0] + start.length)}\n${table}\n${before.slice(at[1])}`;
if (process.argv.includes("--check")) {
  if (after !== before) throw new Error("docs/STATUS.md is not up to date; run node scripts/status.mjs");
} else writeFileSync(file, after);
