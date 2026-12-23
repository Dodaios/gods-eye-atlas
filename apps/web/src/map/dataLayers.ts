import type { Feature, FeatureCollection, Geometry, Point, Position } from "geojson";
import type { ExpressionSpecification, GeoJSONSource, Map as MapLibre, SourceSpecification } from "maplibre-gl";
import type { LayerData, LayerStyle, LayerView } from "../data/schema";
import { BELOW_LABELS, MAP, SANS } from "./basemap";
import { markName } from "./marks";

export type Properties = {
  id?: string;
  title?: string;
  value?: number | null;
  unit?: string | null;
  t?: number;
  count?: number;
  /** Degrees clockwise from north, of what moves. */
  heading?: number;
};
export type DataFeature = Feature<Geometry, Properties>;

const PREFIX = "data:";
const parts = ["area", "edge", "heat", "ring", "mark", "group", "group-count"] as const;
export const layerName = (id: string, part: (typeof parts)[number]) => `${PREFIX}${id}:${part}`;
/** Which data layer a map layer belongs to. */
export const ownerOf = (mapLayer: string) => mapLayer.slice(PREFIX.length, mapLayer.lastIndexOf(":"));
/** The parts a pointer can hit. */
export const targets = (map: MapLibre, ids: string[]) =>
  ids
    .flatMap((id) => [layerName(id, "mark"), layerName(id, "ring"), layerName(id, "group"), layerName(id, "area")])
    .filter((l) => map.getLayer(l));

function middle(geometry: Geometry): Position | undefined {
  const box = [180, 90, -180, -90] as [number, number, number, number];
  // The same counted from Greenwich to the east only, for areas on both sides of the 180th meridian.
  let [near, far] = [360, 0];
  const visit = (c: unknown): void => {
    if (!Array.isArray(c)) return;
    if (typeof c[0] === "number") {
      const [x, y] = c as [number, number];
      box[0] = Math.min(box[0], x);
      box[1] = Math.min(box[1], y);
      box[2] = Math.max(box[2], x);
      box[3] = Math.max(box[3], y);
      near = Math.min(near, (x + 360) % 360);
      far = Math.max(far, (x + 360) % 360);
    } else c.forEach(visit);
  };
  if (geometry.type === "GeometryCollection") return undefined;
  visit(geometry.coordinates);
  if (box[0] > box[2]) return undefined;
  const lat = (box[1] + box[3]) / 2;
  const width = box[2] - box[0];
  if (box[0] <= -180 && box[2] >= 180 && far - near < width) return [(((near + far) / 2 + 180) % 360) - 180, lat];
  return [(box[0] + box[2]) / 2, lat];
}

/** Points to draw and count, and the outlines behind them. An area also gets a point to be seen from afar. */
export function split(data: LayerData) {
  const points: Feature<Point, Properties>[] = [];
  const shapes: DataFeature[] = [];
  for (const f of data.features as DataFeature[]) {
    if (f.geometry.type === "Point") {
      points.push(f as Feature<Point, Properties>);
      continue;
    }
    shapes.push(f);
    const centre = middle(f.geometry);
    if (centre) points.push({ type: "Feature", properties: f.properties, geometry: { type: "Point", coordinates: centre } });
  }
  return { points, shapes };
}

function steps<T extends string | number>(pairs: [number, T][] | undefined, fallback: T): T | ExpressionSpecification {
  if (!pairs?.length) return fallback;
  const rest = pairs.slice(1).flat();
  const first = (pairs[0] as [number, T])[1];
  if (!rest.length) return first;
  return ["step", ["coalesce", ["get", "value"], -1e9], first, ...rest] as unknown as ExpressionSpecification;
}

const colours = (s: LayerStyle) => steps(s.color_by_value as [number, string][] | undefined, s.color);

function radius(s: LayerStyle, zoom: number): number | ExpressionSpecification {
  const pairs = s.radius_by_value as [number, number][] | undefined;
  if (!pairs?.length) return 6 * zoom;
  const flat = pairs.flatMap(([v, r]) => [v, r * zoom]);
  return ["interpolate", ["linear"], ["coalesce", ["get", "value"], 0], ...flat] as unknown as ExpressionSpecification;
}

/** Stations and airports are counted where they overlap. Rings, fires and aircraft overlap on purpose: density is the message. */
const OVERLAP = ["aircraft", "fire"];
const clusters = (view: LayerView) => view.style.shape !== "ring" && !OVERLAP.includes(view.kind);

const empty: FeatureCollection = { type: "FeatureCollection", features: [] };

export function removeLayer(map: MapLibre, id: string) {
  for (const part of parts) if (map.getLayer(layerName(id, part))) map.removeLayer(layerName(id, part));
  for (const s of ["points", "shapes"]) if (map.getSource(`${PREFIX}${id}:${s}`)) map.removeSource(`${PREFIX}${id}:${s}`);
}

function addLayer(map: MapLibre, view: LayerView, heat: boolean, summed: boolean) {
  const { id, style } = view;
  const [points, shapes] = [`${PREFIX}${id}:points`, `${PREFIX}${id}:shapes`];
  const colour = colours(style);
  map.addSource(shapes, { type: "geojson", data: empty });
  map.addSource(points, {
    type: "geojson",
    data: empty,
    ...((clusters(view) || summed) &&
      !heat && {
        cluster: true,
        clusterRadius: 30,
        clusterMaxZoom: 14,
        clusterProperties: {
          count: ["+", ["coalesce", ["get", "count"], 1]],
          value: ["max", ["coalesce", ["get", "value"], -1e9]],
        },
      }),
  } as SourceSpecification);
  map.addLayer(
    {
      id: layerName(id, "area"),
      type: "fill",
      source: shapes,
      filter: ["==", ["geometry-type"], "Polygon"],
      paint: { "fill-color": colour, "fill-opacity": 0.03 },
    },
    BELOW_LABELS,
  );
  map.addLayer(
    {
      id: layerName(id, "edge"),
      type: "line",
      source: shapes,
      paint: { "line-color": colour, "line-width": ["match", ["geometry-type"], ["LineString", "MultiLineString"], 2.5, 1.2] },
    },
    BELOW_LABELS,
  );
  if (heat) {
    map.addLayer(
      {
        id: layerName(id, "heat"),
        type: "heatmap",
        source: points,
        paint: {
          "heatmap-weight": ["coalesce", ["get", "count"], 1],
          "heatmap-radius": ["interpolate", ["linear"], ["zoom"], 0, 9, 8, 42],
          "heatmap-intensity": ["interpolate", ["linear"], ["zoom"], 0, 0.6, 8, 2.2],
          "heatmap-opacity": 0.85,
          "heatmap-color": [
            "interpolate",
            ["linear"],
            ["heatmap-density"],
            0,
            "rgba(120,60,30,0)",
            0.15,
            "rgba(150,72,38,0.55)",
            0.5,
            "#e07a3c",
            1,
            "#ffe3c2",
          ],
        },
      },
      BELOW_LABELS,
    );
    return;
  }
  const single: ExpressionSpecification = ["!", ["has", "count"]];
  if (style.shape === "ring") {
    map.addLayer({
      id: layerName(id, "ring"),
      type: "circle",
      source: points,
      filter: single,
      layout: { "circle-sort-key": ["-", 0, ["coalesce", ["get", "value"], 0]] },
      paint: {
        "circle-radius": [
          "interpolate",
          ["linear"],
          ["zoom"],
          0,
          radius(style, 0.8),
          8,
          radius(style, 1.6),
        ] as ExpressionSpecification,
        "circle-color": colour,
        "circle-opacity": 0.22,
        "circle-stroke-color": colour,
        "circle-stroke-width": 1.3,
      },
    });
  } else {
    const image = steps(
      (style.color_by_value as [number, string][] | undefined)?.map(
        ([v, c]) => [v, markName(style.shape, c)] as [number, string],
      ),
      markName(style.shape, style.color),
    );
    map.addLayer({
      id: layerName(id, "mark"),
      type: "symbol",
      source: points,
      filter: single,
      layout: {
        "icon-image": image,
        "icon-size": OVERLAP.includes(view.kind)
          ? ["interpolate", ["linear"], ["zoom"], 0, 0.42, 4, 0.62, 8, 1]
          : ["interpolate", ["linear"], ["zoom"], 0, 0.8, 8, 1.1],
        "icon-rotate": ["coalesce", ["get", "heading"], 0],
        "icon-rotation-alignment": "map",
        "icon-allow-overlap": true,
        "icon-ignore-placement": true,
      },
    });
  }
  map.addLayer({
    id: layerName(id, "group"),
    type: "circle",
    source: points,
    filter: ["has", "count"],
    paint: {
      "circle-radius": ["interpolate", ["linear"], ["log10", ["max", 1, ["get", "count"]]], 0, 9, 1, 12, 2, 16, 4, 26],
      "circle-color": MAP.halo,
      "circle-opacity": 0.88,
      "circle-stroke-color": style.color,
      "circle-stroke-width": 1.6,
    },
  });
  map.addLayer({
    id: layerName(id, "group-count"),
    type: "symbol",
    source: points,
    filter: ["has", "count"],
    layout: {
      "text-field": [
        "case",
        [">=", ["get", "count"], 10_000],
        ["concat", ["to-string", ["round", ["/", ["get", "count"], 1000]]], "k"],
        ["to-string", ["get", "count"]],
      ],
      "text-font": [SANS],
      "text-size": 11.5,
      "text-allow-overlap": true,
      "text-ignore-placement": true,
    },
    paint: { "text-color": MAP.label },
  });
}

/** Brings the data layers of the map in line with what should be shown. */
export function syncLayers(
  map: MapLibre,
  shown: { view: LayerView; data?: LayerData; heat: boolean }[],
  done: Map<string, { key: string; data?: LayerData }>,
) {
  for (const id of done.keys()) {
    if (!shown.some((s) => s.view.id === id)) {
      removeLayer(map, id);
      done.delete(id);
    }
  }
  for (const { view, data, heat } of shown) {
    const summed = Boolean(data?.binned);
    const key = JSON.stringify([view.style, heat, summed]);
    let state = done.get(view.id);
    const fresh = state?.key !== key;
    if (!state || fresh) {
      removeLayer(map, view.id);
      addLayer(map, view, heat, summed);
      state = { key };
      done.set(view.id, state);
    }
    if (fresh || state.data !== data) {
      // A layer that is not meant for this distance has no data, and what it showed before goes.
      const { points, shapes } = data ? split(data) : { points: [], shapes: [] };
      map.getSource<GeoJSONSource>(`${PREFIX}${view.id}:points`)?.setData({ type: "FeatureCollection", features: points });
      map.getSource<GeoJSONSource>(`${PREFIX}${view.id}:shapes`)?.setData({ type: "FeatureCollection", features: shapes });
      // Two dozen layers with nothing to draw would still cost time in every picture.
      for (const part of parts) {
        const has = part === "area" || part === "edge" ? shapes.length : points.length;
        if (map.getLayer(layerName(view.id, part)))
          map.setLayoutProperty(layerName(view.id, part), "visibility", has ? "visible" : "none");
      }
      state.data = data;
    }
  }
}

/** What of a coarse report lies outside the area of an exact one about the same things. */
export function without(coarse: DataFeature[], exact: DataFeature[]): DataFeature[] {
  const at = (f: DataFeature) => (f.geometry.type === "Point" ? (f.geometry.coordinates as [number, number]) : undefined);
  const [first, ...more] = exact.map(at).filter((p) => p !== undefined);
  if (!first) return coarse;
  const box = [...first, ...first] as [number, number, number, number];
  for (const [x, y] of more) {
    box[0] = Math.min(box[0], x);
    box[1] = Math.min(box[1], y);
    box[2] = Math.max(box[2], x);
    box[3] = Math.max(box[3], y);
  }
  return coarse.filter((f) => {
    const p = at(f);
    return !p || p[0] < box[0] || p[0] > box[2] || p[1] < box[1] || p[1] > box[3];
  });
}
