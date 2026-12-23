import type { LayerQuery, Meta, Reader, SourceInfo } from "./reader";
import type { Grid, GridView, LayerData, LayerView, Place, RecordView, Series, SeriesView } from "./schema";

const files = new Map<string, Promise<unknown>>();

function load<T>(name: string): Promise<T> {
  let file = files.get(name);
  if (!file) {
    file = fetch(new URL(`data/${name}`, document.baseURI)).then((r) => {
      if (!r.ok) throw new Error(`${name}: ${r.status}`);
      return r.json();
    });
    file.catch(() => files.delete(name));
    files.set(name, file);
  }
  return file as Promise<T>;
}

/** The same replacement as in the program that writes the files. */
const fileName = (id: string) => id.replace(/[^A-Za-z0-9_-]/g, "_");
const stamp = (at: string) => at.replace(/[-:]/g, "").slice(0, 11);
const fold = (text: string) => text.normalize("NFD").replace(/\p{M}/gu, "").toLowerCase();

async function findRecord(id: string): Promise<RecordView> {
  const layers = await load<LayerView[]>("layers.json");
  for (const layer of layers.filter((l) => id.startsWith(`${l.source_id}:`))) {
    const record = (await load<RecordView[]>(`records/${layer.id}.json`)).find((r) => r.id === id);
    if (record) return record;
  }
  throw new Error("This record is not part of the published snapshot.");
}

/** A field for another part of the day would be misleading. The same limit as in the program. */
const MAX_AWAY_MS = 7 * 3_600_000;

/** The value between the four nearest cells, or nothing outside the field and next to missing cells. */
export function sample({ bbox: b, width, height, values }: GridView, lon: number, lat: number): number | undefined {
  const x = ((lon - b.west) / (b.east - b.west)) * (width - 1);
  const y = ((b.north - lat) / (b.north - b.south)) * (height - 1);
  if (!(x >= 0 && x <= width - 1 && y >= 0 && y <= height - 1)) return undefined;
  const [x0, y0] = [Math.floor(x), Math.floor(y)];
  const [x1, y1] = [Math.min(x0 + 1, width - 1), Math.min(y0 + 1, height - 1)];
  const [fx, fy] = [x - x0, y - y0];
  // A missing neighbour matters only if the place really lies between it and the others.
  const part = (i: number, j: number, weight: number) => (weight === 0 ? 0 : (values[j * width + i] ?? Number.NaN) * weight);
  const v = part(x0, y0, (1 - fx) * (1 - fy)) + part(x1, y0, fx * (1 - fy)) + part(x0, y1, (1 - fx) * fy) + part(x1, y1, fx * fy);
  return Number.isFinite(v) ? v : undefined;
}

/** Reads the static files of `atlas publish`. It has no way to change anything. */
export const reader: Reader = {
  hasHistory: false,
  hasParts: false,
  meta: () => load<Meta>("meta.json").then((m) => ({ ...m, offline: false })),
  sources: () => load<SourceInfo[]>("sources.json"),
  layers: () => load<LayerView[]>("layers.json"),
  layer: async (id: string, query: LayerQuery) => {
    const all = await load<LayerData>(`layers/${id}.json`);
    const { min_value: least } = query;
    // A summary holds counts and no values, so there is nothing to compare.
    if (least === undefined || all.binned) return all;
    const features = all.features.filter((f) => ((f as { properties: { value?: number } }).properties.value ?? 0) >= least);
    return { ...all, features, total: features.length };
  },
  record: findRecord,
  revisions: async () => [],
  preview: () => undefined,
  grids: () => load<Grid[]>("grids.json"),
  grid: (metric, at) => load<GridView>(`grids/${fileName(metric)}-${stamp(at)}.json`),
  weather: async (lat, lon, at) => {
    const moment = at ? Date.parse(at) : Date.now();
    const nearest = new Map<string, Grid>();
    for (const g of await load<Grid[]>("grids.json")) {
      const known = nearest.get(g.metric);
      const away = (x: Grid) => Math.abs(Date.parse(x.valid_at) - moment);
      if (away(g) <= MAX_AWAY_MS && (!known || away(g) < away(known))) nearest.set(g.metric, g);
    }
    const found = await Promise.all(
      [...nearest.values()].map(async (g) => {
        const field = await reader.grid(g.metric, g.valid_at);
        const value = sample(field, lon, lat);
        const { metric, label, unit, valid_at, issued, source_id } = field;
        return value === undefined
          ? []
          : [{ metric, label, unit, valid_at, issued, source_id, value: Math.round(value * 10) / 10 }];
      }),
    );
    return found.flat();
  },
  places: async (q) => {
    const wanted = fold(q.trim());
    const places = await load<Place[]>("places.json");
    return places.filter((p) => fold(p.name).startsWith(wanted)).slice(0, 8);
  },
  series: () => load<Series[]>("series.json"),
  seriesPoints: (id) => load<SeriesView>(`series/${fileName(id)}.json`),
  follow: () => () => {},
};
