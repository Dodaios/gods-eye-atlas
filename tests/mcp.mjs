// Talks to the real MCP server with two clients that share no code with it: the TypeScript SDK of
// the 2026-07-28 protocol and the previous one, which still opens with `initialize`.
//
//   node mcp.mjs                      standard input and output, on an empty installation
//   ATLAS_DATA_DIR=… node mcp.mjs     the same on an existing installation
//   ATLAS_URL=… ATLAS_KEY=… node mcp.mjs   over HTTP
import assert from "node:assert/strict";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import * as modern from "@modelcontextprotocol/client";
import { StdioClientTransport as ModernStdio } from "@modelcontextprotocol/client/stdio";
import { Client as LegacyClient } from "@modelcontextprotocol/sdk/client/index.js";
import { StdioClientTransport as LegacyStdio } from "@modelcontextprotocol/sdk/client/stdio.js";
import { StreamableHTTPClientTransport as LegacyHttp } from "@modelcontextprotocol/sdk/client/streamableHttp.js";

const command = process.env.ATLAS_MCP ?? "../target/debug/atlas-mcp";
const args = ["--data-dir", process.env.ATLAS_DATA_DIR ?? mkdtempSync(join(tmpdir(), "atlas-mcp-"))];
const url = process.env.ATLAS_URL && new URL("/mcp", process.env.ATLAS_URL);
const requestInit = { headers: { Authorization: `Bearer ${process.env.ATLAS_KEY}` } };

const clients = {
  "2026-07-28": async () => {
    const c = new modern.Client({ name: "modern-test", version: "1" }, { versionNegotiation: { mode: { pin: "2026-07-28" } } });
    await c.connect(url ? new modern.StreamableHTTPClientTransport(url, { requestInit }) : new ModernStdio({ command, args }));
    return c;
  },
  legacy: async () => {
    const c = new LegacyClient({ name: "legacy-test", version: "1" });
    await c.connect(url ? new LegacyHttp(url, { requestInit }) : new LegacyStdio({ command, args }));
    return c;
  },
};

for (const [name, connect] of Object.entries(clients)) {
  const c = await connect();
  const { tools } = await c.listTools();
  assert.ok(tools.length >= 21, `${tools.length} tools`);
  for (const t of tools) {
    assert.equal(t.annotations?.readOnlyHint, true, `${t.name} is not marked read-only`);
    assert.equal(t.inputSchema.type, "object");
  }
  const call = (name, args = {}) => c.callTool({ name, arguments: args });

  const sources = (await call("list_data_sources")).structuredContent.data.sources;
  assert.ok(sources.some((s) => s.id === "noaa-gfs"));
  const oslo = (await call("find_place", { name: "Oslo" })).structuredContent.data.places[0];
  assert.ok(Math.abs(oslo.lat - 59.9) < 0.3, JSON.stringify(oslo));

  const wrong = await call("get_earthquakes", { min_magnitud: 5 });
  assert.equal(wrong.isError, true);
  assert.match(wrong.content[0].text, /min_magnitud/, "the model learns which argument was wrong");
  await assert.rejects(() => call("run_shell", { command: "id" }), "unknown tools are refused");
  const board = await call("get_research_board");
  assert.equal(board.isError, true, "boards are private unless shared");

  if (process.env.ATLAS_DATA_DIR || url) {
    const w = (await call("get_weather", { place: "Oslo" })).structuredContent;
    console.log(
      name,
      "Oslo:",
      w.data.values?.map((v) => `${v.what} ${v.value.toFixed(1)} ${v.unit}`).join(", "),
      "|",
      w.sources[0]?.attribution,
    );
  }
  console.log(
    `${name}: ${tools.length} tools, server ${c.getServerVersion()?.version}, protocol ${c.getNegotiatedProtocolVersion?.() ?? "negotiated by initialize"}`,
  );
  await c.close();
}
