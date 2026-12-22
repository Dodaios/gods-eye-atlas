import { describe, expect, it } from "vitest";
import type { BoardEdge, BoardNode, BoardView, NodeView } from "../../data/schema";
import {
  added,
  applied,
  arrange,
  type BoardPatch,
  blank,
  comparable,
  edgeOf,
  freePlace,
  group,
  isEmpty,
  patch,
  placeOf,
  regroup,
  remove,
  reverse,
  WIDTH,
} from "./model";

const sizes = () => ({ width: 200, height: 100 });
const card = (id: string, x = 0, y = 0, more: Partial<BoardNode> = {}): NodeView => ({
  ...blank("b", more.node_type ?? "note", id, x, y),
  id,
  outdated: false,
  withdrawn: false,
  ...more,
});
const thread = (id: string, from: string, to: string): BoardEdge => ({ ...edgeOf("b", from, to, {}), id });
const view = (nodes: NodeView[], edges: BoardEdge[] = []): BoardView => ({
  board: { id: "b", title: "B", question: "", created_at: "", updated_at: "" } as unknown as BoardView["board"],
  nodes,
  edges,
});
/** What a person would see, independent of the order of storage. */
const picture = (v: BoardView) => ({
  nodes: Object.fromEntries(v.nodes.map((n) => [n.id, [n.title, n.x, n.y, n.parent_id ?? null]])),
  edges: v.edges.map((e) => e.id).sort(),
});
const whereOnBoard = (v: BoardView, id: string) => {
  const nodes = new Map(v.nodes.map((n) => [n.id, n as BoardNode]));
  return placeOf(nodes, nodes.get(id) as BoardNode);
};

describe("undo", () => {
  const before = view([card("a", 0, 0), card("b", 300, 0), card("c", 600, 0)], [thread("ab", "a", "b"), thread("bc", "b", "c")]);
  const cases: [string, BoardPatch][] = [
    ["a moved card", patch({ nodes: [{ ...card("a"), x: 50, y: 70 }] })],
    ["a new card with a thread", patch({ nodes: [card("d", 9, 9)], edges: [thread("ad", "a", "d")] })],
    ["a removed thread", patch({ delete_edges: ["ab"] })],
    ["a removed card, with the threads that went with it", remove(before, ["b"])],
    ["a new group", group(before, ["a", "b"], "G", sizes) as BoardPatch],
  ];
  it.each(cases)("restores %s", (_, change) => {
    const after = applied(before, change);
    expect(picture(after)).not.toEqual(picture(before));
    const back = reverse(before, change);
    expect(picture(applied(after, back))).toEqual(picture(before));
    // Redo is the reverse of the reverse.
    expect(picture(applied(before, reverse(after, back)))).toEqual(picture(after));
  });

  it("knows what the server added by itself", () => {
    const after = applied(before, patch({ nodes: [card("x")], edges: [thread("xa", "x", "a")] }));
    const p = added(before, after);
    expect([p.nodes.map((n) => n.id), p.edges.map((e) => e.id)]).toEqual([["x"], ["xa"]]);
    expect(isEmpty(added(after, after))).toBe(true);
  });
});

describe("groups", () => {
  it("leave cards where they are, also when they are nested and dissolved", () => {
    const start = view([card("a", 100, 100), card("b", 400, 260), card("c", 900, 0)]);
    const one = applied(start, group(start, ["a", "b"], "inner", sizes) as BoardPatch);
    const inner = one.nodes.find((n) => n.title === "inner") as NodeView;
    const two = applied(one, group(one, [inner.id, "c"], "outer", sizes) as BoardPatch);
    const outer = two.nodes.find((n) => n.title === "outer") as NodeView;
    for (const v of [one, two, applied(two, remove(two, [inner.id])), applied(two, remove(two, [outer.id, inner.id]))]) {
      expect(whereOnBoard(v, "a")).toEqual({ x: 100, y: 100 });
      expect(whereOnBoard(v, "b")).toEqual({ x: 400, y: 260 });
      expect(whereOnBoard(v, "c")).toEqual({ x: 900, y: 0 });
    }
    expect(applied(two, remove(two, [inner.id])).nodes.find((n) => n.id === "a")?.parent_id).toBe(outer.id);
  });

  it("need two cards of the same parent", () => {
    const v = view([
      card("g", 0, 0, { node_type: "group", width: 500, height: 500 }),
      card("a", 10, 10, { parent_id: "g" }),
      card("b", 700, 0),
    ]);
    expect(group(v, ["a"], "x", sizes)).toBeUndefined();
    expect(group(v, ["a", "b"], "x", sizes)).toBeUndefined();
  });

  it("take a card in where it is dropped and let it out again", () => {
    const big = card("g", 100, 100, { node_type: "group", width: 600, height: 400 });
    const own = (id: string) => (id === "g" ? { width: 600, height: 400 } : sizes());
    const v = view([big, card("a", 1000, 0)]);
    const inside = regroup(v, "a", { x: 200, y: 200 }, own);
    expect(inside).toMatchObject({ parent_id: "g", x: 100, y: 100 });
    const w = applied(v, patch({ nodes: [inside as BoardNode] }));
    expect(regroup(w, "a", { x: 1000, y: 0 }, own)).toMatchObject({ parent_id: null, x: 1100, y: 100 });
    // A group cannot be put into itself.
    expect(regroup(w, "g", { x: 150, y: 150 }, own)?.parent_id ?? null).toBeNull();
  });
});

describe("arranging", () => {
  it("puts what a card is based on above it and covers nothing", () => {
    const v = view(
      [card("claim", 0, 0), card("source", 0, 0), card("second", 5, 0), card("alone", 0, 0)],
      [thread("1", "claim", "source"), thread("2", "claim", "second")],
    );
    const after = applied(v, arrange(v, sizes));
    const at = (id: string) => after.nodes.find((n) => n.id === id) as NodeView;
    expect(at("source").y + 100).toBeLessThan(at("claim").y);
    expect(at("second").y).toBe(at("source").y);
    for (const a of after.nodes)
      for (const b of after.nodes)
        if (a.id < b.id) expect(Math.abs(a.x - b.x) >= 200 || Math.abs(a.y - b.y) >= 100, `${a.id} covers ${b.id}`).toBe(true);
    expect(isEmpty(arrange(after, sizes))).toBe(true);
  });

  it("finds a free place next to the wanted one", () => {
    expect(freePlace(view([]), { x: 12, y: 7 })).toEqual({ x: 12, y: 7 });
    const v = view([card("a", 0, 0)]);
    const p = freePlace(v, { x: 10, y: 10 }, sizes);
    expect(p.x >= 200 || p.y >= 100 || p.x + WIDTH <= 0 || p.y <= -100).toBe(true);
    expect(Math.hypot(p.x - 10, p.y - 10)).toBeLessThan(400);
  });
});

it("offers only numbers that both records have for a comparison", () => {
  const quake = (id: string, attributes: object, value?: number) =>
    card(id, 0, 0, { record: { value, attributes } } as unknown as Partial<BoardNode>);
  expect(
    comparable(quake("a", { depth_km: 35, place: "x", gap: 3 }, 5.6), quake("b", { depth_km: 112, place: "y" }, 5.9)),
  ).toEqual(["value", "depth_km"]);
  expect(comparable(quake("a", { depth_km: 35 }), card("note"))).toEqual([]);
});
