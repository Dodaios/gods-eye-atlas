import { ChevronDown, Crosshair, Globe, Layers as LayersIcon, Trash2 } from "lucide-react";
import { type ReactNode, useState } from "react";
import { useStore } from "../app/store";
import type { LoadedLayer } from "../data/queries";
import type { Grid, LayerView } from "../data/schema";
import { useText } from "../i18n";
import { gradient, legendShare, SCALES } from "../map/weather";
import { Button, Choice, Mark, State, Switch } from "../ui";

const SHORT: Record<string, string> = {
  temperature_2m: "Temperature",
  precipitation_rate: "Precipitation",
  wind_speed_10m: "Wind",
};

export const isShown = (view: LayerView, choices: Record<string, boolean>) => choices[view.id] ?? view.visible_by_default;

export function Section({
  title,
  icon,
  children,
  open = true,
}: {
  title: string;
  icon: ReactNode;
  children: ReactNode;
  open?: boolean;
}) {
  return (
    <details className="section" open={open}>
      <summary>
        {icon}
        <h2>{title}</h2>
        <ChevronDown size={15} className="chevron" aria-hidden="true" />
      </summary>
      <div>{children}</div>
    </details>
  );
}

export function LayerPanel({
  views,
  loaded,
  grids,
  step,
  extra,
}: {
  views: LayerView[];
  loaded: LoadedLayer[];
  grids: Grid[];
  step?: Grid;
  extra?: ReactNode;
}) {
  const { t, name } = useText();
  const choices = useStore((s) => s.layers);
  const groups = [...new Set(views.map((v) => v.group))].sort();
  return (
    <div className="side-scroll">
      <Section title={t("side.layers")} icon={<LayersIcon size={16} aria-hidden="true" />}>
        {views.length === 0 && <p className="quiet">{t("side.noLayers")}</p>}
        {groups.map((g) => (
          <section key={g} className="layer-group">
            <h3>{name("group", g, g)}</h3>
            <ul>
              {views
                .filter((v) => v.group === g)
                .map((v) => (
                  <LayerRow key={v.id} view={v} on={isShown(v, choices)} loaded={loaded.find((l) => l.view.id === v.id)} />
                ))}
            </ul>
          </section>
        ))}
      </Section>
      <WeatherSection grids={grids} step={step} />
      <ViewsSection />
      {extra}
    </div>
  );
}

function LayerRow({ view, on, loaded }: { view: LayerView; on: boolean; loaded?: LoadedLayer }) {
  const { t, name, number } = useText();
  const { toggleLayer, heat, set, minMagnitude } = useStore();
  const title = name("layer", view.id, view.title);
  const quake = view.kind === "earthquake";
  const data = loaded?.data;
  // The state of the source already says these.
  const said = ["source_unavailable", "source_disabled", "awaiting_first_refresh"];
  const note =
    !data || said.includes(data.note)
      ? undefined
      : data.note !== "data"
        ? t(`note.${data.note}`)
        : t(data.binned ? "note.binned" : "note.count", { n: number(loaded?.total ?? data.total, 0) });
  return (
    <li className={on ? "on" : ""}>
      <div className="layer-row">
        <Mark style={view.style} />
        <div>
          <span>{title}</span>
          <small>
            <State state={view.state} />
            {on && (loaded?.failed ?? note)}
          </small>
        </div>
        <Switch on={on} onChange={(v) => toggleLayer(view.id, v)} label={title} />
      </div>
      {on && data?.note === "data" && (
        <div className="layer-options">
          <label>
            <input
              type="checkbox"
              checked={Boolean(heat[view.id])}
              onChange={(e) => set({ heat: { ...heat, [view.id]: e.target.checked } })}
            />
            {t("side.heat")}
          </label>
          {quake && (
            <label>
              {t("side.minMagnitude")}
              <select value={minMagnitude} onChange={(e) => set({ minMagnitude: Number(e.target.value) })}>
                {[0, 2.5, 4.5, 6].map((m) => (
                  <option key={m} value={m}>
                    {number(m)}
                  </option>
                ))}
              </select>
            </label>
          )}
        </div>
      )}
    </li>
  );
}

function WeatherSection({ grids, step }: { grids: Grid[]; step?: Grid }) {
  const { t, name, number, day, time, utc } = useText();
  const { weather, set } = useStore();
  const available = Object.keys(SCALES).filter((m) => grids.some((g) => g.metric === m));
  const change = (patch: Partial<typeof weather>) => set({ weather: { ...weather, ...patch } });
  const scale = weather.field ? SCALES[weather.field] : undefined;
  const wanted = Boolean(weather.field || weather.isobars || weather.wind);
  const moment = (at: string) => `${day(at)} ${time(at)}`;
  return (
    <Section title={t("side.weather")} icon={<CloudIcon />}>
      {available.length === 0 ? (
        <p className="quiet">{t("side.weatherOff")}</p>
      ) : (
        <>
          <Choice
            label={t("side.weather")}
            value={weather.field ?? ""}
            onChange={(field) => change({ field: field || undefined })}
            options={[
              { value: "", label: t("side.weatherNone") },
              ...available.map((m) => ({ value: m, label: name("shortMetric", m, SHORT[m] ?? m) })),
            ]}
          />
          {scale && step && (
            <div className="scale" role="img" aria-label={`${scale.ticks.join(", ")} ${step.unit}`}>
              <i style={{ background: gradient(scale.stops) }} />
              {scale.ticks.map((v) => (
                <span key={v} style={{ left: `${legendShare(scale.stops, v) * 100}%` }}>
                  {number(v)}
                </span>
              ))}
              <b>{step.unit}</b>
            </div>
          )}
          <div className="row-switch">
            <span>{t("side.isobars")}</span>
            <Switch on={weather.isobars} onChange={(isobars) => change({ isobars })} label={t("side.isobars")} />
          </div>
          <div className="row-switch">
            <span>{t("side.wind")}</span>
            <Switch on={weather.wind} onChange={(wind) => change({ wind })} label={t("side.wind")} />
          </div>
          {wanted && (
            <p className="quiet">
              {step
                ? `${t("side.weatherFor", { run: utc(step.issued), valid: moment(step.valid_at) })}. ${t("side.modelNote")}`
                : t("side.weatherMissing")}
            </p>
          )}
        </>
      )}
    </Section>
  );
}

function CloudIcon() {
  return (
    <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" aria-hidden="true">
      <path d="M3 8h9a3 3 0 1 0-3-3M3 12h14a3 3 0 1 1-3 3M3 16h6a2.5 2.5 0 1 1-2.5 2.5" strokeLinecap="round" />
    </svg>
  );
}

function ViewsSection() {
  const { t } = useText();
  const { savedViews, set, camera, layers, weather, flyTo } = useStore();
  const [title, setTitle] = useState<string>();
  return (
    <Section title={t("side.views")} icon={<Globe size={16} aria-hidden="true" />} open={savedViews.length > 0}>
      {savedViews.length === 0 && title === undefined && <p className="quiet">{t("side.noViews")}</p>}
      <ul className="views">
        {savedViews.map((v) => (
          <li key={v.id}>
            <button
              type="button"
              onClick={() => {
                set({ layers: v.layers, weather: v.weather });
                flyTo(v.camera);
              }}
            >
              <Crosshair size={14} aria-hidden="true" />
              {v.name}
            </button>
            <Button
              look="quiet"
              icon={<Trash2 size={14} />}
              aria-label={`${t("delete")}: ${v.name}`}
              onClick={() => set({ savedViews: savedViews.filter((o) => o.id !== v.id) })}
            />
          </li>
        ))}
      </ul>
      {title === undefined ? (
        <Button onClick={() => setTitle("")}>{t("side.saveView")}</Button>
      ) : (
        <form
          className="inline-form"
          onSubmit={(e) => {
            e.preventDefault();
            if (!title.trim() || !camera) return;
            set({ savedViews: [...savedViews, { id: crypto.randomUUID(), name: title.trim(), camera, layers, weather }] });
            setTitle(undefined);
          }}
        >
          <input
            // biome-ignore lint/a11y/noAutofocus: the field appears because the reader asked for it
            autoFocus
            value={title}
            onChange={(e) => setTitle(e.target.value)}
            aria-label={t("side.viewName")}
            placeholder={t("side.viewName")}
            maxLength={80}
          />
          <Button type="submit" look="main">
            {t("save")}
          </Button>
        </form>
      )}
    </Section>
  );
}
