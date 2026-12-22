import { Pause, Play } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { reader } from "#reader";
import { useStore } from "../app/store";
import type { LoadedLayer } from "../data/queries";
import type { Grid } from "../data/schema";
import { useText } from "../i18n";
import type { Properties } from "../map/dataLayers";
import { Button, Choice, useNow } from "../ui";

const MINUTE = 60_000;
const HOUR = 60 * MINUTE;
const BINS = 96;

/** Chooses the moment the map shows: the stored past on the left, the reach of the weather model on the right. */
export function Timeline({ loaded, grids }: { loaded: LoadedLayer[]; grids: Grid[] }) {
  const { t, day, time, full, language } = useText();
  const { at, range, set } = useStore();
  const now = useNow();
  const [playing, setPlaying] = useState(false);

  const past = reader.hasHistory ? range * 60 : 0;
  const steps = useMemo(() => [...new Set(grids.map((g) => Date.parse(g.valid_at)))].sort((a, b) => a - b), [grids]);
  const future = Math.max(0, Math.ceil(((steps.at(-1) ?? now) - now) / MINUTE));
  const value = at ? Math.round((Date.parse(at) - now) / MINUTE) : 0;
  const total = Math.max(1, past + future);
  const share = (minutes: number) => ((minutes + past) / total) * 100;

  const choose = (minutes: number) => {
    // Hitting "now" exactly is hard, so its surroundings belong to it.
    const isNow = Math.abs(minutes) < total * 0.008;
    set({ at: isNow ? undefined : new Date(Math.round((now + minutes * MINUTE) / MINUTE) * MINUTE).toISOString() });
  };

  useEffect(() => {
    if (!playing) return;
    const stride = range <= 24 ? HOUR / MINUTE : range <= 168 ? 6 * 60 : 24 * 60;
    const timer = setInterval(() => {
      const { at: current } = useStore.getState();
      const here = current ? (Date.parse(current) - Date.now()) / MINUTE : 0;
      const next = here + stride;
      if (next >= 0 && here < 0) {
        set({ at: undefined });
        setPlaying(false);
      } else set({ at: new Date(Date.now() + next * MINUTE).toISOString() });
    }, 900);
    return () => clearInterval(timer);
  }, [playing, range, set]);

  const start = () => {
    // From now on there is nothing to play, so it begins with the oldest moment.
    if (value >= 0) set({ at: new Date(now - past * MINUTE).toISOString() });
    setPlaying(true);
  };

  const counts = useMemo(() => {
    const bins = new Array<number>(BINS).fill(0);
    for (const l of loaded) {
      // Only layers of events have a past to look at; a station has one current value.
      if (!l.view.window_hours || l.data?.binned) continue;
      for (const f of l.data?.features ?? []) {
        const moment = (f as { properties: Properties }).properties.t;
        const i = moment === undefined ? -1 : Math.floor((((moment - now) / MINUTE + past) / total) * BINS);
        if (i >= 0 && i < BINS) bins[i] = (bins[i] ?? 0) + 1;
      }
    }
    return bins;
  }, [loaded, now, past, total]);
  const most = Math.max(...counts);

  const days = useMemo(() => {
    const step = range <= 24 ? 6 : range <= 168 ? 24 : 120;
    const first = new Date(now - past * MINUTE);
    first.setMinutes(0, 0, 0);
    first.setHours(step < 24 ? Math.ceil((first.getHours() + 1) / step) * step : 24);
    const marks: number[] = [];
    for (let m = first.getTime(); m < now + future * MINUTE; m += step * HOUR) marks.push(m);
    return marks;
  }, [now, past, future, range]);

  const basis = loaded.find((l) => l.data)?.data?.time_basis;
  const explanation = !at
    ? undefined
    : value > 0
      ? t("time.future")
      : basis === "event_chronology"
        ? t("time.chronology")
        : t("time.knowledge");

  if (past + future === 0) return null;
  // The full date stands to the left; here the number of the day is enough, except where a month begins.
  const dayLabel = (d: number) => {
    const date = new Date(d);
    if (range <= 24 || date.getDate() === 1) return range <= 24 && date.getHours() !== 0 ? time(d) : day(d);
    return language === "de" ? `${date.getDate()}.` : String(date.getDate());
  };

  return (
    <section className="timeline" aria-label={t("time.label")}>
      {past > 0 && (
        <Button
          icon={playing ? <Pause size={16} /> : <Play size={16} />}
          aria-label={t(playing ? "time.pause" : "time.play")}
          onClick={() => (playing ? setPlaying(false) : start())}
        />
      )}
      <div className="moment" aria-live={playing ? "off" : "polite"}>
        <strong>{at ? full(at) : t("now")}</strong>
        {explanation ? <small>{explanation}</small> : <small>{full(now)}</small>}
      </div>
      <div className="track">
        <svg viewBox={`0 0 ${BINS} 20`} preserveAspectRatio="none" role="img" aria-label={t("time.events")}>
          {counts.map((n, i) => {
            const h = most ? (Math.sqrt(n) / Math.sqrt(most)) * 18 : 0;
            // biome-ignore lint/suspicious/noArrayIndexKey: a bin is its position
            return n > 0 && <rect key={i} x={i + 0.12} width={0.76} y={20 - h} height={h} />;
          })}
        </svg>
        {future > 0 && <i className="future" style={{ left: `${share(0)}%` }} />}
        {steps.map((s) => {
          const m = (s - now) / MINUTE;
          return m >= -past && m <= future && <i key={s} className="model-step" style={{ left: `${share(m)}%` }} />;
        })}
        <input
          type="range"
          min={-past}
          max={future}
          value={Math.min(future, Math.max(-past, value))}
          step={range <= 24 ? 10 : 60}
          onChange={(e) => {
            setPlaying(false);
            choose(Number(e.target.value));
          }}
          aria-label={t("time.label")}
          aria-valuetext={at ? full(at) : t("now")}
        />
        <div className="track-labels" aria-hidden="true">
          {days.map((d) => (
            <span key={d} style={{ left: `${share((d - now) / MINUTE)}%` }}>
              {dayLabel(d)}
            </span>
          ))}
        </div>
      </div>
      {at && (
        <Button
          onClick={() => {
            setPlaying(false);
            set({ at: undefined });
          }}
        >
          {t("time.toNow")}
        </Button>
      )}
      {past > 0 && (
        <Choice
          label={t("time.range")}
          value={range}
          onChange={(r) => set({ range: r, at: undefined })}
          options={[24, 168, 720].map((r) => ({ value: r, label: t(`time.${r as 24}`) }))}
        />
      )}
    </section>
  );
}
