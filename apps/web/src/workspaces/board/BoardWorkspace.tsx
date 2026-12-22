import "@xyflow/react/dist/base.css";
import {
  Background,
  type Connection,
  ConnectionMode,
  Controls,
  MarkerType,
  type NodeChangeset,
  ReactFlow,
  ReactFlowProvider,
  SelectionMode,
  useNodesState,
  useReactFlow,
} from "@xyflow/react";
import {
  ArrowLeft,
  Download,
  Group,
  LayoutDashboard,
  Map as MapIcon,
  Pencil,
  Plus,
  Redo2,
  Scale,
  Search,
  Spline,
  Trash2,
  Undo2,
} from "lucide-react";
import { lazy, Suspense, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useStore } from "../../app/store";
import { useSubPath, useWork } from "../../app/work";
import type { BoardEdge, BoardNode, BoardView, EvidenceStatus, ExportFormat, NodeType, NodeView } from "../../data/schema";
import { boards, useBoards, useChange, useMay } from "../../data/work";
import { useText } from "../../i18n";
import { readable } from "../../panels/words";
import { Ago, Button, Empty, Field, Menu, Problem } from "../../ui";
import { Card, type CardNode, Frame, Thread, type ThreadEdge } from "./Card";
import { CompareDialog, ConnectDialog, TextDialog } from "./Dialogs";
import { CardInspector, positionOf, ThreadInspector } from "./Inspector";
import {
  arrange,
  blank,
  comparable,
  edgeOf,
  freePlace,
  group,
  patch,
  placeOf,
  regroup,
  remove,
  type Sizes,
  stored,
  WRITABLE,
} from "./model";
import { type BoardEditor, useBoardEditor } from "./useBoardEditor";

const BoardMap = lazy(() => import("./BoardMap"));

export function BoardWorkspace() {
  const [id, open] = useSubPath("board");
  const set = useWork((s) => s.set);
  useEffect(() => {
    if (id) set({ boardId: id });
  }, [id, set]);
  if (!id) return <BoardList onOpen={open} />;
  return (
    <ReactFlowProvider key={id}>
      <OpenBoard id={id} onClose={() => open()} />
    </ReactFlowProvider>
  );
}

function BoardList({ onOpen }: { onOpen: (id: string) => void }) {
  const { t } = useText();
  const list = useBoards();
  const editable = useMay("BoardsWrite");
  const [asking, setAsking] = useState(false);
  const create = useChange((b: { title: string; text: string }) => boards.create(b.title, b.text), "boards");
  return (
    <div className="page">
      <header className="page-head">
        <div>
          <h1>{t("nav.board")}</h1>
          <p className="quiet">{t("board.intro")}</p>
        </div>
        {editable && (
          <Button look="main" icon={<Plus size={15} />} onClick={() => setAsking(true)}>
            {t("board.new")}
          </Button>
        )}
      </header>
      {list.error && <Problem error={list.error} retry={() => list.refetch()} />}
      {create.error && <Problem error={create.error} />}
      {list.data?.length === 0 && <Empty title={t("board.none")}>{editable && t("board.noneHelp")}</Empty>}
      <ul className="rows">
        {list.data?.map((b) => (
          <li key={b.id}>
            <a href={`#/board/${encodeURIComponent(b.id)}`}>
              <b>{b.title}</b>
              {b.description && <span>{b.description}</span>}
              <small>
                <Ago at={b.updated_at} />
              </small>
            </a>
          </li>
        ))}
      </ul>
      {asking && (
        <TextDialog
          title={t("board.new")}
          button={t("board.create")}
          secondLabel={t("board.about")}
          second=""
          onClose={() => setAsking(false)}
          onDone={(title, text) => create.mutate({ title, text }, { onSuccess: (b) => onOpen(b.id) })}
        />
      )}
    </div>
  );
}

function OpenBoard({ id, onClose }: { id: string; onClose: () => void }) {
  const { t } = useText();
  const editor = useBoardEditor(id);
  if (editor.query.isPending) return <div className="map-wait">{t("loading")} …</div>;
  if (!editor.view) {
    return (
      <div className="page">
        <Problem error={editor.query.error ?? t("board.gone")} retry={() => editor.query.refetch()} />
        <Button onClick={onClose}>{t("board.all")}</Button>
      </div>
    );
  }
  return <Canvas editor={editor} view={editor.view} onClose={onClose} />;
}

const nodeTypes = { card: Card, frame: Frame };
const edgeTypes = { thread: Thread };
type Filter = { text: string; type: NodeType | ""; status: EvidenceStatus | "" };
type Asking =
  | { what: "connect"; from: string; to: string; thread?: BoardEdge }
  | { what: "compare"; left: NodeView; right: NodeView }
  | { what: "rename" | "group" }
  | undefined;

const typing = (e: KeyboardEvent) => /^(INPUT|TEXTAREA|SELECT)$/.test((e.target as Element).tagName);

function Canvas({ editor, view, onClose }: { editor: BoardEditor; view: BoardView; onClose: () => void }) {
  const text = useText();
  const { t, name } = text;
  const flow = useReactFlow<CardNode, ThreadEdge>();
  const editable = useMay("BoardsWrite");
  const beside = useWork((s) => s.mapBeside);
  const setWork = useWork((s) => s.set);
  const { selection, select, flyTo } = useStore();
  const [nodes, setNodes] = useNodesState<CardNode>([]);
  const [thread, setThread] = useState<string>();
  const [filter, setFilter] = useState<Filter>({ text: "", type: "", status: "" });
  const [asking, setAsking] = useState<Asking>();
  const removeBoard = useChange((id: string) => boards.remove(id), "boards");
  const board = view.board.id;
  const { change, perform, undo, redo } = editor;

  const matches = useMemo(() => {
    const words = filter.text.trim().toLocaleLowerCase();
    if (!words && !filter.type && !filter.status) return undefined;
    const linked = new Set(view.edges.filter((e) => !filter.status || e.status === filter.status).flatMap((e) => [e.from, e.to]));
    return new Set(
      view.nodes
        .filter(
          (n) =>
            (!words || `${n.title} ${n.body ?? ""}`.toLocaleLowerCase().includes(words)) &&
            (!filter.type || n.node_type === filter.type) &&
            (!filter.status || linked.has(n.id)),
        )
        .map((n) => n.id),
    );
  }, [view, filter]);

  // The board is the truth; the drawing keeps only sizes and what is selected.
  useEffect(() => {
    setNodes((old) => {
      const before = new Map(old.map((n) => [n.id, n]));
      // A group has to come before its members.
      const depth = (n: NodeView): number => {
        const parent = n.parent_id ? view.nodes.find((p) => p.id === n.parent_id) : undefined;
        return parent ? 1 + depth(parent) : 0;
      };
      return [...view.nodes]
        .sort((a, b) => depth(a) - depth(b) || Number(b.node_type === "group") - Number(a.node_type === "group"))
        .map((n): CardNode => {
          const o = before.get(n.id);
          const frame = n.node_type === "group";
          return {
            ...(o && !frame ? { measured: o.measured } : {}),
            id: n.id,
            type: frame ? "frame" : "card",
            position: { x: n.x, y: n.y },
            data: { card: n, dim: Boolean(matches && !matches.has(n.id)), editable },
            ariaLabel: `${name("nodeType", n.node_type, readable(n.node_type))}: ${n.title}`,
            ...(n.parent_id ? { parentId: n.parent_id } : {}),
            ...(frame ? { width: n.width ?? 300, height: n.height ?? 200, zIndex: -1 } : {}),
            selected: o?.selected ?? false,
          };
        });
    });
  }, [view, matches, editable, setNodes, name]);

  const edges = useMemo(
    () =>
      view.edges.map(
        (e): ThreadEdge => ({
          id: e.id,
          type: "thread",
          source: e.from,
          target: e.to,
          selected: e.id === thread,
          data: { thread: e, dim: Boolean(matches && !(matches.has(e.from) && matches.has(e.to))) },
          ariaLabel: name("relation", e.relation, readable(e.relation)),
          markerEnd: { type: MarkerType.Arrow },
        }),
      ),
    [view.edges, matches, thread, name],
  );

  const sizes: Sizes = useCallback(
    (id) => {
      const m = flow.getInternalNode(id)?.measured;
      return m?.width && m.height ? { width: m.width, height: m.height } : undefined;
    },
    [flow],
  );
  const cards = useMemo(() => new Map(view.nodes.map((n) => [n.id, n])), [view.nodes]);
  const chosen = nodes.filter((n) => n.selected).flatMap((n) => cards.get(n.id) ?? []);
  const single = chosen.length === 1 ? chosen[0] : undefined;
  const openThread = view.edges.find((e) => e.id === thread);

  const choose = useCallback(
    (ids: string[]) => {
      setThread(undefined);
      setNodes((all) => all.map((n) => (n.selected === ids.includes(n.id) ? n : { ...n, selected: ids.includes(n.id) })));
    },
    [setNodes],
  );
  const reveal = useCallback(
    (id: string) => {
      choose([id]);
      flow.fitView({ nodes: [{ id }], maxZoom: Math.max(flow.getZoom(), 0.9), duration: 300 });
    },
    [choose, flow],
  );

  // What is chosen on the map is shown here, and the other way round.
  const known = useRef<string>(undefined);
  useEffect(() => {
    if (selection?.type !== "record" || known.current === selection.id) return;
    known.current = selection.id;
    const card = view.nodes.findLast((n) => n.record_id === selection.id);
    if (card) reveal(card.id);
  }, [selection, view.nodes, reveal]);

  const moved = (dropped: CardNode[]) => {
    let next: BoardView = view;
    const changed = new Map<string, BoardNode>();
    for (const d of dropped) {
      const n = regroup(next, d.id, { x: Math.round(d.position.x), y: Math.round(d.position.y) }, sizes);
      if (!n) continue;
      changed.set(n.id, stored(n as NodeView));
      next = { ...next, nodes: next.nodes.map((o) => (o.id === n.id ? { ...o, ...n } : o)) };
    }
    const real = [...changed.values()].filter((n) => {
      const o = cards.get(n.id);
      return !o || o.x !== n.x || o.y !== n.y || (o.parent_id ?? null) !== (n.parent_id ?? null);
    });
    change(patch({ nodes: real }));
  };

  const middle = () => {
    const pane = document.querySelector(".board-canvas")?.getBoundingClientRect();
    if (!pane) return { x: 0, y: 0 };
    return flow.screenToFlowPosition({ x: pane.x + pane.width / 2 - 120, y: pane.y + pane.height / 3 });
  };
  const add = (type: NodeType) => {
    const at = freePlace(view, middle(), sizes);
    const card = blank(board, type, t("board.untitled"), at.x, at.y);
    change(patch({ nodes: [card] }));
    requestAnimationFrame(() => requestAnimationFrame(() => choose([card.id])));
  };
  const removeChosen = () => {
    if (thread) {
      change(patch({ delete_edges: [thread] }));
      setThread(undefined);
    } else if (chosen.length)
      change(
        remove(
          view,
          chosen.map((n) => n.id),
        ),
      );
  };

  const keys = useRef<(e: KeyboardEvent) => void>(undefined);
  keys.current = (e) => {
    if (typing(e) || document.querySelector("dialog[open]")) return;
    const command = e.ctrlKey || e.metaKey;
    if (command && e.key.toLowerCase() === "z") {
      e.preventDefault();
      (e.shiftKey ? redo : undo)?.();
    } else if (command && e.key.toLowerCase() === "y") {
      e.preventDefault();
      redo?.();
    } else if (editable && (e.key === "Delete" || e.key === "Backspace")) {
      e.preventDefault();
      removeChosen();
    } else if (command && e.key.toLowerCase() === "a") {
      e.preventDefault();
      choose(view.nodes.map((n) => n.id));
    }
  };
  useEffect(() => {
    const listen = (e: KeyboardEvent) => keys.current?.(e);
    addEventListener("keydown", listen);
    return () => removeEventListener("keydown", listen);
  }, []);

  const [first, second] = chosen;
  const pair = chosen.length === 2 && first && second ? { left: first, right: second } : undefined;
  const showMap = () => {
    setWork({ mapBeside: !beside });
    const pane = document.querySelector(".board-canvas");
    if (!pane) return;
    // The cards move into the part of the board that the map leaves them, once that part has its size.
    const before = pane.clientWidth;
    const watch = new ResizeObserver(() => {
      if (pane.clientWidth === before) return;
      watch.disconnect();
      setTimeout(() => flow.fitView({ duration: 300, maxZoom: 1.1, padding: "12%" }), 50);
    });
    watch.observe(pane);
  };
  const canCompare = pair && comparable(pair.left, pair.right).length > 0;
  const types = [...new Set(view.nodes.map((n) => n.node_type))].sort();
  const statuses = [...new Set(view.edges.map((e) => e.status))].sort();

  return (
    <div className={`board ${beside ? "beside" : ""}`}>
      <div className="toolbar" role="toolbar" aria-label={t("nav.board")}>
        <Button
          look="quiet"
          icon={<ArrowLeft size={16} />}
          aria-label={t("board.all")}
          title={t("board.all")}
          onClick={onClose}
        />
        <h1 title={view.board.description}>{view.board.title}</h1>
        {editable && (
          <>
            <Menu label={t("board.add")} icon={<Plus size={15} />}>
              {(Object.keys(WRITABLE) as NodeType[]).map((k) => (
                <button key={k} type="button" onClick={() => add(k)}>
                  {name("nodeType", k, readable(k))}
                </button>
              ))}
              <p className="quiet">{t("board.addHelp")}</p>
            </Menu>
            <Button
              icon={<Spline size={15} />}
              disabled={!pair}
              title={t("board.connectHelp")}
              onClick={() => pair && setAsking({ what: "connect", from: pair.left.id, to: pair.right.id })}
            >
              {t("board.connect")}
            </Button>
            <Button
              icon={<Scale size={15} />}
              disabled={!canCompare}
              title={t("board.compareTip")}
              onClick={() => pair && setAsking({ what: "compare", ...pair })}
            >
              {t("board.compare")}
            </Button>
            <Button
              icon={<Group size={15} />}
              disabled={
                !group(
                  view,
                  chosen.map((n) => n.id),
                  "",
                  sizes,
                )
              }
              title={t("board.groupHelp")}
              onClick={() => setAsking({ what: "group" })}
            >
              {t("board.group")}
            </Button>
            <Button
              icon={<LayoutDashboard size={15} />}
              disabled={view.nodes.length < 2}
              onClick={() => {
                change(arrange(view, sizes));
                setTimeout(() => flow.fitView({ duration: 300, maxZoom: 1.1 }), 60);
              }}
            >
              {t("board.arrange")}
            </Button>
            <span className="pair">
              <Button
                icon={<Undo2 size={16} />}
                aria-label={t("board.undo")}
                title={t("board.undo")}
                disabled={!undo}
                onClick={undo}
              />
              <Button
                icon={<Redo2 size={16} />}
                aria-label={t("board.redo")}
                title={t("board.redo")}
                disabled={!redo}
                onClick={redo}
              />
            </span>
          </>
        )}
        <span className="saving" role="status">
          {editor.saving ? t("board.saving") : ""}
        </span>
        <Button icon={<MapIcon size={15} />} aria-pressed={beside} onClick={showMap}>
          {t("board.map")}
        </Button>
        <Menu label={t("board.export")} icon={<Download size={15} />} align="right">
          {(["markdown", "json", "geojson"] as ExportFormat[]).map((f) => (
            <a key={f} href={boards.exportAddress(board, f)} download>
              {t(`board.export.${f}` as "board.export.json")}
            </a>
          ))}
        </Menu>
      </div>
      {editor.error && (
        <div className="board-problem">
          <Problem error={editor.error} />
          <Button look="quiet" onClick={editor.clearError}>
            {t("close")}
          </Button>
        </div>
      )}
      <div className="board-canvas">
        <ReactFlow<CardNode, ThreadEdge>
          nodes={nodes}
          edges={edges}
          nodeTypes={nodeTypes}
          edgeTypes={edgeTypes}
          onNodesChange={(c: NodeChangeset<CardNode>) => setNodes((all) => c.applyTo(all))}
          onNodeClick={(e, n) => {
            setThread(undefined);
            // A plain click means this card alone, also when it was one of several chosen ones.
            if (!e.shiftKey && !e.metaKey && !e.ctrlKey && chosen.length > 1) choose([n.id]);
            const card = n.data.card;
            if (!card.record_id) return;
            known.current = card.record_id;
            select({ type: "record", id: card.record_id });
            const place = beside && positionOf(card);
            if (place) flyTo({ ...place, zoom: Math.max(3.2, useStore.getState().camera?.zoom ?? 0) });
          }}
          onEdgeClick={(_, e) => {
            choose([]);
            setThread(e.id);
          }}
          onPaneClick={() => setThread(undefined)}
          onNodeDragStop={(_, _n, all) => moved(all)}
          onSelectionDragStop={(_, all) => moved(all)}
          onConnect={(c: Connection) => c.source !== c.target && setAsking({ what: "connect", from: c.source, to: c.target })}
          connectionMode={ConnectionMode.Loose}
          connectionRadius={28}
          nodesDraggable={editable}
          nodesConnectable={editable}
          deleteKeyCode={null}
          selectionMode={SelectionMode.Partial}
          multiSelectionKeyCode={["Shift", "Meta", "Control"]}
          minZoom={0.15}
          maxZoom={2}
          fitView
          fitViewOptions={{ maxZoom: 1, padding: "15%" }}
          onlyRenderVisibleElements={view.nodes.length > 200}
          forceColorMode="dark"
        >
          <Background gap={26} size={1.2} />
          <Controls showInteractive={false} position="bottom-left" aria-label={t("board.zoom")} />
        </ReactFlow>
        {view.nodes.length === 0 && (
          <Empty title={t("board.empty")}>
            <p>{t("board.emptyHelp")}</p>
            <a href="#/map">{t("nav.map")}</a>
          </Empty>
        )}
      </div>
      {beside && (
        <div className="board-map">
          <Suspense fallback={<div className="map-wait">{t("loading")} …</div>}>
            <BoardMap view={view} />
          </Suspense>
        </div>
      )}
      <aside className="side right" aria-label={t("board.details")}>
        {openThread ? (
          <ThreadInspector
            thread={openThread}
            view={view}
            editable={editable}
            onEdit={() => setAsking({ what: "connect", from: openThread.from, to: openThread.to, thread: openThread })}
            onRemove={removeChosen}
            onCard={reveal}
          />
        ) : single ? (
          <CardInspector
            key={single.id}
            card={single}
            view={view}
            editable={editable}
            onChange={(n) => change(patch({ nodes: [n] }))}
            onRemove={removeChosen}
            onRenew={() => {
              const place = placeOf(cards as Map<string, BoardNode>, single);
              const at = freePlace(view, { x: place.x + 290, y: place.y }, sizes);
              perform(() => boards.pin(board, single.record_id as string, at.x, at.y));
            }}
            onThread={(id) => {
              choose([]);
              setThread(id);
            }}
          />
        ) : chosen.length > 1 ? (
          <div className="detail">
            <h2>{t("board.chosen", { n: chosen.length })}</h2>
            <p className="quiet">{t("board.chosenHelp")}</p>
            <ul className="plain-list">
              {chosen.map((n) => (
                <li key={n.id}>{n.title}</li>
              ))}
            </ul>
            {editable && (
              <div className="buttons">
                <Button look="danger" icon={<Trash2 size={14} />} onClick={removeChosen}>
                  {t("board.removeAll")}
                </Button>
              </div>
            )}
          </div>
        ) : (
          <div className="detail">
            <header className="record-head">
              <h2>{view.board.title}</h2>
              {view.board.description && <p>{view.board.description}</p>}
            </header>
            <section className="form">
              <h3>{t("side.filters")}</h3>
              <Field label={t("board.search")}>
                {(id) => (
                  <span className="with-icon">
                    <Search size={14} aria-hidden="true" />
                    <input id={id} value={filter.text} onChange={(e) => setFilter({ ...filter, text: e.target.value })} />
                  </span>
                )}
              </Field>
              <div className="two">
                <Field label={t("board.cardType")}>
                  {(id) => (
                    <select
                      id={id}
                      value={filter.type}
                      onChange={(e) => setFilter({ ...filter, type: e.target.value as NodeType })}
                    >
                      <option value="">{t("board.any")}</option>
                      {types.map((k) => (
                        <option key={k} value={k}>
                          {name("nodeType", k, readable(k))}
                        </option>
                      ))}
                    </select>
                  )}
                </Field>
                <Field label={t("board.status")}>
                  {(id) => (
                    <select
                      id={id}
                      value={filter.status}
                      onChange={(e) => setFilter({ ...filter, status: e.target.value as EvidenceStatus })}
                    >
                      <option value="">{t("board.any")}</option>
                      {statuses.map((s) => (
                        <option key={s} value={s}>
                          {name("status", s, readable(s))}
                        </option>
                      ))}
                    </select>
                  )}
                </Field>
              </div>
            </section>
            <section>
              <h3>{t("board.contents", { n: matches?.size ?? view.nodes.length })}</h3>
              <ul className="plain-list">
                {view.nodes
                  .filter((n) => !matches || matches.has(n.id))
                  .map((n) => (
                    <li key={n.id}>
                      <button type="button" onClick={() => reveal(n.id)}>
                        <small>{name("nodeType", n.node_type, readable(n.node_type))}</small>
                        {n.title}
                      </button>
                    </li>
                  ))}
              </ul>
            </section>
            {editable && (
              <div className="buttons">
                <Button icon={<Pencil size={14} />} onClick={() => setAsking({ what: "rename" })}>
                  {t("board.rename")}
                </Button>
                <Button
                  look="danger"
                  icon={<Trash2 size={14} />}
                  onClick={() => {
                    if (confirm(t("board.deleteAsk", { title: view.board.title }))) {
                      removeBoard.mutate(board, { onSuccess: onClose });
                    }
                  }}
                >
                  {t("board.delete")}
                </Button>
              </div>
            )}
            {removeBoard.error && <Problem error={removeBoard.error} />}
          </div>
        )}
      </aside>
      {asking?.what === "connect" && cards.get(asking.from) && cards.get(asking.to) && (
        <ConnectDialog
          from={cards.get(asking.from) as NodeView}
          to={cards.get(asking.to) as NodeView}
          thread={asking.thread}
          onClose={() => setAsking(undefined)}
          onDone={(e) => {
            change(patch({ edges: [edgeOf(board, asking.from, asking.to, { ...asking.thread, ...e })] }));
            setAsking(undefined);
          }}
        />
      )}
      {asking?.what === "compare" && (
        <CompareDialog
          left={asking.left}
          right={asking.right}
          onClose={() => setAsking(undefined)}
          onDone={(field) => {
            setAsking(undefined);
            perform(() => boards.compare(board, asking.left.id, asking.right.id, field));
          }}
        />
      )}
      {asking?.what === "group" && (
        <TextDialog
          title={t("board.group")}
          button={t("board.group")}
          onClose={() => setAsking(undefined)}
          onDone={(title) => {
            setAsking(undefined);
            change(
              group(
                view,
                chosen.map((n) => n.id),
                title,
                sizes,
              ),
            );
          }}
        />
      )}
      {asking?.what === "rename" && (
        <TextDialog
          title={t("board.rename")}
          button={t("save")}
          first={view.board.title}
          second={view.board.description}
          secondLabel={t("board.about")}
          onClose={() => setAsking(undefined)}
          onDone={(title, about) => {
            setAsking(undefined);
            perform(() => boards.rename(board, title, about));
          }}
        />
      )}
    </div>
  );
}
