import { useQuery } from "@tanstack/react-query";
import { ArrowLeft, Copy, Crosshair, ExternalLink } from "lucide-react";
import { type ReactNode, useMemo, useState } from "react";
import { reader } from "#reader";
import { RecordActions } from "#workspaces";
import { useStore } from "../app/store";
import { type Line, SeriesChart } from "../charts/SeriesChart";
import { type LoadedLayer, useRecord, useSeriesList, useSources } from "../data/queries";
import type { LayerView, RecordView } from "../data/schema";
import { type Text, useText } from "../i18n";
import type { DataFeature } from "../map/dataLayers";
import { imageCorners } from "../map/scene";
import { Ago, Button, Empty, Facts, Mark, Outside, Problem, State, useNow } from "../ui";
import { readable } from "./words";

const LISTED = 80;

export type Bounds = [west: number, south: number, east: number, north: number];

/** The contextual side of the map: what is in view, or everything known about one thing. */
export function DetailPanel({
  loaded,
  bounds,
  group,
  onBack,
}: {
  loaded: LoadedLayer[];
  bounds?: Bounds;
  group?: string[];
  onBack: () => void;
}) {
  const { t } = useText();
  const selection = useStore((s) => s.selection);
  if (selection?.type === "record") {
    return (
      <Page onBack={onBack}>
        <RecordDetails id={selection.id} loaded={loaded} />
      </Page>
    );
  }
  if (selection?.type === "point") {
    return (
      <Page onBack={onBack}>
        <PointDetails {...selection} />
      </Page>
    );
  }
  if (group) {
    return (
      <Page onBack={onBack}>
        <h2>{t("panel.group", { n: group.length })}</h2>
        <FeatureList items={pick(loaded, (f) => group.includes(String(f.properties.id)))} />
      </Page>
    );
  }
  return <InView loaded={loaded} bounds={bounds} />;
}

function Page({ onBack, children }: { onBack: () => void; children: ReactNode }) {
  const { t } = useText();
  return (
    <div className="detail">
      <Button look="quiet" icon={<ArrowLeft size={15} />} onClick={onBack} className="back">
        {t("panel.back")}
      </Button>
      {children}
    </div>
  );
}

type Item = { feature: DataFeature; view: LayerView };

function pick(loaded: LoadedLayer[], wanted: (f: DataFeature) => boolean): Item[] {
  return loaded
    .filter((l) => l.data && !l.data.binned)
    .flatMap((l) => ((l.data?.features ?? []) as DataFeature[]).filter(wanted).map((feature) => ({ feature, view: l.view })))
    .sort((a, b) => (b.feature.properties.t ?? 0) - (a.feature.properties.t ?? 0));
}

function inside(f: DataFeature, [west, south, east, north]: Bounds): boolean {
  let c: unknown = "coordinates" in f.geometry ? f.geometry.coordinates : undefined;
  while (Array.isArray(c) && Array.isArray(c[0])) c = c[0];
  if (!Array.isArray(c)) return false;
  const [lon, lat] = c as [number, number];
  // The view may reach past the date line, where the same place has another number.
  return lat >= south && lat <= north && [lon - 360, lon, lon + 360].some((x) => x >= west && x <= east);
}

function InView({ loaded, bounds }: { loaded: LoadedLayer[]; bounds?: Bounds }) {
  const { t } = useText();
  const items = useMemo(() => pick(loaded, (f) => !bounds || inside(f, bounds)), [loaded, bounds]);
  const silent = loaded.filter((l) => l.data?.note === "source_unavailable").map((l) => l.view.source_name);
  return (
    <div className="detail">
      <h2>{t("panel.inView")}</h2>
      {loaded.some((l) => l.data?.binned) && <p className="quiet">{t("panel.binned")}</p>}
      {items.length > 0 && <FeatureList items={items} />}
      {items.length === 0 && !loaded.some((l) => l.data?.binned) && (
        <Empty title={t("panel.inViewNone")}>{t("panel.inViewHelp")}</Empty>
      )}
      {silent.length > 0 && (
        <p className="quiet">
          {t("panel.silent", { names: silent.join(", ") })} <a href="#/sources">{t("nav.sources")}</a>
        </p>
      )}
    </div>
  );
}

function colourOf(view: LayerView, value?: number | null): string {
  const steps = (view.style.color_by_value ?? []) as [number, string][];
  return steps.findLast(([from]) => value != null && value >= from)?.[1] ?? view.style.color;
}

function FeatureList({ items }: { items: Item[] }) {
  const { t, number } = useText();
  const select = useStore((s) => s.select);
  return (
    <>
      <ul className="feature-list">
        {items.slice(0, LISTED).map(({ feature: { properties: p }, view }) => (
          <li key={p.id}>
            <button type="button" onClick={() => select({ type: "record", id: String(p.id) })}>
              <Mark style={view.style} colour={colourOf(view, p.value)} />
              <span>
                {p.title}
                {p.t && (
                  <small>
                    <Ago at={p.t} />
                  </small>
                )}
              </span>
              {typeof p.value === "number" && (
                <b>
                  {number(p.value)} <small>{p.unit}</small>
                </b>
              )}
            </button>
          </li>
        ))}
      </ul>
      {items.length > LISTED && <p className="quiet">{t("panel.first", { n: LISTED, total: number(items.length, 0) })}</p>}
    </>
  );
}

/** Only connects entries with each other and says nothing to people. */
const INTERNAL = new Set(["series_id", "observed_series_id", "status_code", "image_corners"]);

/** A value of unknown kind as plain text. It comes from outside, so it is never treated as markup. */
function plain(value: unknown, text: Text): ReactNode {
  if (typeof value === "number") return text.number(value, 3);
  if (typeof value === "boolean") return value ? "✓" : "–";
  if (typeof value === "string") {
    if (/^\d{4}-\d\d-\d\dT\d\d:\d\d/.test(value)) return text.full(value);
    if (/^https?:\/\//.test(value)) return <Outside href={value}>{new URL(value).hostname}</Outside>;
    return text.name("value", value, value);
  }
  if (Array.isArray(value)) return value.every((v) => typeof v !== "object") ? value.join(", ") : `${value.length}`;
  return undefined;
}

function RecordDetails({ id, loaded }: { id: string; loaded: LoadedLayer[] }) {
  const text = useText();
  const { t, name, number, full } = text;
  const record = useRecord(id);
  const sources = useSources().data;
  const r = record.data;
  if (record.isPending) return <p className="quiet">{t("loading")} …</p>;
  if (!r) return <Problem error={t("record.gone")} />;
  const source = sources?.find((s) => s.id === r.source_id);
  const view = loaded.find((l) => l.view.source_id === r.source_id && l.view.kind === r.kind)?.view;
  const attributes = Object.entries(r.attributes ?? {}).flatMap(([k, v]) =>
    INTERNAL.has(k) ? [] : [[name("attribute", k, readable(k)), plain(v, text)] as [string, ReactNode]],
  );
  const preview = reader.preview(r);
  return (
    <article>
      <header className="record-head">
        <p>
          {view && <Mark style={view.style} colour={colourOf(view, r.value)} />}
          {name("kind", r.kind, readable(r.kind))}
          {source && <State state={source.status.state} />}
        </p>
        <h2>{r.title}</h2>
        {r.status === "withdrawn" && <p className="warning">{t("record.withdrawn")}</p>}
        {typeof r.value === "number" && (
          <p className="big">
            {number(r.value, 2)} <span>{r.unit}</span>
            {typeof r.uncertainty === "number" && <small>± {number(r.uncertainty, 2)}</small>}
          </p>
        )}
        <p className="quiet">
          {full(r.event_time)} · <Ago at={r.event_time} />
        </p>
        {r.summary && <p>{r.summary}</p>}
      </header>
      <RecordActions record={r} />
      {preview && <Preview src={preview} corners={r.attributes?.image_corners} />}
      <RecordSeries record={r} />
      {attributes.length > 0 && (
        <section>
          <h3>{t("record.values")}</h3>
          <Facts rows={attributes} />
        </section>
      )}
      <section>
        <h3>{t("record.origin")}</h3>
        <Facts
          rows={[
            [
              t("record.source"),
              <Outside key="s" href={source?.provider_url}>
                {source ? `${source.name}, ${source.provider}` : r.source_id}
              </Outside>,
            ],
            [t("record.valid"), r.valid_from && r.valid_to && `${full(r.valid_from)} – ${full(r.valid_to)}`],
            [t("record.published"), r.published_at && full(r.published_at)],
            [t("record.retrieved"), full(r.retrieved_at)],
            [t("record.knownFrom"), full(r.known_from)],
            [t("record.quality"), r.quality && name("value", r.quality, r.quality)],
            [t("record.revision"), String(r.revision)],
            [
              t("record.license"),
              source && (
                <Outside key="l" href={source.license.url}>
                  {source.license.name}
                </Outside>
              ),
            ],
          ]}
        />
        {source && <p className="quiet">{source.license.attribution}</p>}
        {r.url && (
          <p>
            <Outside href={r.url}>
              {t("record.original")} <ExternalLink size={13} aria-hidden="true" />
            </Outside>
          </p>
        )}
      </section>
      {r.revision > 1 && <Revisions id={r.id} />}
    </article>
  );
}

function Preview({ src, corners }: { src: string; corners: unknown }) {
  const { t } = useText();
  const flyTo = useStore((s) => s.flyTo);
  const place = imageCorners(corners);
  const show = () => {
    if (place) flyTo({ lon: (place[0][0] + place[2][0]) / 2, lat: (place[0][1] + place[2][1]) / 2, zoom: 8 });
  };
  const [state, setState] = useState<"wait" | "there" | "failed">("wait");
  if (state === "failed") return null;
  return (
    <figure className="preview">
      <img src={src} alt={t("record.preview")} onLoad={() => setState("there")} onError={() => setState("failed")} />
      {state === "wait" && <figcaption>{t("record.previewWait")}</figcaption>}
      {state === "there" && place && (
        <Button icon={<Crosshair size={14} />} onClick={show}>
          {t("record.previewOnMap")}
        </Button>
      )}
    </figure>
  );
}

function RecordSeries({ record }: { record: RecordView }) {
  const { t, name } = useText();
  const now = useNow();
  const all = useSeriesList().data ?? [];
  const mine = all.filter((s) => s.record_id === record.id);
  const at = useStore((s) => s.at);
  const range = useStore((s) => s.range);
  const lines = useQuery({
    queryKey: ["record-series", record.id, mine.map((s) => s.id), at, range],
    enabled: mine.length > 0,
    queryFn: async () => {
      const from = new Date(Date.parse(at ?? new Date().toISOString()) - range * 3_600_000).toISOString();
      const views = await Promise.all(mine.map((s) => reader.seriesPoints(s.id, { from, as_of: at })));
      return views.map(
        (v): Line => ({
          id: v.series.id,
          name:
            v.series.kind === "observation"
              ? t("chart.observed")
              : name("seriesTitle", v.series.title ?? "", v.series.title ?? t("chart.median")),
          dashed: Boolean(v.points.some((p) => p.p10 != null)),
          points: v.points,
          colour: v.series.kind === "observation" ? "observed" : "official",
        }),
      );
    },
  });
  const first = mine[0];
  if (!first || !lines.data) return null;
  const title = name("metric", first.metric, readable(first.metric));
  return (
    <section>
      <h3>{t("record.series")}</h3>
      <SeriesChart lines={lines.data} unit={first.unit} now={now} label={`${title}, ${first.place}`} height={170} />
    </section>
  );
}

function Revisions({ id }: { id: string }) {
  const { t, full } = useText();
  const revisions = useQuery({ queryKey: ["revisions", id], queryFn: () => reader.revisions(id) });
  if (!revisions.data?.length) return null;
  return (
    <section>
      <h3>{t("record.revisions")}</h3>
      <ol className="revisions">
        {revisions.data.map((r) => (
          <li key={r.revision}>
            <b>{r.revision}</b>
            <span>
              {full(r.known_from)}
              {r.changed?.length ? <small>{t("record.changed", { fields: r.changed.map(readable).join(", ") })}</small> : null}
            </span>
          </li>
        ))}
      </ol>
    </section>
  );
}

function PointDetails({ lon, lat, name: title }: { lon: number; lat: number; name?: string }) {
  const { t, name, number, full, utc } = useText();
  const at = useStore((s) => s.at);
  const [copied, setCopied] = useState(false);
  const weather = useQuery({ queryKey: ["weather", lat, lon, at], queryFn: () => reader.weather(lat, lon, at) });
  const position = `${lat.toFixed(4)}, ${lon.toFixed(4)}`;
  const first = weather.data?.[0];
  // Speed says the same as its two parts, in a form people use.
  const values = weather.data?.filter((v) => !/^wind_[uv]_/.test(v.metric)) ?? [];
  return (
    <article>
      <header className="record-head">
        <h2>{title ?? t("point.title")}</h2>
        <p className="quiet">
          {position}
          <Button
            look="quiet"
            icon={<Copy size={14} />}
            aria-label={t("point.copy")}
            onClick={() => navigator.clipboard.writeText(position).then(() => setCopied(true))}
          />
          {copied && <span role="status">{t("point.copied")}</span>}
        </p>
      </header>
      <section>
        <h3>{t("point.weather")}</h3>
        {weather.error && <Problem error={weather.error} />}
        {first ? (
          <>
            <Facts rows={values.map((v) => [name("metric", v.metric, v.label), `${number(v.value)} ${v.unit}`])} />
            <p className="quiet">
              {t("side.weatherFor", { run: utc(first.issued), valid: full(first.valid_at) })}. {t("side.modelNote")}
            </p>
          </>
        ) : (
          !weather.isPending && !weather.error && <p className="quiet">{t("point.none")}</p>
        )}
      </section>
    </article>
  );
}
