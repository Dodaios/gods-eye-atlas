import { useInfiniteQuery } from "@tanstack/react-query";
import { ArrowUp, Bot, Globe, type LucideIcon, NotebookPen, Pause, Play, Settings2 } from "lucide-react";
import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { useStore } from "../app/store";
import { client, ok } from "../data/api";
import { onActivity } from "../data/live";
import { useSources } from "../data/queries";
import type { Activity, Stream } from "../data/schema";
import { useText } from "../i18n";
import { actor } from "../panels/words";
import { Button, Choice, Empty, Problem } from "../ui";

const ICONS: Record<Stream, LucideIcon> = { event: Globe, research: NotebookPen, agent: Bot, system: Settings2 };
const PAGE = 80;
/** Entries that arrived live and are kept until the page is left. */
const KEPT = 1000;

export function FeedWorkspace() {
  const { t, day } = useText();
  const [stream, setStream] = useState<Stream | "all">("all");
  const [source, setSource] = useState("");
  const [until, setUntil] = useState("");
  const [paused, setPaused] = useState(false);
  const [fresh, setFresh] = useState<Activity[]>([]);
  const [held, setHeld] = useState<Activity[]>([]);
  const list = useRef<HTMLDivElement>(null);
  const sources = useSources().data ?? [];
  const past = until ? new Date(until).toISOString() : undefined;

  const older = useInfiniteQuery({
    queryKey: ["feed", stream, source, past],
    queryFn: ({ pageParam }) =>
      ok(
        client.GET("/api/v1/activity", {
          params: {
            query: {
              limit: PAGE,
              stream: stream === "all" ? undefined : stream,
              source_id: source || undefined,
              until: past,
              before_id: pageParam,
            },
          },
        }),
      ),
    initialPageParam: undefined as number | undefined,
    getNextPageParam: (last) => (last.length === PAGE ? last.at(-1)?.id : undefined),
    staleTime: Number.POSITIVE_INFINITY,
    gcTime: 0,
  });

  // biome-ignore lint/correctness/useExhaustiveDependencies: another choice starts from the beginning
  useEffect(() => {
    setFresh([]);
    setHeld([]);
  }, [stream, source, past]);

  const wanted = useCallback(
    (e: Activity) => !past && (stream === "all" || e.stream === stream) && (!source || e.source_id === source),
    [stream, source, past],
  );
  const waiting = useRef(paused);
  waiting.current = paused;
  useEffect(
    () =>
      onActivity((e) => {
        if (!wanted(e)) return;
        // Whoever reads further down is not disturbed; new entries wait behind a button.
        const reading = (list.current?.scrollTop ?? 0) > 40;
        const add = (old: Activity[]) => [e, ...old].slice(0, KEPT);
        if (waiting.current || reading) setHeld(add);
        else setFresh(add);
      }),
    [wanted],
  );
  const showNew = () => {
    setFresh((old) => [...held, ...old].slice(0, KEPT));
    setHeld([]);
    setPaused(false);
    list.current?.scrollTo({ top: 0 });
  };

  const known = new Set<number>();
  const all = [...fresh, ...(older.data?.pages.flat() ?? [])].filter((e) => !known.has(e.id) && known.add(e.id));
  useLayoutEffect(() => {
    if (past) list.current?.scrollTo({ top: 0 });
  }, [past]);

  let lastDay = "";
  return (
    <div className="page full">
      <header className="page-head">
        <div>
          <h1>{t("nav.feed")}</h1>
          <p className="quiet">{t("feed.intro")}</p>
        </div>
      </header>
      <div className="filters">
        <Choice
          label={t("feed.stream")}
          value={stream}
          onChange={setStream}
          options={(["all", "event", "research", "agent", "system"] as const).map((s) => ({
            value: s,
            label: t(`stream.${s}`),
          }))}
        />
        <select aria-label={t("record.source")} value={source} onChange={(e) => setSource(e.target.value)}>
          <option value="">{t("feed.allSources")}</option>
          {sources.map((s) => (
            <option key={s.id} value={s.id}>
              {s.name}
            </option>
          ))}
        </select>
        <label className="until">
          {t("feed.until")}
          <input type="datetime-local" value={until} onChange={(e) => setUntil(e.target.value)} />
        </label>
        {until ? (
          <Button onClick={() => setUntil("")}>{t("time.toNow")}</Button>
        ) : (
          <Button
            icon={paused ? <Play size={14} /> : <Pause size={14} />}
            aria-pressed={paused}
            onClick={() => (paused ? showNew() : setPaused(true))}
          >
            {t(paused ? "feed.resume" : "feed.pause")}
          </Button>
        )}
      </div>
      {older.error && <Problem error={older.error} retry={() => older.refetch()} />}
      <div className="feed-frame">
        {held.length > 0 && (
          <Button look="main" className="new-entries" icon={<ArrowUp size={14} />} onClick={showNew}>
            {t("feed.new", { n: held.length })}
          </Button>
        )}
        {/* biome-ignore lint/a11y/noNoninteractiveTabindex: a scrolling area has to be reachable with the keyboard */}
        <div className="feed" ref={list} tabIndex={0} role="log" aria-label={t("nav.feed")} aria-live="off">
          {all.length === 0 && !older.isPending && <Empty title={t("feed.none")}>{t("feed.noneHelp")}</Empty>}
          <ol>
            {all.map((e) => {
              const today = day(e.at);
              const first = today !== lastDay;
              lastDay = today;
              return (
                <li key={e.id}>
                  {first && <h2>{today}</h2>}
                  <Entry entry={e} source={sources.find((s) => s.id === e.source_id)?.name} />
                </li>
              );
            })}
          </ol>
          {older.hasNextPage && (
            <Button disabled={older.isFetchingNextPage} onClick={() => older.fetchNextPage()}>
              {t("feed.older")}
            </Button>
          )}
        </div>
      </div>
    </div>
  );
}

function Entry({ entry: e, source }: { entry: Activity; source?: string }) {
  const { t, name, locale, full } = useText();
  const { select, flyTo } = useStore();
  const Icon = ICONS[e.stream];
  const time = new Date(e.at).toLocaleTimeString(locale);
  const show = () => {
    if (e.record_id) select({ type: "record", id: e.record_id });
    if (e.position) flyTo({ lon: e.position[0] as number, lat: e.position[1] as number, zoom: 5 });
    location.hash = "/map";
  };
  return (
    <article className={`entry ${e.outcome}`}>
      <time dateTime={e.at} title={full(e.at)}>
        {time}
      </time>
      <Icon size={14} aria-label={t(`stream.${e.stream}`)} />
      <div>
        <p>
          {e.message}
          {e.outcome === "failed" && <span className="status-word contradictory">{t("feed.failed")}</span>}
        </p>
        <small>
          {[...new Set([source ?? e.source_id, actor(e.actor, name)]), e.duration_ms != null && `${e.duration_ms} ms`]
            .filter(Boolean)
            .join(" · ")}
        </small>
        {e.error && <small className="warning">{e.error}</small>}
      </div>
      {e.record_id && (
        <Button look="quiet" onClick={show}>
          {t("feed.show")}
        </Button>
      )}
      {e.project_id && !e.record_id && (
        <a className="button quiet" href={`#/board/${encodeURIComponent(e.project_id)}`}>
          {t("feed.board")}
        </a>
      )}
    </article>
  );
}
