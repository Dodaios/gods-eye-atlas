import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { useMemo, useState } from "react";
import { useSubPath } from "../app/work";
import { type Line, SeriesChart } from "../charts/SeriesChart";
import { useSeriesList, useSources } from "../data/queries";
import type { ForecastView, Metrics, Series } from "../data/schema";
import { forecast } from "../data/work";
import { useText } from "../i18n";
import { readable } from "../panels/words";
import { Choice, Empty, Facts, Problem, Scroller, useNow } from "../ui";

const HISTORY_HOURS = 96;
/** How far official forecasts are drawn before somebody asks for more. */
const NEAR_HOURS = 100;

export function ForecastsWorkspace() {
  const { t, name } = useText();
  const [chosen, choose] = useSubPath("forecasts");
  const [hours, setHours] = useState(48);
  const [asOf, setAsOf] = useState("");
  const [search, setSearch] = useState("");
  const all = useSeriesList();
  const sources = useSources().data;
  const observed = useMemo(
    () => (all.data ?? []).filter((s) => s.kind === "observation").sort((a, b) => a.place.localeCompare(b.place)),
    [all.data],
  );
  const official = new Set((all.data ?? []).filter((s) => s.kind === "official_forecast").map((s) => s.place));
  const series = observed.find((s) => s.id === chosen) ?? observed.find((s) => official.has(s.place)) ?? observed[0];
  const past = asOf ? new Date(asOf).toISOString() : undefined;
  const view = useQuery({
    queryKey: ["forecast", series?.id, hours, past],
    queryFn: () => forecast((series as Series).id, hours, past),
    enabled: Boolean(series),
    placeholderData: keepPreviousData,
    staleTime: 5 * 60_000,
  });
  const words = search.trim().toLocaleLowerCase();
  const shown = observed.filter((s) => !words || `${s.place} ${s.metric}`.toLocaleLowerCase().includes(words));
  // Hundreds of gauges measure; those with something to compare come first.
  shown.sort((a, b) => Number(official.has(b.place)) - Number(official.has(a.place)));
  if (all.error) return <Problem error={all.error} retry={() => all.refetch()} />;
  if (all.data && !observed.length) {
    return (
      <div className="page">
        <h1>{t("nav.forecasts")}</h1>
        <Empty title={t("forecast.none")}>
          <p>{t("forecast.noneHelp")}</p>
          <a href="#/sources">{t("nav.sources")}</a>
        </Empty>
      </div>
    );
  }
  return (
    <div className="split">
      <aside className="side left" aria-label={t("forecast.series")}>
        <div className="detail">
          <input
            type="search"
            aria-label={t("forecast.search")}
            placeholder={t("forecast.search")}
            value={search}
            onChange={(e) => setSearch(e.target.value)}
          />
          <ul className="plain-list picks">
            {shown.map((s) => (
              <li key={s.id}>
                <button type="button" aria-pressed={s.id === series?.id} onClick={() => choose(s.id)}>
                  {s.place}
                  <small>
                    {name("metric", s.metric, readable(s.metric))}
                    {official.has(s.place) && ` · ${t("forecast.hasOfficial")}`}
                  </small>
                </button>
              </li>
            ))}
          </ul>
        </div>
      </aside>
      <div className="page">
        <header className="page-head">
          <div>
            <h1>{series?.place}</h1>
            <p className="quiet">
              {series && name("metric", series.metric, readable(series.metric))}
              {series && ` · ${sources?.find((s) => s.id === series.source_id)?.name ?? series.source_id}`}
            </p>
          </div>
        </header>
        <div className="filters">
          <Choice
            label={t("forecast.reach")}
            value={hours}
            onChange={setHours}
            options={[24, 48, 72].map((h) => ({ value: h, label: t("forecast.hours", { n: h }) }))}
          />
          <label className="until">
            {t("forecast.asOf")}
            <input type="datetime-local" value={asOf} onChange={(e) => setAsOf(e.target.value)} />
          </label>
        </div>
        {view.error ? (
          <Problem error={view.error} retry={() => view.refetch()} />
        ) : view.data ? (
          <ForecastResult view={view.data} />
        ) : (
          <p className="quiet">{t("loading")} …</p>
        )}
      </div>
    </div>
  );
}

function ForecastResult({ view }: { view: ForecastView }) {
  const text = useText();
  const { t, full, number } = text;
  const now = useNow();
  const { observed, official, local, change } = view;
  const unit = observed.series.unit;
  const last = observed.points.at(-1);
  const end = last ? Date.parse(last.at) : now;
  const measured: Line = {
    id: "observed",
    name: t("chart.observed"),
    colour: "observed",
    points: observed.points.filter((p) => Date.parse(p.at) > end - HISTORY_HOURS * 3_600_000),
  };
  const [far, setFar] = useState(false);
  const further = official.some((o) => o.points.some((p) => Date.parse(p.at) > end + NEAR_HOURS * 3_600_000));
  const lines: Line[] = [
    measured,
    ...official.map(
      (o, i): Line => ({
        id: o.series.id,
        name: titleOf(text, o.series),
        colour: "official",
        dashed: i > 0,
        // Two weeks would press the recent past into a corner.
        points: far ? o.points : o.points.filter((p) => Date.parse(p.at) <= end + NEAR_HOURS * 3_600_000),
      }),
    ),
    ...(local ? [{ id: "local", name: t("forecast.local"), colour: "local", dashed: true, points: local.points } as Line] : []),
  ].filter((l) => l.points.length > 0);
  return (
    <div className="stack">
      {change && (
        <p className="lead">
          {t(`change.${change.class}`, {
            change: `${change.change > 0 ? "+" : ""}${number(change.change)} ${unit}`,
            hours: number(change.window_secs / 3600, 0),
            typical: `${number(change.typical_change)} ${unit}`,
          })}
        </p>
      )}
      <SeriesChart lines={lines} unit={unit} now={last ? end : now} label={observed.series.place} height={320} />
      {further && (
        <label className="check">
          <input type="checkbox" checked={far} onChange={(e) => setFar(e.target.checked)} />
          {t("forecast.far")}
        </label>
      )}
      <section className="columns">
        <div>
          <h2>{t("forecast.officialTitle")}</h2>
          {official.length ? (
            official.map((o) => (
              <div key={o.series.id} className="stack">
                {o.series.title && <h3>{titleOf(text, o.series)}</h3>}
                <Facts
                  rows={[
                    [t("forecast.issued"), o.points[0]?.issued && full(o.points[0].issued)],
                    [t("forecast.until"), o.points.at(-1) && full(o.points.at(-1)?.at as string)],
                    [t("forecast.matched"), number(o.evaluation.matched, 0)],
                  ]}
                />
                {o.evaluation.scores ? (
                  <Accuracy scores={o.evaluation.scores.by_lead} overall={o.evaluation.scores.overall} unit={unit} />
                ) : (
                  <p className="quiet">{t("forecast.notYet")}</p>
                )}
              </div>
            ))
          ) : (
            <p className="quiet">{t("forecast.noOfficial")}</p>
          )}
        </div>
        <div>
          <h2>{t("forecast.localTitle")}</h2>
          {local ? (
            <div className="stack">
              <Facts
                rows={[
                  [t("forecast.model"), `${name(text, local.model.id, local.model.description)} (${local.model.version})`],
                  [t("forecast.issued"), full(local.issued)],
                  [t("forecast.dataUntil"), full(local.data_available_until)],
                  [t("forecast.tested"), full(local.tested_from)],
                  [t("forecast.filled"), `${number(local.filled_share * 100)} %`],
                ]}
              />
              <Accuracy scores={local.performance.by_lead} overall={local.performance.overall} unit={unit} />
              <details>
                <summary>{t("forecast.candidates")}</summary>
                <table>
                  <thead>
                    <tr>
                      <th>{t("forecast.model")}</th>
                      <th className="number">{t("forecast.validation")}</th>
                      <th className="number">{t("forecast.test")}</th>
                    </tr>
                  </thead>
                  <tbody>
                    {local.candidates.map((c) => (
                      <tr key={c.model.id}>
                        <td>{name(text, c.model.id, c.model.description)}</td>
                        <td className="number">{c.validation ? number(c.validation.overall.mae, 2) : "–"}</td>
                        <td className="number">{c.test ? number(c.test.overall.mae, 2) : "–"}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </details>
              <ul className="notes">
                {local.limitations.map((l) => (
                  <li key={l}>{l}</li>
                ))}
              </ul>
            </div>
          ) : (
            <p className="quiet">{view.local_unavailable ?? t("forecast.noLocal")}</p>
          )}
        </div>
      </section>
      <p className="quiet">{t("forecast.warning")}</p>
    </div>
  );
}

const titleOf = (text: ReturnType<typeof useText>, s: Series) =>
  s.title ? text.name("seriesTitle", s.title, s.title) : text.t("forecast.official");
const name = (text: ReturnType<typeof useText>, id: string, fallback: string) => text.name("model", id, fallback);

/** How far off earlier forecasts were, measured against what then happened. */
function Accuracy({ scores, overall, unit }: { scores: Metrics[]; overall: Metrics; unit: string }) {
  const { t, number } = useText();
  const lead = (m: Metrics) =>
    m.lead_up_to_h ? `${m.lead_over_h}–${m.lead_up_to_h} h` : m.lead_over_h ? `> ${m.lead_over_h} h` : t("forecast.all");
  const share = (v?: number | null) => (typeof v === "number" ? `${number(v * 100, 0)} %` : "–");
  return (
    <Scroller label={t("forecast.accuracy")}>
      <table>
        <caption className="sr">{t("forecast.accuracy")}</caption>
        <thead>
          <tr>
            <th>{t("forecast.lead")}</th>
            <th className="number" title={t("forecast.maeHelp")}>
              {t("forecast.mae")} ({unit})
            </th>
            <th className="number" title={t("forecast.biasHelp")}>
              {t("forecast.bias")}
            </th>
            <th className="number" title={t("forecast.coverageHelp")}>
              {t("forecast.coverage")}
            </th>
            <th className="number" title={t("forecast.skillHelp")}>
              {t("forecast.skill")}
            </th>
            <th className="number">n</th>
          </tr>
        </thead>
        <tbody>
          {[...scores, { ...overall, lead_over_h: 0, lead_up_to_h: null }].map((m) => (
            <tr key={lead(m)}>
              <td>{lead(m)}</td>
              <td className="number">{number(m.mae, 2)}</td>
              <td className="number">{number(m.bias, 2)}</td>
              <td className="number">{share(m.coverage)}</td>
              <td className="number">{share(m.skill)}</td>
              <td className="number">{number(m.n, 0)}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </Scroller>
  );
}
