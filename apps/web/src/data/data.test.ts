import { afterEach, describe, expect, it, vi } from "vitest";
import { nearestStep } from "../panels/time";
import { ask, events } from "./answers";
import { sample } from "./public";
import type { Ask, Grid } from "./schema";

describe("server-sent events", () => {
  it("are complete however the stream is cut", () => {
    const text = 'event: progress\ndata: {"a":1}\n\n: keep-alive\n\ndata: x\ndata: y\n\nevent: answer\ndata: {"b":2}\n\n';
    for (let size = 1; size < text.length; size++) {
      const got: [string, string][] = [];
      const feed = events((...e) => got.push(e));
      for (let i = 0; i < text.length; i += size) feed(text.slice(i, i + size));
      expect(got).toEqual([["progress", '{"a":1}'], ["message", "x\ny"], ["answer", '{"b":2}']]); // biome-ignore format: a list
    }
  });
});

describe("asking a model", () => {
  afterEach(() => vi.unstubAllGlobals());
  const answering = (response: Response) => vi.stubGlobal("fetch", async () => response);
  const run = (seen: unknown[] = []) => ask({ question: "?" } as Ask, (e) => seen.push(e), new AbortController().signal);

  it("reports progress and returns the answer", async () => {
    answering(new Response('event: progress\ndata: {"type":"x"}\n\nevent: answer\ndata: {"text":"ok"}\n\n'));
    const seen: unknown[] = [];
    expect(await run(seen)).toEqual({ text: "ok" });
    expect(seen).toEqual([{ type: "x" }]);
  });
  it("never passes off a broken connection as an answer", async () => {
    answering(new Response('event: progress\ndata: {"type":"x"}\n\n'));
    await expect(run()).rejects.toThrow("before the answer was complete");
  });
  it("passes on why it was refused", async () => {
    answering(new Response('{"detail":"no model"}', { status: 409 }));
    await expect(run()).rejects.toMatchObject({ message: "no model", status: 409 });
  });
});

describe("weather values", () => {
  const field = { bbox: { west: 0, south: 0, east: 2, north: 2 }, width: 3, height: 3, values: [0, 1, 2, 3, 4, 5, 6, 7, null] };
  const at = (lon: number, lat: number) => sample(field as unknown as Parameters<typeof sample>[0], lon, lat);
  it("are interpolated, and absent outside or beside a gap", () => {
    expect([at(0, 2), at(1, 1), at(0.5, 1.5), at(2, 1)]).toEqual([0, 4, 2, 5]);
    expect([at(-0.1, 1), at(1, 2.1), at(1.5, 0.5), at(2, 0)]).toEqual([undefined, undefined, undefined, undefined]);
  });
  it("come from a model step close to the chosen moment", () => {
    const step = (metric: string, valid_at: string) => ({ metric, valid_at }) as Grid;
    const grids = [step("t", "2026-12-22T00:00:00Z"), step("t", "2026-12-22T06:00:00Z"), step("w", "2026-12-22T04:00:00Z")];
    expect(nearestStep(grids, "t", Date.parse("2026-12-22T04:00:00Z"))).toBe(grids[1]);
    expect(nearestStep(grids, "t", Date.parse("2026-12-23T04:00:00Z"))).toBeUndefined();
  });
});
