import type { ImageSource, Map as MapLibre } from "maplibre-gl";
import { BELOW_LABELS } from "./basemap";

type Corner = [lon: number, lat: number];
export type Corners = [northWest: Corner, northEast: Corner, southEast: Corner, southWest: Corner];

/** The corners of a satellite picture, if the record has them. A picture across the 180th meridian stays in one piece. */
export function imageCorners(value: unknown): Corners | undefined {
  if (!Array.isArray(value) || value.length !== 4) return undefined;
  const fine = value.every(
    (c) => Array.isArray(c) && c.length === 2 && c.every((x) => typeof x === "number" && Number.isFinite(x)),
  );
  if (!fine) return undefined;
  const [first] = value as Corners;
  return (value as Corners).map(([lon, lat]) => [lon - Math.round((lon - first[0]) / 360) * 360, lat]) as Corners;
}

/** Lays the picture of a scene on the map, over the areas and under marks and names, or takes it away. */
export function showScene(map: MapLibre, picture?: { url: string; corners: Corners }) {
  const source = map.getSource<ImageSource>("scene");
  if (!picture) {
    if (map.getLayer("scene")) map.removeLayer("scene");
    if (source) map.removeSource("scene");
    return;
  }
  const { url, corners: coordinates } = picture;
  if (source) return void source.updateImage({ url, coordinates });
  map.addSource("scene", { type: "image", url, coordinates });
  map.addLayer({ id: "scene", type: "raster", source: "scene", paint: { "raster-fade-duration": 0 } }, BELOW_LABELS);
}
