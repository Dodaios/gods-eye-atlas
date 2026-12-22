import { forceCollide, forceLink, forceManyBody, forceSimulation, forceX, forceY, type SimulationNodeDatum } from "d3-force";
import type { BoardView, EvidenceStatus, NodeType, NodeView, Relation } from "../data/schema";

/** One thing that is known, wherever it appears: the same record on two boards is one entry. */
export type Entry = {
  id: string;
  type: NodeType;
  title: string;
  /** The card on each board it appears on. */
  cards: { board: string; boardTitle: string; card: NodeView }[];
  degree: number;
};
export type Link = {
  id: string;
  from: string;
  to: string;
  relation: Relation;
  status: EvidenceStatus;
  board: string;
  justification: string;
};
export type Knowledge = { entries: Entry[]; links: Link[] };

export function identity(n: NodeView): string {
  // Another version of a record says something else, so it is another entry.
  if (n.record_id) return `record:${n.record_id}@${n.record_revision ?? 1}`;
  if (n.node_type === "data_source" && n.source_id) return `source:${n.source_id}`;
  return n.id;
}

export function merge(views: BoardView[]): Knowledge {
  const entries = new Map<string, Entry>();
  const links = new Map<string, Link>();
  for (const v of views) {
    const names = new Map<string, string>();
    for (const n of v.nodes) {
      // A group orders a board; it states nothing about the world.
      if (n.node_type === "group") continue;
      const id = identity(n);
      names.set(n.id, id);
      const e = entries.get(id) ?? { id, type: n.node_type, title: n.title, cards: [], degree: 0 };
      e.cards.push({ board: v.board.id, boardTitle: v.board.title, card: n });
      entries.set(id, e);
    }
    for (const e of v.edges) {
      const [from, to] = [names.get(e.from), names.get(e.to)];
      if (!from || !to || from === to) continue;
      const id = `${from}|${e.relation}|${to}|${e.status}`;
      if (links.has(id)) continue;
      links.set(id, { id, from, to, relation: e.relation, status: e.status, board: v.board.id, justification: e.justification });
      for (const end of [from, to]) (entries.get(end) as Entry).degree++;
    }
  }
  return { entries: [...entries.values()], links: [...links.values()] };
}

export type GraphFilter = { board: string; type: string; status: string; near?: string; steps: number };

export function filtered({ entries, links }: Knowledge, f: GraphFilter): Knowledge {
  let kept = entries.filter(
    (e) => (!f.board || e.cards.some((c) => c.board === f.board)) && (!f.type || e.type === f.type || e.id === f.near),
  );
  let ids = new Set(kept.map((e) => e.id));
  let lines = links.filter((l) => ids.has(l.from) && ids.has(l.to) && (!f.status || l.status === f.status));
  if (f.near && ids.has(f.near)) {
    const reached = new Set([f.near]);
    for (let i = 0; i < f.steps; i++) {
      const edge = lines.filter((l) => reached.has(l.from) || reached.has(l.to));
      for (const l of edge) reached.add(l.from).add(l.to);
    }
    kept = kept.filter((e) => reached.has(e.id));
    ids = reached;
    lines = lines.filter((l) => ids.has(l.from) && ids.has(l.to));
  }
  return { entries: kept, links: lines };
}

export const radius = (e: Entry) => Math.min(26, 9 + Math.sqrt(e.degree) * 3);

/** Places connected entries near each other. The result is the same every time for the same input. */
export function layout({ entries, links }: Knowledge): Map<string, { x: number; y: number }> {
  type P = SimulationNodeDatum & { id: string; r: number };
  const points: P[] = entries.map((e) => ({ id: e.id, r: radius(e) }));
  const simulation = forceSimulation(points)
    .force(
      "link",
      forceLink<P, { source: string | P; target: string | P }>(links.map((l) => ({ source: l.from, target: l.to })))
        .id((p) => p.id)
        .distance(130)
        .strength(0.5),
    )
    .force("charge", forceManyBody().strength(-420).distanceMax(900))
    // Room for the name under each entry.
    .force(
      "collide",
      forceCollide<P>((p) => p.r + 42),
    )
    .force("x", forceX(0).strength(0.05))
    .force("y", forceY(0).strength(0.08))
    .stop();
  const rounds = points.length > 800 ? 120 : 300;
  for (let i = 0; i < rounds; i++) simulation.tick();
  return new Map(points.map((p) => [p.id, { x: p.x ?? 0, y: p.y ?? 0 }]));
}
