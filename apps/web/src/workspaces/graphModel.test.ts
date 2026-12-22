import { expect, it } from "vitest";
import type { BoardEdge, BoardView, NodeView } from "../data/schema";
import { filtered, layout, merge } from "./graphModel";

const card = (id: string, more: Partial<NodeView> = {}) => ({ id, node_type: "note", title: id, ...more }) as NodeView;
const record = (id: string, record_id: string, record_revision = 1) =>
  card(id, { node_type: "measurement", record_id, record_revision });
const thread = (from: string, to: string, status = "verified") =>
  ({ id: `${from}-${to}`, from, to, relation: "supports", status, justification: "" }) as BoardEdge;
const board = (id: string, nodes: NodeView[], edges: BoardEdge[]) =>
  ({ board: { id, title: id.toUpperCase() }, nodes, edges }) as unknown as BoardView;

const boards = [
  board("one", [record("q1", "usgs:1"), card("n1"), card("g", { node_type: "group" })], [thread("n1", "q1"), thread("g", "q1")]),
  board(
    "two",
    [record("q2", "usgs:1"), record("q3", "usgs:1", 2), card("n2")],
    [thread("n2", "q2", "unconfirmed"), thread("n2", "q3")],
  ),
];
const all = { board: "", type: "", status: "", steps: 1 };

it("shows the same version of a record once and another version separately", () => {
  const { entries, links } = merge(boards);
  expect(entries.map((e) => e.id).sort()).toEqual(["n1", "n2", "record:usgs:1@1", "record:usgs:1@2"]);
  const shared = entries.find((e) => e.id === "record:usgs:1@1");
  expect(shared?.cards.map((c) => c.boardTitle)).toEqual(["ONE", "TWO"]);
  expect(shared?.degree).toBe(2);
  // A group orders a board and states nothing.
  expect(links).toHaveLength(3);
});

it("filters without leaving loose lines", () => {
  const k = merge(boards);
  expect(filtered(k, { ...all, board: "one" }).links).toHaveLength(1);
  expect(filtered(k, { ...all, status: "unconfirmed" }).links).toHaveLength(1);
  expect(filtered(k, { ...all, type: "measurement" })).toMatchObject({ links: [] });
  const near = (steps: number) =>
    filtered(k, { ...all, near: "n1", steps })
      .entries.map((e) => e.id)
      .sort();
  expect(near(1)).toEqual(["n1", "record:usgs:1@1"]);
  expect(near(2)).toEqual(["n1", "n2", "record:usgs:1@1"]);
});

it("is drawn the same way every time, with room between entries", () => {
  const k = merge(boards);
  const [a, b] = [layout(k), layout(k)];
  expect([...a]).toEqual([...b]);
  const points = [...a.values()];
  for (const [i, p] of points.entries())
    for (const q of points.slice(i + 1)) expect(Math.hypot(p.x - q.x, p.y - q.y)).toBeGreaterThan(80);
});
