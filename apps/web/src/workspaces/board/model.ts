import dagre from "@dagrejs/dagre";
import type {
  BoardEdge,
  BoardNode,
  BoardView,
  EvidenceClass,
  NodeType,
  NodeView,
  Relation,
  BoardPatch as SentPatch,
} from "../../data/schema";

export const RELATIONS: Relation[] = [
  "refers_to",
  "observed_in",
  "supports",
  "contradicts",
  "updates",
  "replaces",
  "temporally_related",
  "geographically_related",
  "alternative_explanation",
  "unresolved",
];

/** The kinds of card a person can write, with what such a card is worth as evidence. */
export const WRITABLE: Partial<Record<NodeType, EvidenceClass>> = {
  note: "annotation",
  question: "annotation",
  hypothesis: "human_hypothesis",
  counterevidence: "annotation",
  finding: "verified_conclusion",
  open_question: "annotation",
  document: "annotation",
  location: "annotation",
};

export const WIDTH = 252;
const HEIGHT = 128;

/** A change with all its parts, also the empty ones. */
export type BoardPatch = Required<SentPatch>;
export const patch = (p: Partial<BoardPatch>): BoardPatch => ({ nodes: [], edges: [], delete_nodes: [], delete_edges: [], ...p });
export const newId = (kind: string) => `${kind}-${crypto.randomUUID()}`;

/** What is stored of a card, without what the server adds when it is read. */
export function stored(n: NodeView): BoardNode {
  const { latest_revision: _, outdated: __, withdrawn: ___, not_shared: ____, ...node } = n;
  return node;
}

const shown = (n: BoardNode, before?: NodeView): NodeView => ({
  latest_revision: before?.latest_revision ?? n.record_revision,
  outdated: before?.outdated ?? false,
  withdrawn: before?.withdrawn ?? false,
  ...n,
});

/** The board as the server will answer it, so that nothing waits for the network. */
export function applied(view: BoardView, p: BoardPatch): BoardView {
  const nodes = new Map(view.nodes.map((n) => [n.id, n]));
  for (const n of p.nodes) nodes.set(n.id, shown(n, nodes.get(n.id)));
  for (const id of p.delete_nodes) nodes.delete(id);
  const edges = new Map(view.edges.map((e) => [e.id, e]));
  for (const e of p.edges) edges.set(e.id, e);
  for (const id of p.delete_edges) edges.delete(id);
  return {
    board: view.board,
    nodes: [...nodes.values()],
    edges: [...edges.values()].filter((e) => nodes.has(e.from) && nodes.has(e.to)),
  };
}

/** The change that takes `p` back, seen from the board before it. */
export function reverse(view: BoardView, p: BoardPatch): BoardPatch {
  const nodes = new Map(view.nodes.map((n) => [n.id, n]));
  const edges = new Map(view.edges.map((e) => [e.id, e]));
  const gone = new Set(p.delete_nodes);
  return patch({
    nodes: [...new Set([...p.nodes.map((n) => n.id), ...p.delete_nodes])].flatMap((id) => nodes.get(id) ?? []).map(stored),
    delete_nodes: p.nodes.map((n) => n.id).filter((id) => !nodes.has(id)),
    edges: view.edges.filter(
      // The connections of a card disappear together with it.
      (e) => gone.has(e.from) || gone.has(e.to) || p.delete_edges.includes(e.id) || p.edges.some((c) => c.id === e.id),
    ),
    delete_edges: p.edges.map((e) => e.id).filter((id) => !edges.has(id)),
  });
}

/** What appeared between two states, for undoing what the server did by itself. */
export function added(before: BoardView, after: BoardView): BoardPatch {
  const nodes = new Set(before.nodes.map((n) => n.id));
  const edges = new Set(before.edges.map((e) => e.id));
  return patch({
    nodes: after.nodes.filter((n) => !nodes.has(n.id)).map(stored),
    edges: after.edges.filter((e) => !edges.has(e.id)),
  });
}

export const isEmpty = (p: BoardPatch) => !(p.nodes.length + p.edges.length + p.delete_nodes.length + p.delete_edges.length);

export type Size = { width: number; height: number };
export type Sizes = (id: string) => Size | undefined;
const sizeOf = (n: BoardNode, sizes: Sizes): Size => sizes(n.id) ?? { width: n.width ?? WIDTH, height: n.height ?? HEIGHT };

/** Positions inside a group count from its corner; this is the place on the whole board. */
export function placeOf(nodes: Map<string, BoardNode>, n: BoardNode): { x: number; y: number } {
  let { x, y } = n;
  let parent = n.parent_id ? nodes.get(n.parent_id) : undefined;
  for (let depth = 0; parent && depth < 50; depth++) {
    x += parent.x;
    y += parent.y;
    parent = parent.parent_id ? nodes.get(parent.parent_id) : undefined;
  }
  return { x, y };
}

const PADDING = 26;
const HEADER = 34;

/** Puts cards that share a parent into a new group around them. */
export function group(view: BoardView, ids: string[], title: string, sizes: Sizes): BoardPatch | undefined {
  const members = view.nodes.filter((n) => ids.includes(n.id));
  const first = members[0];
  if (members.length < 2 || !first || members.some((n) => (n.parent_id ?? null) !== (first.parent_id ?? null))) return undefined;
  const boxes = members.map((n) => ({ n, ...sizeOf(n, sizes) }));
  const left = Math.min(...boxes.map((b) => b.n.x)) - PADDING;
  const top = Math.min(...boxes.map((b) => b.n.y)) - PADDING - HEADER;
  const frame: BoardNode = {
    ...blank(view.board.id, "group", title, left, top),
    width: Math.max(...boxes.map((b) => b.n.x + b.width)) + PADDING - left,
    height: Math.max(...boxes.map((b) => b.n.y + b.height)) + PADDING - top,
    parent_id: first.parent_id,
  };
  return patch({ nodes: [frame, ...members.map((n) => ({ ...stored(n), parent_id: frame.id, x: n.x - left, y: n.y - top }))] });
}

/** Removes cards. What was in a removed group stays where it is. */
export function remove(view: BoardView, ids: string[]): BoardPatch {
  const nodes = new Map(view.nodes.map((n) => [n.id, n]));
  const gone = new Set(ids);
  const freed = view.nodes.filter((n) => !gone.has(n.id) && n.parent_id && gone.has(n.parent_id));
  return patch({
    nodes: freed.map((n) => {
      let parent = n.parent_id ? nodes.get(n.parent_id) : undefined;
      let { x, y } = n;
      while (parent && gone.has(parent.id)) {
        x += parent.x;
        y += parent.y;
        parent = parent.parent_id ? nodes.get(parent.parent_id) : undefined;
      }
      return { ...stored(n), x, y, parent_id: parent?.id ?? null };
    }),
    delete_nodes: ids.filter((id) => nodes.has(id)),
  });
}

/** Moves a card into the group it was dropped on, or out of the one it was dragged from. */
export function regroup(view: BoardView, id: string, at: { x: number; y: number }, sizes: Sizes): BoardNode | undefined {
  const nodes = new Map(view.nodes.map((n) => [n.id, n as BoardNode]));
  const card = nodes.get(id);
  if (!card) return undefined;
  const moved = { ...card, ...at };
  nodes.set(id, moved);
  const place = placeOf(nodes, moved);
  const size = sizeOf(card, sizes);
  const middle = { x: place.x + size.width / 2, y: place.y + size.height / 2 };
  const within = (child: BoardNode, ancestor: string): boolean => {
    for (let p = child.parent_id; p; p = nodes.get(p)?.parent_id) if (p === ancestor) return true;
    return false;
  };
  const target = [...nodes.values()]
    .filter((g) => g.node_type === "group" && g.id !== id && !within(g, id))
    .map((g) => ({ g, place: placeOf(nodes, g), size: sizeOf(g, sizes) }))
    .filter(({ place: p, size: s }) => middle.x > p.x && middle.x < p.x + s.width && middle.y > p.y && middle.y < p.y + s.height)
    // The innermost group is the smallest one.
    .sort((a, b) => a.size.width * a.size.height - b.size.width * b.size.height)[0];
  const parent = target?.g.id ?? null;
  if (parent === (card.parent_id ?? null)) return moved;
  return { ...moved, parent_id: parent, x: place.x - (target?.place.x ?? 0), y: place.y - (target?.place.y ?? 0) };
}

/** Orders the cards by their connections: sources first, conclusions last. Groups keep their insides. */
export function arrange(view: BoardView, sizes: Sizes): BoardPatch {
  const nodes = new Map(view.nodes.map((n) => [n.id, n as BoardNode]));
  const top = (id: string) => {
    let n = nodes.get(id);
    while (n?.parent_id && nodes.has(n.parent_id)) n = nodes.get(n.parent_id);
    return n?.id;
  };
  const g = new dagre.graphlib.Graph();
  g.setGraph({ rankdir: "TB", nodesep: 36, ranksep: 74, marginx: 0, marginy: 0 });
  g.setDefaultEdgeLabel(() => ({}));
  // Cards of one row keep the order that the person gave them.
  const outer = view.nodes.filter((n) => top(n.id) === n.id).sort((a, b) => a.x - b.x);
  for (const n of outer) g.setNode(n.id, { ...sizeOf(n, sizes) });
  for (const e of view.edges) {
    const [from, to] = [top(e.from), top(e.to)];
    // An edge points at what a card is based on, which belongs above it.
    if (from && to && from !== to) g.setEdge(to, from);
  }
  dagre.layout(g);
  return patch({
    nodes: outer.flatMap((n) => {
      const p = g.node(n.id);
      const [x, y] = [Math.round(p.x - p.width / 2), Math.round(p.y - p.height / 2)];
      return Math.abs(x - n.x) + Math.abs(y - n.y) < 1 ? [] : { ...stored(n), x, y };
    }),
  });
}

export function blank(board: string, node_type: NodeType, title: string, x: number, y: number): BoardNode {
  const now = new Date().toISOString();
  return {
    id: newId("card"),
    board_id: board,
    node_type,
    class: WRITABLE[node_type] ?? "annotation",
    title,
    body: "",
    x: Math.round(x),
    y: Math.round(y),
    data: null,
    created_by: "",
    created_at: now,
    updated_at: now,
  };
}

/** The place nearest to `at` where a new card covers no other. */
export function freePlace(
  view: BoardView,
  at: { x: number; y: number },
  sizes: Sizes = () => undefined,
): { x: number; y: number } {
  const GAP = 30;
  const outer = view.nodes.filter((n) => !n.parent_id).map((n) => ({ x: n.x, y: n.y, ...sizeOf(n, sizes) }));
  const free = (x: number, y: number) =>
    outer.every(
      (o) => x >= o.x + o.width + GAP || x + WIDTH + GAP <= o.x || y >= o.y + o.height + GAP || y + HEIGHT + GAP <= o.y,
    );
  const STEP = 40;
  for (let ring = 0; ring < 200; ring++) {
    const around: { x: number; y: number; far: number }[] = [];
    for (let i = -ring; i <= ring; i++)
      for (const [dx, dy] of [
        [i, ring],
        [i, -ring],
        [ring, i],
        [-ring, i],
      ] as const)
        around.push({ x: Math.round(at.x + dx * STEP), y: Math.round(at.y + dy * STEP), far: Math.hypot(dx, dy) });
    const found = around.sort((p, q) => p.far - q.far).find((p) => free(p.x, p.y));
    if (found) return { x: found.x, y: found.y };
  }
  return at;
}

/** The numbers both records have, which is what they can be compared by. */
export function comparable(a: NodeView, b: NodeView): string[] {
  const numbers = (n: NodeView) => [
    ...(typeof n.record?.value === "number" ? ["value"] : []),
    ...Object.entries(n.record?.attributes ?? {}).flatMap(([k, v]) => (typeof v === "number" ? k : [])),
  ];
  const second = new Set(numbers(b));
  return numbers(a).filter((k) => second.has(k));
}

export const isCalculation = (n: BoardNode) => n.node_type === "calculation";

export function edgeOf(board: string, from: string, to: string, e: Partial<BoardEdge>): BoardEdge {
  return {
    id: newId("thread"),
    board_id: board,
    from,
    to,
    relation: "refers_to",
    status: "unconfirmed",
    justification: "",
    created_by: "",
    created_at: new Date().toISOString(),
    ...e,
  };
}
