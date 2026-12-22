import { useQuery } from "@tanstack/react-query";
import { Check, CircleAlert, CirclePause, CirclePlay, CircleX, LoaderCircle, Plus, Send, Square } from "lucide-react";
import { useEffect, useState } from "react";
import { useSubPath, useWork } from "../app/work";
import { ask } from "../data/answers";
import { useSeriesList, useSources } from "../data/queries";
import type {
  AiView,
  Answer,
  BudgetUsed,
  Event,
  MissionBudget,
  MissionDraft,
  MissionState,
  MissionStep,
  Verification,
} from "../data/schema";
import { boards, missions, useAi, useBoards, useChange, useLoad, useMay } from "../data/work";
import { useText } from "../i18n";
import { readable } from "../panels/words";
import { Ago, Button, Choice, Dialog, Empty, Facts, Field, Outside, Problem } from "../ui";

export function AgentsWorkspace() {
  const { t } = useText();
  const [id, open] = useSubPath("agents");
  const tab = id && id !== "ask" ? "missions" : "ask";
  return (
    <div className="page">
      <header className="page-head">
        <div>
          <h1>{t("nav.agents")}</h1>
          <p className="quiet">{t("agents.intro")}</p>
        </div>
        <Choice
          label={t("nav.agents")}
          value={tab}
          onChange={(v) => open(v)}
          options={[
            { value: "ask", label: t("agents.ask") },
            { value: "missions", label: t("agents.missions") },
          ]}
        />
      </header>
      {tab === "missions" && <LoadNote />}
      {tab === "ask" ? <Questions /> : id === "missions" ? <Missions onOpen={open} /> : <Mission id={id as string} />}
    </div>
  );
}

/** The models that can be asked right now, written `provider/model`. */
export function usableModels(view: AiView | undefined): { id: string; label: string; external: boolean; free: boolean }[] {
  return (view?.providers ?? [])
    .filter((p) => p.available)
    .flatMap((p) =>
      p.models
        .filter((m) => m.supports_tools !== false)
        .map((m) => ({
          id: `${p.id}/${m.name}`,
          label: `${m.name} · ${p.name}`,
          external: p.processing === "external",
          free: !p.billable,
        })),
    );
}

type Step = { tool: string; args: unknown; done?: { ms: number; error?: string | null } };
type Exchange = {
  key: number;
  question: string;
  text: string;
  steps: Step[];
  answer?: Answer;
  error?: string;
  /** Since when the model has been at work without having written anything. */
  waiting?: number;
  stop?: () => void;
};

// Answers stay while the program is open, also when another workspace is visited.
let kept: Exchange[] = [];

function Questions() {
  const { t, language } = useText();
  const settings = useAi();
  const models = usableModels(settings.data);
  const [model, setModel] = useState("");
  const [question, setQuestion] = useState("");
  const [log, setLog] = useState(kept);
  const allowed = useMay("UseAi");
  useEffect(() => {
    kept = log;
  }, [log]);
  const chosen = model || settings.data?.default_model || models[0]?.id || "";
  const current = models.find((m) => m.id === chosen);
  const running = log.find((x) => x.stop);

  const send = async () => {
    const key = Date.now();
    const abort = new AbortController();
    const patch = (change: (x: Exchange) => Partial<Exchange>) =>
      setLog((all) => all.map((x) => (x.key === key ? { ...x, ...change(x) } : x)));
    setLog((all) => [{ key, question: question.trim(), text: "", steps: [], waiting: key, stop: () => abort.abort() }, ...all]);
    setQuestion("");
    const progress = (p: Event) => {
      if (p.event === "model_call_started") patch(() => ({ text: "", waiting: Date.now() }));
      if (p.event === "delta") patch((x) => ({ text: x.text + p.text, waiting: undefined }));
      if (p.event === "model_call_finished") patch(() => ({ waiting: undefined }));
      if (p.event === "tool_call_started") patch((x) => ({ steps: [...x.steps, { tool: p.tool, args: p.args }] }));
      if (p.event === "tool_call_finished") {
        patch((x) => {
          const at = x.steps.findIndex((s) => s.tool === p.tool && !s.done);
          return { steps: x.steps.map((s, i) => (i === at ? { ...s, done: { ms: p.duration_ms, error: p.error } } : s)) };
        });
      }
    };
    try {
      const answer = await ask(
        { question: question.trim(), model: chosen || null, language: language === "de" ? "Deutsch" : "English" },
        progress,
        abort.signal,
      );
      patch(() => ({ answer, stop: undefined }));
    } catch (e) {
      patch(() => ({
        error: abort.signal.aborted ? t("agents.stopped") : e instanceof Error ? e.message : String(e),
        stop: undefined,
      }));
    }
  };

  if (!allowed) return <Empty title={t("agents.noRight")} />;
  if (settings.data && !models.length) {
    return (
      <Empty title={t("agents.noModel")}>
        <p>{t("agents.noModelHelp")}</p>
        <a href="#/settings/ai">{t("settings.ai")}</a>
      </Empty>
    );
  }
  return (
    <div className="stack narrow">
      <form
        className="form ask"
        onSubmit={(e) => {
          e.preventDefault();
          send();
        }}
      >
        <Field label={t("agents.question")}>
          {(id) => (
            <textarea
              id={id}
              rows={3}
              maxLength={4000}
              value={question}
              placeholder={t("agents.example")}
              onChange={(e) => setQuestion(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) e.currentTarget.form?.requestSubmit();
              }}
            />
          )}
        </Field>
        <footer>
          <select aria-label={t("agents.model")} value={chosen} onChange={(e) => setModel(e.target.value)}>
            {models.map((m) => (
              <option key={m.id} value={m.id}>
                {m.label}
              </option>
            ))}
          </select>
          <small className={current?.external ? "warning" : ""}>
            {current && t(current.external ? (current.free ? "agents.external" : "agents.billable") : "agents.local")}
          </small>
          <Button look="main" type="submit" icon={<Send size={14} />} disabled={!question.trim() || Boolean(running) || !chosen}>
            {t("agents.send")}
          </Button>
        </footer>
      </form>
      {log.map((x) => (
        <ExchangeView key={x.key} exchange={x} />
      ))}
    </div>
  );
}

function ExchangeView({ exchange: x }: { exchange: Exchange }) {
  const { t, name, number } = useText();
  const a = x.answer;
  const seconds = a ? a.steps.reduce((sum, s) => sum + ("duration_ms" in s ? Number(s.duration_ms) : 0), 0) / 1000 : 0;
  return (
    <article className="exchange">
      <h2>{x.question}</h2>
      {x.steps.length > 0 && (
        <ol className="steps">
          {x.steps.map((s, i) => (
            // biome-ignore lint/suspicious/noArrayIndexKey: steps are only ever added at the end
            <li key={i}>
              {!s.done ? (
                x.stop ? (
                  <LoaderCircle size={14} className="spin" aria-label={t("agents.running")} />
                ) : (
                  <CircleX size={14} aria-hidden="true" />
                )
              ) : s.done.error ? (
                <CircleAlert size={14} className="warning" aria-label={t("feed.failed")} />
              ) : (
                <Check size={14} className="fine" aria-label={t("agents.done")} />
              )}
              <span>
                {name("tool", s.tool, readable(s.tool))} <small>{shortArguments(s.args)}</small>
                {s.done?.error && <small className="warning">{s.done.error}</small>}
              </span>
              {s.done && <small>{number(s.done.ms, 0)} ms</small>}
            </li>
          ))}
        </ol>
      )}
      {(a?.answer || x.text) && <p className="long answer">{a?.answer ?? x.text}</p>}
      {x.error && <Problem error={x.error} />}
      {x.stop && (
        <footer>
          <Button icon={<Square size={13} />} onClick={x.stop}>
            {t("agents.stop")}
          </Button>
          {x.waiting && <Waiting since={x.waiting} />}
        </footer>
      )}
      {a && (
        <>
          <Verdict v={a.verification} />
          {a.evidence.length > 0 && (
            <details open>
              <summary>{t("agents.evidence", { n: a.evidence.length })}</summary>
              <ul className="plain-list">
                {a.evidence.map((e) => (
                  <li key={e.id}>
                    <b>{e.id}</b> {name("tool", e.tool, readable(e.tool))}
                    {e.sources.slice(0, 6).map((s) => (
                      <small key={`${s.title}${s.url}`}>
                        <Outside href={s.url}>{s.title}</Outside>
                        {s.attribution && s.attribution !== s.title && ` · ${s.attribution}`}
                      </small>
                    ))}
                  </li>
                ))}
              </ul>
            </details>
          )}
          <footer>
            <PinAnswer answer={a} />
            <small>
              {a.model} · {t(a.processing === "external" ? "agents.wasExternal" : "agents.wasLocal")} ·{" "}
              {t("agents.effort", { calls: a.steps.length, seconds: number(seconds, 0) })}
            </small>
          </footer>
        </>
      )}
    </article>
  );
}

function Waiting({ since }: { since: number }) {
  const { t, number } = useText();
  const [now, setNow] = useState(since);
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(timer);
  }, []);
  const seconds = Math.max(0, Math.round((now - since) / 1000));
  return (
    <small>
      {t("agents.waiting", { seconds: number(seconds, 0) })} {seconds > 12 && t("agents.slow")}
    </small>
  );
}

const shortArguments = (args: unknown) =>
  Object.entries((args ?? {}) as Record<string, unknown>)
    .filter(([, v]) => v != null)
    .map(([k, v]) => `${k}: ${typeof v === "object" ? JSON.stringify(v) : v}`)
    .join(", ");

/** Says what was checked. The check compares numbers with the evidence; it cannot judge meaning. */
function Verdict({ v }: { v: Verification }) {
  const { t } = useText();
  const doubtful = [...v.unsupported_numbers, ...v.unknown_citations, ...v.uncited_claim_numbers];
  return (
    <p className={`verdict ${v.verdict}`}>
      {v.verdict === "supported" ? <Check size={15} aria-hidden="true" /> : <CircleAlert size={15} aria-hidden="true" />}
      <span>
        {t(`verdict.${v.verdict}`)}
        {doubtful.length > 0 && <small>{t("verdict.values", { values: [...new Set(doubtful)].join(", ") })}</small>}
      </span>
    </p>
  );
}

function PinAnswer({ answer }: { answer: Answer }) {
  const { t } = useText();
  const list = useBoards().data ?? [];
  const last = useWork((s) => s.boardId);
  const board = list.find((b) => b.id === last) ?? list[0];
  const pin = useChange((id: string) => boards.pinAnswer(id, answer.id, 0, -260), "board", "boards");
  const editable = useMay("BoardsWrite");
  if (!board || !editable) return null;
  if (pin.isSuccess) return <a href={`#/board/${encodeURIComponent(board.id)}`}>{t("actions.added", { board: board.title })}</a>;
  return (
    <>
      <Button icon={<Plus size={14} />} disabled={pin.isPending} onClick={() => pin.mutate(board.id)}>
        {t("actions.addTo", { board: board.title })}
      </Button>
      {pin.error && <small className="warning">{pin.error.message}</small>}
    </>
  );
}

const FINAL: MissionState[] = ["CANCELLED", "COMPLETED", "FAILED"];
const TONE: Record<MissionState, string> = {
  QUEUED: "idle",
  RUNNING: "good",
  WAITING: "good",
  PAUSED: "warn",
  BLOCKED: "serious",
  CANCELLED: "idle",
  COMPLETED: "good",
  FAILED: "bad",
};

function MissionBadge({ state }: { state: MissionState }) {
  const { t } = useText();
  return <span className={`state ${TONE[state]}`}>{t(`mission.${state}`)}</span>;
}

function Missions({ onOpen }: { onOpen: (id: string) => void }) {
  const { t } = useText();
  const list = useQuery({ queryKey: ["missions"], queryFn: missions.list, refetchInterval: 30_000 });
  const editable = useMay("MissionsWrite");
  const [asking, setAsking] = useState(false);
  return (
    <div className="stack">
      {editable && (
        <div className="buttons">
          <Button look="main" icon={<Plus size={15} />} onClick={() => setAsking(true)}>
            {t("mission.new")}
          </Button>
        </div>
      )}
      {list.error && <Problem error={list.error} retry={() => list.refetch()} />}
      {list.data?.length === 0 && <Empty title={t("mission.none")}>{t("mission.noneHelp")}</Empty>}
      <ul className="rows">
        {list.data?.map((m) => (
          <li key={m.id}>
            <a href={`#/agents/${encodeURIComponent(m.id)}`}>
              <b>{m.title}</b>
              {m.objective && <span>{m.objective}</span>}
              <small>
                <MissionBadge state={m.state} /> {t("mission.cycle", { n: m.cycle })}
                {m.next_run_at && !FINAL.includes(m.state) && (
                  <>
                    {" "}
                    · {t("mission.next")} <Ago at={m.next_run_at} />
                  </>
                )}
              </small>
            </a>
          </li>
        ))}
      </ul>
      {asking && <NewMission onClose={() => setAsking(false)} onCreated={onOpen} />}
    </div>
  );
}

const BUDGET: { key: keyof MissionBudget & keyof BudgetUsed; standard: number }[] = [
  { key: "searches", standard: 24 },
  { key: "documents", standard: 48 },
  { key: "image_previews", standard: 6 },
  { key: "model_calls", standard: 60 },
  { key: "download_bytes", standard: 50 * 1024 * 1024 },
];

function NewMission({ onClose, onCreated }: { onClose: () => void; onCreated: (id: string) => void }) {
  const { t, name } = useText();
  const series = (useSeriesList().data ?? [])
    .filter((s) => s.kind === "observation")
    .sort((a, b) => a.place.localeCompare(b.place));
  const sources = useSources().data ?? [];
  const models = usableModels(useAi().data);
  const [draft, setDraft] = useState<MissionDraft>({
    title: "",
    objective: "",
    duration_hours: 72,
    interval_secs: 3600,
    source_ids: [],
    allow_research: false,
  });
  const [budget, setBudget] = useState<Record<string, number>>(Object.fromEntries(BUDGET.map((b) => [b.key, b.standard])));
  const create = useChange((d: MissionDraft) => missions.create(d), "missions", "boards");
  const set = (p: Partial<MissionDraft>) => setDraft({ ...draft, ...p });
  const pickSeries = (id: string) => {
    const s = series.find((x) => x.id === id);
    const known = draft.source_ids ?? [];
    set({ series_id: id || null, source_ids: s && !known.includes(s.source_id) ? [...known, s.source_id] : known });
  };
  return (
    <Dialog wide title={t("mission.new")} onClose={onClose}>
      <form
        className="form"
        onSubmit={(e) => {
          e.preventDefault();
          create.mutate(
            { ...draft, title: draft.title.trim(), budget: { ...budget, external_cost_cents: 0 } },
            { onSuccess: (m) => onCreated(m.id) },
          );
        }}
      >
        <Field label={t("board.title")}>
          {(id) => (
            <input id={id} required maxLength={160} value={draft.title} onChange={(e) => set({ title: e.target.value })} />
          )}
        </Field>
        <Field label={t("mission.objective")} help={t("mission.objectiveHelp")}>
          {(id, help) => (
            <textarea
              id={id}
              aria-describedby={help}
              rows={2}
              maxLength={2000}
              value={draft.objective}
              onChange={(e) => set({ objective: e.target.value })}
            />
          )}
        </Field>
        <Field label={t("mission.series")} help={t("mission.seriesHelp")}>
          {(id, help) => (
            <select id={id} aria-describedby={help} value={draft.series_id ?? ""} onChange={(e) => pickSeries(e.target.value)}>
              <option value="">{t("mission.noSeries")}</option>
              {series.map((s) => (
                <option key={s.id} value={s.id}>
                  {s.place}, {name("metric", s.metric, readable(s.metric))}
                </option>
              ))}
            </select>
          )}
        </Field>
        <fieldset className="checks">
          <legend>{t("mission.sources")}</legend>
          {sources.map((s) => (
            <label key={s.id}>
              <input
                type="checkbox"
                checked={draft.source_ids?.includes(s.id) ?? false}
                onChange={(e) =>
                  set({
                    source_ids: e.target.checked
                      ? [...(draft.source_ids ?? []), s.id]
                      : (draft.source_ids ?? []).filter((x) => x !== s.id),
                  })
                }
              />
              {s.name}
            </label>
          ))}
        </fieldset>
        <div className="two">
          <Field label={t("mission.interval")}>
            {(id) => (
              <select id={id} value={draft.interval_secs} onChange={(e) => set({ interval_secs: Number(e.target.value) })}>
                {[900, 3600, 3 * 3600, 6 * 3600, 12 * 3600, 24 * 3600].map((s) => (
                  <option key={s} value={s}>
                    {s < 3600 ? t("mission.minutes", { n: s / 60 }) : t("mission.hours", { n: s / 3600 })}
                  </option>
                ))}
              </select>
            )}
          </Field>
          <Field label={t("mission.duration")}>
            {(id) => (
              <select id={id} value={draft.duration_hours} onChange={(e) => set({ duration_hours: Number(e.target.value) })}>
                {[24, 72, 168, 336].map((h) => (
                  <option key={h} value={h}>
                    {t("mission.days", { n: h / 24 })}
                  </option>
                ))}
              </select>
            )}
          </Field>
        </div>
        <Field label={t("agents.model")} help={t("mission.modelHelp")}>
          {(id, help) => (
            <select
              id={id}
              aria-describedby={help}
              value={draft.model ?? ""}
              onChange={(e) => set({ model: e.target.value || null })}
            >
              <option value="">{t("mission.noModel")}</option>
              {models
                .filter((m) => m.free)
                .map((m) => (
                  <option key={m.id} value={m.id}>
                    {m.label}
                  </option>
                ))}
            </select>
          )}
        </Field>
        <label className="check">
          <input type="checkbox" checked={draft.allow_research} onChange={(e) => set({ allow_research: e.target.checked })} />
          <span>
            {t("mission.research")}
            <small>{t("mission.researchHelp")}</small>
          </span>
        </label>
        <details>
          <summary>{t("mission.limits")}</summary>
          <div className="two">
            {BUDGET.map((b) => (
              <Field key={b.key} label={t(`budget.${b.key}`) + (b.key === "download_bytes" ? " (MB)" : "")}>
                {(id) => (
                  <input
                    id={id}
                    type="number"
                    min={0}
                    max={b.key === "download_bytes" ? 500 : 1000}
                    value={b.key === "download_bytes" ? Math.round((budget[b.key] ?? 0) / 1_048_576) : budget[b.key]}
                    onChange={(e) =>
                      setBudget({ ...budget, [b.key]: Number(e.target.value) * (b.key === "download_bytes" ? 1_048_576 : 1) })
                    }
                  />
                )}
              </Field>
            ))}
          </div>
          <p className="quiet">{t("mission.free")}</p>
        </details>
        {create.error && <Problem error={create.error} />}
        <footer>
          <Button onClick={onClose}>{t("cancel")}</Button>
          <Button look="main" type="submit" disabled={!draft.title.trim() || create.isPending}>
            {t("mission.start")}
          </Button>
        </footer>
      </form>
    </Dialog>
  );
}

/** Says why missions wait, while they do. */
function LoadNote() {
  const { t, bytes, number } = useText();
  const l = useLoad().data;
  if (!l?.now || l.pressure === "none") return null;
  const values = { free: bytes(l.now.free_memory_mb * 1e6), cpu: `${number(l.now.cpu_percent, 0)} %` };
  return (
    <p className="warning" role="status">
      {t(l.pressure === "busy" ? "load.busy" : "load.low_memory", values)}
    </p>
  );
}

function Mission({ id }: { id: string }) {
  const sources = useSources().data;
  const { t, full, number, bytes, name } = useText();
  const view = useQuery({ queryKey: ["mission", id], queryFn: () => missions.get(id), refetchInterval: 15_000 });
  const editable = useMay("MissionsWrite");
  const pause = useChange(missions.pause, "mission", "missions");
  const resume = useChange(missions.resume, "mission", "missions");
  const cancel = useChange(missions.cancel, "mission", "missions");
  const m = view.data?.mission;
  if (view.error) return <Problem error={view.error} retry={() => view.refetch()} />;
  if (!m || !view.data) return <p className="quiet">{t("loading")} …</p>;
  const active = !FINAL.includes(m.state);
  const cycles = [...new Set(view.data.steps.map((s) => s.cycle))].sort((a, b) => b - a);
  return (
    <div className="stack">
      <a href="#/agents/missions">{t("mission.all")}</a>
      <header className="record-head">
        <h2>{m.title}</h2>
        {m.objective && <p>{m.objective}</p>}
        <p>
          <MissionBadge state={m.state} />
        </p>
        {m.state_reason && <p className="warning">{m.state_reason}</p>}
        {view.data.not_shared && <p className="warning">{t("mission.notShared")}</p>}
      </header>
      <div className="buttons">
        <a className="button" href={`#/board/${encodeURIComponent(m.board_id)}`}>
          {t("mission.board")}
        </a>
        {editable && active && m.state !== "PAUSED" && (
          <Button icon={<CirclePause size={15} />} onClick={() => pause.mutate(id)}>
            {t("mission.pause")}
          </Button>
        )}
        {editable && (m.state === "PAUSED" || m.state === "BLOCKED") && (
          <Button icon={<CirclePlay size={15} />} onClick={() => resume.mutate(id)}>
            {t("mission.resume")}
          </Button>
        )}
        {editable && active && (
          <Button look="danger" icon={<CircleX size={15} />} onClick={() => confirm(t("mission.cancelAsk")) && cancel.mutate(id)}>
            {t("mission.cancel")}
          </Button>
        )}
      </div>
      {[pause, resume, cancel].map((c) => c.error && <Problem key={c.error.message} error={c.error} />)}
      <section className="columns">
        <div className="stack">
          <h2>{t("mission.plan")}</h2>
          <Facts
            rows={[
              [t("mission.started"), full(m.starts_at)],
              [t("mission.ends"), full(m.ends_at)],
              [t("mission.next"), active && m.next_run_at && full(m.next_run_at)],
              [
                t("mission.interval"),
                m.interval_secs < 3600
                  ? t("mission.minutes", { n: number(m.interval_secs / 60, 0) })
                  : t("mission.hours", { n: number(m.interval_secs / 3600, 1) }),
              ],
              [t("mission.sources"), m.source_ids.map((id) => sources?.find((s) => s.id === id)?.name ?? id).join(", ")],
              [t("agents.model"), m.model ?? t("mission.noModel")],
              [t("mission.research"), t(m.allow_research ? "yes" : "no")],
            ]}
          />
        </div>
        <div className="stack">
          <h2>{t("mission.used")}</h2>
          <ul className="meters">
            {BUDGET.map((b) => {
              const used = m.used?.[b.key] ?? 0;
              const limit = Number(m.budget[b.key] ?? b.standard);
              const show = b.key === "download_bytes" ? bytes : (v: number) => number(v, 0);
              return (
                <li key={b.key}>
                  <span>{t(`budget.${b.key}`)}</span>
                  <meter min={0} max={Math.max(limit, 1)} value={used} />
                  <small>
                    {show(used)} / {show(limit)}
                  </small>
                </li>
              );
            })}
          </ul>
          <p className="quiet">{t("mission.free")}</p>
        </div>
      </section>
      <section className="stack">
        <h2>{t("mission.findings")}</h2>
        {view.data.findings.length === 0 && <p className="quiet">{t("mission.noFindings")}</p>}
        <ul className="findings">
          {view.data.findings.map((f) => (
            <li key={f.id} className={f.notable ? "notable" : ""}>
              <h3>{f.title}</h3>
              <p>{f.text}</p>
              <small>
                {full(f.at)} · {t("mission.cycle", { n: f.cycle })} · {name("evidence", f.class, readable(f.class))}
                {f.verified && ` · ${t("mission.checked")}`}
                {f.traced && ` · ${t("mission.traced")}`}
              </small>
            </li>
          ))}
        </ul>
      </section>
      <section className="stack">
        <h2>{t("mission.steps")}</h2>
        {cycles.slice(0, 10).map((c, i) => (
          <details key={c} open={i === 0}>
            <summary>{t("mission.cycle", { n: c })}</summary>
            <ol className="steps">
              {view.data.steps
                .filter((s) => s.cycle === c)
                // They come newest first; within a round people read what happened first.
                .reverse()
                .map((s) => (
                  <StepRow key={s.key} step={s} />
                ))}
            </ol>
          </details>
        ))}
      </section>
    </div>
  );
}

function StepRow({ step: s }: { step: MissionStep }) {
  const { t, name, number } = useText();
  const seconds = s.finished_at ? (Date.parse(s.finished_at) - Date.parse(s.started_at)) / 1000 : undefined;
  return (
    <li>
      {s.status === "running" ? (
        <LoaderCircle size={14} className="spin" aria-label={t("agents.running")} />
      ) : s.status === "done" ? (
        <Check size={14} className="fine" aria-label={t("agents.done")} />
      ) : (
        <CircleAlert size={14} className={s.status === "failed" ? "warning" : ""} aria-label={t(`step.${s.status}`)} />
      )}
      <span>
        <b>{name("role", s.role, readable(s.role))}</b> {s.title}
        {s.status !== "done" && s.status !== "running" && <small> · {t(`step.${s.status}`)}</small>}
        {s.error && <small className={s.status === "failed" ? "warning" : ""}>{s.error}</small>}
      </span>
      {seconds !== undefined && <small>{number(seconds, 1)} s</small>}
    </li>
  );
}
