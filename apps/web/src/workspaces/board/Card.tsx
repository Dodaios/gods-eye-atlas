import {
  type Edge,
  EdgeLabelRenderer,
  type EdgeProps,
  getBezierPath,
  Handle,
  type Node,
  type NodeProps,
  NodeResizer,
  Position,
  useInternalNode,
} from "@xyflow/react";
import {
  Bot,
  Calculator,
  CircleHelp,
  Database,
  Eye,
  FileText,
  Lightbulb,
  type LucideIcon,
  MapPin,
  NotebookPen,
  Pin,
  RefreshCw,
  Scale,
  SearchCheck,
} from "lucide-react";
import { memo } from "react";
import type { BoardEdge, Comparison, NodeType, NodeView } from "../../data/schema";
import { useText } from "../../i18n";
import { readable } from "../../panels/words";

export type CardNode = Node<{ card: NodeView; dim: boolean; editable: boolean }, "card" | "frame">;
export type ThreadEdge = Edge<{ thread: BoardEdge; dim: boolean }, "thread">;

const ICONS: Partial<Record<NodeType, LucideIcon>> = {
  data_source: Database,
  calculation: Calculator,
  note: NotebookPen,
  question: CircleHelp,
  open_question: CircleHelp,
  hypothesis: Lightbulb,
  counterevidence: Scale,
  finding: SearchCheck,
  document: FileText,
  announcement: FileText,
  location: MapPin,
};

/** Written by a person, taken from a source, calculated, or worded by a model: the surface tells which. */
export function surface(n: NodeView): "paper" | "evidence" | "calculation" | "model" {
  if (n.class === "model_explanation") return "model";
  if (n.class === "calculation") return "calculation";
  if (n.class === "original_evidence" || n.class === "observation") return "evidence";
  return "paper";
}

const SIDES = [Position.Top, Position.Right, Position.Bottom, Position.Left];

export const Card = memo(function Card({ data: { card, dim, editable }, selected }: NodeProps<CardNode>) {
  const { t, name, number, full } = useText();
  const Icon = card.class === "model_explanation" ? Bot : (ICONS[card.node_type] ?? Eye);
  const r = card.record;
  return (
    <div className={`card ${surface(card)} ${selected ? "selected" : ""} ${dim ? "dim" : ""} type-${card.node_type}`}>
      {SIDES.map((side) => (
        <Handle key={side} id={side} type="source" position={side} isConnectable={editable} />
      ))}
      <header>
        <Icon size={13} aria-hidden="true" />
        <span>{name("nodeType", card.node_type, readable(card.node_type))}</span>
        {card.class !== "annotation" && card.node_type !== "data_source" && (
          <em>{name("evidence", card.class, readable(card.class))}</em>
        )}
      </header>
      <h3>{card.not_shared ? t("board.notShared") : card.title}</h3>
      {r && (
        <>
          {typeof r.value === "number" && (
            <p className="card-value">
              {number(r.value, 2)} <span>{r.unit}</span>
            </p>
          )}
          <p className="card-meta">{full(r.event_time)}</p>
        </>
      )}
      {card.node_type === "calculation" && <Calculated data={card.data as Comparison | undefined} />}
      {card.body && <p className="card-body">{card.body}</p>}
      {(card.outdated || card.withdrawn) && (
        <p className="card-notice">
          <RefreshCw size={12} aria-hidden="true" /> {t(card.withdrawn ? "board.withdrawn" : "board.outdated")}
        </p>
      )}
    </div>
  );
});

function Calculated({ data: c }: { data?: Comparison }) {
  const { number } = useText();
  if (!c?.left) return null;
  return (
    <p className="card-value">
      {number(c.difference, 2)} <span>{c.unit}</span>
      <small>
        {number(c.left.value, 2)} − {number(c.right.value, 2)}
      </small>
    </p>
  );
}

export const Frame = memo(function Frame({ data: { card, dim, editable }, selected }: NodeProps<CardNode>) {
  return (
    <div className={`frame ${selected ? "selected" : ""} ${dim ? "dim" : ""}`}>
      <NodeResizer isVisible={selected && editable} minWidth={200} minHeight={120} />
      <h3>
        <Pin size={13} aria-hidden="true" /> {card.title}
      </h3>
      {card.body && <p>{card.body}</p>}
    </div>
  );
});

type Box = { x: number; y: number; w: number; h: number };
type End = { x: number; y: number; side: Position };

/** Leaves a card at the side that faces the other one, so threads never cross their own cards. */
export function ends(a: Box, b: Box): [End, End] {
  const middle = (r: Box) => ({ x: r.x + r.w / 2, y: r.y + r.h / 2 });
  const [p, q] = [middle(a), middle(b)];
  const sideways = Math.abs(p.x - q.x) / (a.w + b.w) > Math.abs(p.y - q.y) / (a.h + b.h);
  const end = (r: Box, towards: boolean): End => {
    const m = middle(r);
    if (sideways) return { x: towards ? r.x + r.w : r.x, y: m.y, side: towards ? Position.Right : Position.Left };
    return { x: m.x, y: towards ? r.y + r.h : r.y, side: towards ? Position.Bottom : Position.Top };
  };
  const forward = sideways ? q.x > p.x : q.y > p.y;
  return [end(a, forward), end(b, !forward)];
}

export const Thread = memo(function Thread({ id, source, target, data, selected }: EdgeProps<ThreadEdge>) {
  const { name } = useText();
  const from = useInternalNode(source);
  const to = useInternalNode(target);
  if (!from || !to || !data) return null;
  const box = (n: typeof from): Box => ({
    x: n.internals.positionAbsolute.x,
    y: n.internals.positionAbsolute.y,
    w: n.measured.width ?? 0,
    h: n.measured.height ?? 0,
  });
  const [a, b] = ends(box(from), box(to));
  const [path, x, y] = getBezierPath({
    sourceX: a.x,
    sourceY: a.y,
    sourcePosition: a.side,
    targetX: b.x,
    targetY: b.y,
    targetPosition: b.side,
    curvature: 0.18,
  });
  const { relation, status } = data.thread;
  // Where a card comes from is written on the card as well, so this name appears only when asked for.
  const named = relation !== "originates_from" || selected;
  return (
    <g className={`thread ${status} ${selected ? "selected" : ""} ${data.dim ? "dim" : ""}`}>
      <path d={path} className="reach" />
      <path id={id} d={path} className="line" />
      <circle cx={b.x} cy={b.y} r={3} />
      {named && (
        <EdgeLabelRenderer>
          <span
            className={`thread-name ${status} ${selected ? "selected" : ""} ${data.dim ? "dim" : ""}`}
            style={{ transform: `translate(-50%, -50%) translate(${x}px, ${y}px)` }}
          >
            {name("relation", relation, readable(relation))}
          </span>
        </EdgeLabelRenderer>
      )}
    </g>
  );
});
