import { ExternalLink, MapPin, RefreshCw, Trash2 } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { useStore } from "../../app/store";
import { useSources } from "../../data/queries";
import type { BoardEdge, BoardNode, BoardView, Comparison, NodeType, NodeView } from "../../data/schema";
import { useText } from "../../i18n";
import { actor, readable } from "../../panels/words";
import { Button, Facts, Field, Outside } from "../../ui";
import { surface } from "./Card";
import { stored, WRITABLE } from "./model";

type Evidence = { id: string; tool: string; sources?: { title: string; url?: string | null; attribution?: string | null }[] };

export function CardInspector({
  card,
  view,
  editable,
  onChange,
  onRemove,
  onRenew,
  onThread,
}: {
  card: NodeView;
  view: BoardView;
  editable: boolean;
  onChange: (n: BoardNode) => void;
  onRemove: () => void;
  onRenew: () => void;
  onThread: (id: string) => void;
}) {
  const text = useText();
  const { t, name, full, number } = text;
  const source = useSources().data?.find((s) => s.id === card.source_id);
  const [title, setTitle] = useState(card.title);
  const [body, setBody] = useState(card.body ?? "");
  // biome-ignore lint/correctness/useExhaustiveDependencies: another card, or this one after an undo
  useEffect(() => {
    setTitle(card.title);
    setBody(card.body ?? "");
  }, [card.id, card.title, card.body]);
  const first = useRef<HTMLInputElement>(null);
  const unnamed = card.title === t("board.untitled");
  // biome-ignore lint/correctness/useExhaustiveDependencies: only when another card is chosen
  useEffect(() => {
    if (unnamed) first.current?.select();
  }, [card.id]);
  // The words of an agent stay its own, and nobody can answer to what they cannot see.
  const agent = card.created_by.startsWith("agent:") && !card.record_id;
  const fixed = agent || card.not_shared || card.node_type === "data_source";
  const own = !fixed && !card.record_id && card.node_type !== "calculation";
  const save = (more: Partial<BoardNode> = {}) => {
    const next = { ...stored(card), title: title.trim() || card.title, body, ...more };
    if (next.title !== card.title || next.body !== (card.body ?? "") || Object.keys(more).length) onChange(next);
  };
  const threads = view.edges.filter((e) => e.from === card.id || e.to === card.id);
  const titleOf = (id: string) => view.nodes.find((n) => n.id === id)?.title ?? "";
  const r = card.record;
  const c = card.node_type === "calculation" ? (card.data as Comparison) : undefined;
  const evidence = card.class === "model_explanation" ? ((card.data as { evidence?: Evidence[] })?.evidence ?? []) : [];
  return (
    <div className="detail">
      <p className="quiet">{name("nodeType", card.node_type, readable(card.node_type))}</p>
      {own && editable ? (
        <Field label={t("board.title")}>
          {(id) => (
            <input
              ref={first}
              id={id}
              maxLength={300}
              value={title}
              onChange={(e) => setTitle(e.target.value)}
              onBlur={() => save()}
            />
          )}
        </Field>
      ) : (
        <h2>{card.not_shared ? t("board.notShared") : card.title}</h2>
      )}
      {own && editable && card.node_type !== "group" && card.class !== "model_explanation" && (
        <Field label={t("board.cardType")}>
          {(id) => (
            <select
              id={id}
              value={card.node_type}
              onChange={(e) => {
                const node_type = e.target.value as NodeType;
                save({ node_type, class: WRITABLE[node_type] });
              }}
            >
              {Object.keys(WRITABLE).map((k) => (
                <option key={k} value={k}>
                  {name("nodeType", k, readable(k))}
                </option>
              ))}
            </select>
          )}
        </Field>
      )}
      {card.not_shared && <p className="quiet">{t("board.notSharedHelp")}</p>}
      {editable && !fixed ? (
        <Field label={t(own ? "board.text" : "board.remark")}>
          {(id) => (
            <textarea
              id={id}
              rows={own ? 7 : 3}
              maxLength={20_000}
              value={body}
              onChange={(e) => setBody(e.target.value)}
              onBlur={() => save()}
            />
          )}
        </Field>
      ) : (
        body && <p className="long">{body}</p>
      )}
      {(card.outdated || card.withdrawn) && (
        <div className="notice">
          <p>
            {card.withdrawn
              ? t("board.withdrawnLong")
              : t("board.outdatedLong", { pinned: card.record_revision ?? 0, latest: card.latest_revision ?? 0 })}
          </p>
          {card.outdated && editable && (
            <Button icon={<RefreshCw size={14} />} onClick={onRenew}>
              {t("board.addNew")}
            </Button>
          )}
        </div>
      )}
      {c?.left && (
        <section>
          <h3>{t("board.calculation")}</h3>
          <p className="formula">{c.formula}</p>
          <Facts
            rows={[
              [c.left.title, `${number(c.left.value, 3)} ${c.unit ?? ""}`],
              [c.right.title, `${number(c.right.value, 3)} ${c.unit ?? ""}`],
              [t("board.difference"), `${number(c.difference, 3)} ${c.unit ?? ""}`],
              [t("board.ratio"), typeof c.ratio === "number" && number(c.ratio, 3)],
              [t("board.distance"), typeof c.distance_km === "number" && `${number(c.distance_km, 0)} km`],
              [t("board.timeApart"), `${number(Math.abs(c.time_apart_secs) / 3600, 1)} h`],
            ]}
          />
          <p className="quiet">{t("board.calculationHelp")}</p>
        </section>
      )}
      <section>
        <h3>{t("board.origin")}</h3>
        <Facts
          rows={[
            [t("board.evidence"), name("evidence", card.class, readable(card.class))],
            [t("record.source"), source && `${source.name}, ${source.provider}`],
            [t("record.revision"), card.record_revision ? String(card.record_revision) : undefined],
            [t("record.time"), r && full(r.event_time)],
            [t("record.retrieved"), r && full(r.retrieved_at)],
            [
              t("board.model"),
              surface(card) === "model" ? String((card.data as { model?: string })?.model ?? card.created_by) : undefined,
            ],
            [t("board.createdBy"), actor(card.created_by, name)],
            [t("board.createdAt"), full(card.created_at)],
          ]}
        />
        {source && <p className="quiet">{source.license.attribution}</p>}
        {r?.url && (
          <Outside href={r.url}>
            {t("record.original")} <ExternalLink size={13} aria-hidden="true" />
          </Outside>
        )}
        {evidence.length > 0 && (
          <ul className="plain-list">
            {evidence.map((e) => (
              <li key={e.id}>
                <b>{e.id}</b> {name("tool", e.tool, readable(e.tool))}
                {e.sources?.slice(0, 5).map((s) => (
                  <small key={`${s.title}${s.url}`}>
                    <Outside href={s.url}>{s.title}</Outside>
                  </small>
                ))}
              </li>
            ))}
          </ul>
        )}
      </section>
      {threads.length > 0 && (
        <section>
          <h3>{t("board.threads")}</h3>
          <ul className="plain-list">
            {threads.map((e) => (
              <li key={e.id}>
                <button type="button" onClick={() => onThread(e.id)}>
                  <span className={`status-word ${e.status}`}>{name("relation", e.relation, readable(e.relation))}</span>{" "}
                  {e.from === card.id ? "→" : "←"} {titleOf(e.from === card.id ? e.to : e.from)}
                </button>
              </li>
            ))}
          </ul>
        </section>
      )}
      <div className="buttons">
        {r?.geometry && <ShowOnMap card={card} />}
        {editable && (
          <Button look="danger" icon={<Trash2 size={14} />} onClick={onRemove}>
            {t(card.node_type === "group" ? "board.dissolve" : "board.remove")}
          </Button>
        )}
      </div>
    </div>
  );
}

function ShowOnMap({ card }: { card: NodeView }) {
  const { t } = useText();
  const { flyTo, select } = useStore();
  const place = positionOf(card);
  if (!place || !card.record_id) return null;
  return (
    <Button
      icon={<MapPin size={14} />}
      onClick={() => {
        select({ type: "record", id: card.record_id as string });
        flyTo({ ...place, zoom: 5 });
        location.hash = "/map";
      }}
    >
      {t("board.showOnMap")}
    </Button>
  );
}

/** The first point of a record's place, for moving the map there. */
export function positionOf(card: NodeView): { lon: number; lat: number } | undefined {
  let c: unknown = card.record?.geometry?.coordinates;
  while (Array.isArray(c) && Array.isArray(c[0])) c = c[0];
  return Array.isArray(c) && typeof c[0] === "number" ? { lon: c[0], lat: c[1] as number } : undefined;
}

export function ThreadInspector({
  thread,
  view,
  editable,
  onEdit,
  onRemove,
  onCard,
}: {
  thread: BoardEdge;
  view: BoardView;
  editable: boolean;
  onEdit: () => void;
  onRemove: () => void;
  onCard: (id: string) => void;
}) {
  const { t, name, full } = useText();
  const end = (id: string) => (
    <button type="button" className="link" onClick={() => onCard(id)}>
      {view.nodes.find((n) => n.id === id)?.title}
    </button>
  );
  return (
    <div className="detail">
      <p className="quiet">{t("board.thread")}</p>
      <h2>{name("relation", thread.relation, readable(thread.relation))}</h2>
      <p className="long">{thread.justification}</p>
      <Facts
        rows={[
          [t("board.from"), end(thread.from)],
          [t("board.to"), end(thread.to)],
          [
            t("board.status"),
            <span key="s" className={`status-word ${thread.status}`}>
              {name("status", thread.status, readable(thread.status))}
            </span>,
          ],
          [t("board.uncertainty"), thread.uncertainty],
          [t("record.revision"), thread.record_revision ? String(thread.record_revision) : undefined],
          [t("board.createdBy"), actor(thread.created_by, name)],
          [t("board.createdAt"), full(thread.created_at)],
        ]}
      />
      {/^(temporally|geographically)_related$/.test(thread.relation) && <p className="quiet">{t("board.notCause")}</p>}
      {editable && (
        <div className="buttons">
          <Button onClick={onEdit}>{t("board.editThread")}</Button>
          <Button look="danger" icon={<Trash2 size={14} />} onClick={onRemove}>
            {t("board.removeThread")}
          </Button>
        </div>
      )}
    </div>
  );
}
