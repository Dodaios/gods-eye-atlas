import "@xyflow/react/dist/base.css";
import { useQueries } from "@tanstack/react-query";
import {
  Controls,
  type Edge,
  type EdgeProps,
  Handle,
  type InternalNode,
  type Node,
  type NodeProps,
  Position,
  ReactFlow,
  ReactFlowProvider,
  useInternalNode,
  useNodesState,
  useReactFlow,
} from "@xyflow/react";
import { memo, useEffect, useMemo, useState } from "react";
import type { BoardView, NodeView } from "../data/schema";
import { boards, useBoards } from "../data/work";
import { useText } from "../i18n";
import { readable } from "../panels/words";
import { Button, Choice, Empty, Facts, Field, Problem, Scroller } from "../ui";
import { surface } from "./board/Card";
import { type Entry, filtered, type GraphFilter, type Knowledge, type Link, layout, merge, radius } from "./graphModel";

type DotNode = Node<{ entry: Entry; faded: boolean }, "dot">;
type LineEdge = Edge<{ link: Link; faded: boolean; named: boolean }, "line">;

const Dot = memo(function Dot({ data: { entry, faded }, selected }: NodeProps<DotNode>) {
  const r = radius(entry);
  const look = surface((entry.cards[0] as Entry["cards"][number]).card);
  return (
    <div className={`dot ${look} ${selected ? "selected" : ""} ${faded ? "dim" : ""}`} style={{ width: r * 2, height: r * 2 }}>
      <Handle type="source" position={Position.Top} isConnectable={false} />
      <Handle type="target" position={Position.Top} isConnectable={false} />
      <span>{entry.title}</span>
    </div>
  );
});

const Line = memo(function Line({ source, target, data }: EdgeProps<LineEdge>) {
  const { name } = useText();
  const [a, b] = [useInternalNode<DotNode>(source), useInternalNode<DotNode>(target)];
  if (!a || !b || !data) return null;
  const middle = (n: InternalNode<DotNode>) => {
    const r = radius(n.data.entry);
    return { x: n.internals.positionAbsolute.x + r, y: n.internals.positionAbsolute.y + r, r };
  };
  const [p, q] = [middle(a), middle(b)];
  const length = Math.hypot(q.x - p.x, q.y - p.y) || 1;
  const [ux, uy] = [(q.x - p.x) / length, (q.y - p.y) / length];
  // The line ends at the rim, where the arrow tells its direction.
  const tip = { x: q.x - ux * (q.r + 3), y: q.y - uy * (q.r + 3) };
  const wing = (side: number) => `${tip.x - ux * 7 + uy * side * 3.5},${tip.y - uy * 7 - ux * side * 3.5}`;
  const { relation, status } = data.link;
  return (
    <g className={`thread ${status} ${data.faded ? "dim" : ""} ${data.named ? "selected" : ""}`}>
      <path className="line" d={`M${p.x + ux * p.r},${p.y + uy * p.r}L${tip.x},${tip.y}`} />
      <polygon points={`${tip.x},${tip.y} ${wing(1)} ${wing(-1)}`} />
      {data.named && (
        <text x={(p.x + q.x) / 2} y={(p.y + q.y) / 2 - 4} textAnchor="middle">
          {name("relation", relation, readable(relation))}
        </text>
      )}
    </g>
  );
});

const nodeTypes = { dot: Dot };
const edgeTypes = { line: Line };

export function GraphWorkspace() {
  return (
    <ReactFlowProvider>
      <GraphPage />
    </ReactFlowProvider>
  );
}

function GraphPage() {
  const { t, name } = useText();
  const list = useBoards();
  const all = useQueries({
    queries: (list.data ?? []).map((b) => ({ queryKey: ["board", b.id], queryFn: () => boards.get(b.id) })),
    combine: (r) => ({
      views: r.flatMap((q) => (q.data as BoardView | undefined) ?? []),
      waiting: r.some((q) => q.isPending),
      error: r.find((q) => q.error)?.error,
    }),
  });
  const [filter, setFilter] = useState<GraphFilter>({ board: "", type: "", status: "", steps: 1 });
  const [chosen, setChosen] = useState<string>();
  const [look, setLook] = useState<"graph" | "table">("graph");
  const knowledge = useMemo(() => merge(all.views), [all.views]);
  const shown = useMemo(() => filtered(knowledge, filter), [knowledge, filter]);
  const entry = knowledge.entries.find((e) => e.id === chosen);
  const types = [...new Set(knowledge.entries.map((e) => e.type))].sort();
  const statuses = [...new Set(knowledge.links.map((l) => l.status))].sort();
  if (list.error ?? all.error) return <Problem error={list.error ?? all.error} retry={() => list.refetch()} />;
  if (list.isPending || all.waiting) return <div className="map-wait">{t("loading")} …</div>;
  if (!knowledge.entries.length) {
    return (
      <div className="page">
        <h1>{t("nav.graph")}</h1>
        <Empty title={t("graph.none")}>
          <p>{t("graph.noneHelp")}</p>
          <a href="#/board">{t("nav.board")}</a>
        </Empty>
      </div>
    );
  }
  return (
    <div className="board">
      <div className="toolbar wraps">
        <h1>{t("nav.graph")}</h1>
        <select
          aria-label={t("graph.project")}
          value={filter.board}
          onChange={(e) => setFilter({ ...filter, board: e.target.value })}
        >
          <option value="">{t("graph.allProjects")}</option>
          {list.data?.map((b) => (
            <option key={b.id} value={b.id}>
              {b.title}
            </option>
          ))}
        </select>
        <select
          aria-label={t("board.cardType")}
          value={filter.type}
          onChange={(e) => setFilter({ ...filter, type: e.target.value })}
        >
          <option value="">{t("graph.allTypes")}</option>
          {types.map((k) => (
            <option key={k} value={k}>
              {name("nodeType", k, readable(k))}
            </option>
          ))}
        </select>
        <select
          aria-label={t("board.status")}
          value={filter.status}
          onChange={(e) => setFilter({ ...filter, status: e.target.value })}
        >
          <option value="">{t("graph.allStatuses")}</option>
          {statuses.map((s) => (
            <option key={s} value={s}>
              {name("status", s, readable(s))}
            </option>
          ))}
        </select>
        {filter.near && <Button onClick={() => setFilter({ ...filter, near: undefined })}>{t("graph.whole")}</Button>}
        <span className="saving">{t("graph.count", { n: shown.entries.length, m: shown.links.length })}</span>
        <Choice
          label={t("graph.look")}
          value={look}
          onChange={setLook}
          options={[
            { value: "graph", label: t("graph.graph") },
            { value: "table", label: t("chart.table") },
          ]}
        />
      </div>
      <div className="board-canvas">
        {look === "graph" ? (
          <Drawing knowledge={shown} chosen={chosen} onChoose={setChosen} />
        ) : (
          <LinkTable knowledge={shown} onChoose={setChosen} />
        )}
      </div>
      {/* biome-ignore lint/a11y/noNoninteractiveTabindex: it scrolls, and the key has nothing else to focus */}
      <aside className="side right" aria-label={t("board.details")} tabIndex={0}>
        {entry ? (
          <EntryDetails
            entry={entry}
            knowledge={knowledge}
            steps={filter.near === entry.id ? filter.steps : 0}
            onChoose={setChosen}
            onNear={(steps) => setFilter({ ...filter, near: steps ? entry.id : undefined, steps: steps || 1 })}
          />
        ) : (
          <div className="detail">
            <h2>{t("graph.title")}</h2>
            <p className="quiet">{t("graph.help")}</p>
            <ul className="graph-key">
              {(["evidence", "calculation", "paper", "model"] as const).map((s) => (
                <li key={s}>
                  <i className={`dot ${s}`} /> {t(`surface.${s}`)}
                </li>
              ))}
            </ul>
            <ul className="graph-key">
              {(["verified", "unconfirmed", "contradictory", "outdated"] as const).map((s) => (
                <li key={s}>
                  <svg width="30" height="8" className={`thread ${s}`} aria-hidden="true">
                    <path className="line" d="M0 4H30" />
                  </svg>
                  {name("status", s, readable(s))}
                </li>
              ))}
            </ul>
          </div>
        )}
      </aside>
    </div>
  );
}

function Drawing({ knowledge, chosen, onChoose }: { knowledge: Knowledge; chosen?: string; onChoose: (id?: string) => void }) {
  const { t } = useText();
  const flow = useReactFlow();
  const places = useMemo(() => layout(knowledge), [knowledge]);
  const near = useMemo(() => {
    if (!chosen) return undefined;
    const ids = new Set([chosen]);
    for (const l of knowledge.links) if (l.from === chosen || l.to === chosen) ids.add(l.from).add(l.to);
    return ids;
  }, [knowledge, chosen]);
  const [nodes, setNodes] = useNodesState<DotNode>([]);
  useEffect(() => {
    setNodes((old) => {
      const moved = new Map(old.map((n) => [n.id, n]));
      return knowledge.entries.map((e): DotNode => {
        const p = places.get(e.id) ?? { x: 0, y: 0 };
        const r = radius(e);
        return {
          id: e.id,
          type: "dot",
          position: { x: p.x - r, y: p.y - r },
          measured: moved.get(e.id)?.measured,
          data: { entry: e, faded: Boolean(near && !near.has(e.id)) },
          selected: e.id === chosen,
          ariaLabel: e.title,
        } as DotNode;
      });
    });
  }, [knowledge, places, near, chosen, setNodes]);
  // biome-ignore lint/correctness/useExhaustiveDependencies: another selection of entries is looked at as a whole
  useEffect(() => {
    const timer = setTimeout(() => flow.fitView({ padding: "18%", maxZoom: 1.3, duration: 250 }), 80);
    return () => clearTimeout(timer);
  }, [knowledge, flow]);
  const edges = knowledge.links.map((l): LineEdge => {
    const mine = l.from === chosen || l.to === chosen;
    return {
      id: l.id,
      type: "line",
      source: l.from,
      target: l.to,
      focusable: false,
      data: { link: l, faded: Boolean(chosen && !mine), named: mine },
    };
  });
  return (
    <ReactFlow<DotNode, LineEdge>
      nodes={nodes}
      edges={edges}
      nodeTypes={nodeTypes}
      edgeTypes={edgeTypes}
      onNodesChange={(c) => setNodes((all) => c.applyTo(all))}
      onNodeClick={(_, n) => onChoose(n.id)}
      onPaneClick={() => onChoose(undefined)}
      nodesConnectable={false}
      deleteKeyCode={null}
      minZoom={0.1}
      maxZoom={2.5}
      onlyRenderVisibleElements={knowledge.entries.length > 300}
      forceColorMode="dark"
      aria-label={t("nav.graph")}
    >
      <Controls showInteractive={false} position="bottom-left" aria-label={t("board.zoom")} />
    </ReactFlow>
  );
}

function LinkTable({ knowledge, onChoose }: { knowledge: Knowledge; onChoose: (id: string) => void }) {
  const { t, name } = useText();
  const title = new Map(knowledge.entries.map((e) => [e.id, e.title]));
  const cell = (id: string) => (
    <button type="button" className="link" onClick={() => onChoose(id)}>
      {title.get(id)}
    </button>
  );
  return (
    <Scroller label={t("nav.graph")} className="full">
      <table>
        <thead>
          <tr>
            <th>{t("board.from")}</th>
            <th>{t("board.relation")}</th>
            <th>{t("board.to")}</th>
            <th>{t("board.status")}</th>
            <th>{t("board.reason")}</th>
          </tr>
        </thead>
        <tbody>
          {knowledge.links.map((l) => (
            <tr key={l.id}>
              <td>{cell(l.from)}</td>
              <td>{name("relation", l.relation, readable(l.relation))}</td>
              <td>{cell(l.to)}</td>
              <td>
                <span className={`status-word ${l.status}`}>{name("status", l.status, readable(l.status))}</span>
              </td>
              <td>{l.justification}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </Scroller>
  );
}

function EntryDetails({
  entry,
  knowledge,
  steps,
  onChoose,
  onNear,
}: {
  entry: Entry;
  knowledge: Knowledge;
  steps: number;
  onChoose: (id: string) => void;
  onNear: (steps: number) => void;
}) {
  const { t, name, full, number } = useText();
  const links = knowledge.links.filter((l) => l.from === entry.id || l.to === entry.id);
  const title = (id: string) => knowledge.entries.find((e) => e.id === id)?.title ?? "";
  const card = entry.cards[0]?.card as NodeView;
  const r = card.record;
  return (
    <div className="detail">
      <p className="quiet">{name("nodeType", entry.type, readable(entry.type))}</p>
      <h2>{entry.title}</h2>
      {card.body && <p className="long">{card.body}</p>}
      <Facts
        rows={[
          [t("board.evidence"), name("evidence", card.class, readable(card.class))],
          [t("record.time"), r && full(r.event_time)],
          [t("record.values"), typeof r?.value === "number" && `${number(r.value, 2)} ${r.unit ?? ""}`],
          [t("record.revision"), card.record_revision ? String(card.record_revision) : undefined],
        ]}
      />
      <Field label={t("graph.near")}>
        {(id) => (
          <select id={id} value={steps} onChange={(e) => onNear(Number(e.target.value))}>
            <option value={0}>{t("graph.nearAll")}</option>
            {[1, 2, 3].map((n) => (
              <option key={n} value={n}>
                {t("graph.steps", { n })}
              </option>
            ))}
          </select>
        )}
      </Field>
      <section>
        <h3>{t("board.threads")}</h3>
        <ul className="plain-list">
          {links.map((l) => (
            <li key={l.id}>
              <button type="button" onClick={() => onChoose(l.from === entry.id ? l.to : l.from)}>
                <span className={`status-word ${l.status}`}>{name("relation", l.relation, readable(l.relation))}</span>{" "}
                {l.from === entry.id ? "→" : "←"} {title(l.from === entry.id ? l.to : l.from)}
                <small>{l.justification}</small>
              </button>
            </li>
          ))}
        </ul>
      </section>
      <section>
        <h3>{t("graph.appears")}</h3>
        <ul className="plain-list">
          {[...new Map(entry.cards.map((c) => [c.board, c.boardTitle]))].map(([id, text]) => (
            <li key={id}>
              <a href={`#/board/${encodeURIComponent(id)}`}>{text}</a>
            </li>
          ))}
        </ul>
      </section>
    </div>
  );
}
