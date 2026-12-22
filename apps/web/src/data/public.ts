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

/** Reads the static files of `atlas publish`. It has no way to change anything. */
export const reader: Reader = {
  hasHistory: false,
  meta: () => load<Meta>("meta.json").then((m) => ({ ...m, offline: false })),
  sources: () => load<SourceInfo[]>("sources.json"),
  layers: () => load<LayerView[]>("layers.json"),
  layer: async (id: string, query: LayerQuery) => {
    const all = await load<LayerData>(`layers/${id}.json`);
    const { min_value: least } = query;
    if (least === undefined) return all;
    const features = all.features.filter((f) => ((f as { properties: { value?: number } }).properties.value ?? 0) >= least);
    return { ...all, features };
  },
  record: findRecord,
  revisions: async () => [],
  preview: () => undefined,
  grids: () => load<Grid[]>("grids.json"),
  grid: (metric, at) => load<GridView>(`grids/${fileName(metric)}-${stamp(at)}.json`),
  weather: async () => [],
  places: async (q) => {
    const wanted = fold(q.trim());
    const places = await load<Place[]>("places.json");
    return places.filter((p) => fold(p.name).startsWith(wanted)).slice(0, 8);
  },
  series: () => load<Series[]>("series.json"),
  seriesPoints: (id) => load<SeriesView>(`series/${fileName(id)}.json`),
  follow: () => () => {},
};
