import { client, ok } from "./api";
import type { Reader } from "./reader";
import type { Activity, LayerView } from "./schema";

const NO_LONGER_LIVE = 45_000;

export const reader: Reader = {
  hasHistory: true,
  hasParts: true,
  tiles: new URL("/api/v1/tiles/", location.href).href,
  meta: () => ok(client.GET("/api/v1/meta")),
  sources: () => ok(client.GET("/api/v1/sources")),
  // The client library forgets that the pairs of a style have exactly two parts.
  layers: () => ok(client.GET("/api/v1/layers")) as Promise<unknown> as Promise<LayerView[]>,
  layer: (id, query) => ok(client.GET("/api/v1/layers/{id}", { params: { path: { id }, query } })),
  record: (id) => ok(client.GET("/api/v1/records/{id}", { params: { path: { id } } })),
  revisions: (id) => ok(client.GET("/api/v1/records/{id}/revisions", { params: { path: { id } } })),
  preview: (r, view = 0) => {
    const address = `/api/v1/records/${encodeURIComponent(r.id)}/preview`;
    if (r.kind === "camera") return `${address}?view=${view}`;
    return r.kind === "satellite_scene" && r.attributes?.thumbnail_url ? address : undefined;
  },
  look: (id, [west, south, east, north]) =>
    ok(client.POST("/api/v1/layers/{id}/look", { params: { path: { id } }, body: { bbox: { west, south, east, north } } })),
  grids: () => ok(client.GET("/api/v1/grids")),
  grid: (id, at) => ok(client.GET("/api/v1/grids/{id}", { params: { path: { id }, query: { at } } })),
  weather: (lat, lon, at) => ok(client.GET("/api/v1/weather", { params: { query: { lat, lon, at } } })),
  places: (q) => ok(client.GET("/api/v1/places", { params: { query: { q, limit: 8 } } })),
  series: () => ok(client.GET("/api/v1/series")),
  seriesPoints: (id, query) => ok(client.GET("/api/v1/series/{id}", { params: { path: { id }, query } })),
  follow(onEntry, onConnection) {
    const stream = new EventSource("/api/v1/activity/stream");
    let quiet: ReturnType<typeof setTimeout> | undefined;
    const heard = () => {
      clearTimeout(quiet);
      quiet = setTimeout(() => onConnection(stream.readyState === EventSource.OPEN), NO_LONGER_LIVE);
    };
    stream.onopen = () => onConnection(true);
    stream.onerror = () => onConnection(false);
    stream.addEventListener("activity", (e) => {
      heard();
      onEntry(JSON.parse(e.data) as Activity);
    });
    // The server dropped entries because this page was too slow, so everything is loaded again.
    stream.addEventListener("gap", () => onConnection(true));
    return () => {
      clearTimeout(quiet);
      stream.close();
    };
  },
};
