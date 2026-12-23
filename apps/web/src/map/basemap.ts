import type { LayerSpecification, Map as MapLibre, StyleSpecification } from "maplibre-gl";
import { ground, STREETS_FROM, satelliteSource, streetLabels, streetSource, streets } from "./streets";

/** The colours of the map. The interface around it uses the same family (see app.css). */
export const MAP = {
  shelf: "#1a3043",
  slope: "#152838",
  deep: "#11212f",
  abyss: "#0d1a26",
  land: "#29323b",
  ice: "#3a4752",
  lake: "#152838",
  river: "#24455c",
  coast: "#76899b",
  border: "#647484",
  region: "#3b4753",
  label: "#c3ccd6",
  minor: "#97a4b1",
  sea: "#8fabc2",
  halo: "#121a22",
  picked: "#f3ead7",
} as const;

export const SANS = "Archivo Variable";
export const SERIF = "Atlas Marine";

/** Data is inserted below these layers, so that lines and names stay readable on top of it. */
export const BELOW_LINES = "rivers";
export const BELOW_LABELS = "marine-labels";

const tiles = { source: "world" } as const;

/** What the map can show beyond the outlines that come with the program. */
export type Detail = {
  streets: boolean;
  satellite: boolean;
  /** Without the internet only pieces seen before are there, so the outlines stay below them. */
  offline?: boolean;
};

const OUTLINES = ["rivers", "regions", "coast", "borders", "disputed", "place-labels"];

/** Shows the outlines of the whole Earth also from close by, where pieces of the street map are missing. */
export function keepOutlines(map: MapLibre, keep: boolean) {
  if (!map.getLayer("ground")) return;
  map.setLayoutProperty("ground", "visibility", keep ? "none" : "visible");
  for (const id of OUTLINES) map.setLayerZoomRange(id, map.getLayer(id)?.minzoom ?? 0, keep ? 24 : STREETS_FROM);
}

export function basemap(language: "en" | "de", detail: Detail): StyleSpecification {
  // Where streets are drawn, the coarse lines of the whole Earth would only stand beside them.
  const until = detail.streets ? { maxzoom: STREETS_FROM } : {};
  const name = ["coalesce", ["get", `name_${language}`], ["get", "name_en"]] as unknown as string;
  const layers: LayerSpecification[] = [
    { id: "sea", type: "background", paint: { "background-color": MAP.shelf } },
    {
      ...tiles,
      id: "bathymetry",
      type: "fill",
      "source-layer": "bathy",
      paint: { "fill-color": ["match", ["get", "depth"], 200, MAP.slope, 2000, MAP.deep, MAP.abyss], "fill-antialias": false },
    },
    { ...tiles, id: "land", type: "fill", "source-layer": "land", paint: { "fill-color": MAP.land } },
    { ...tiles, id: "ice", type: "fill", "source-layer": "ice", paint: { "fill-color": MAP.ice, "fill-opacity": 0.7 } },
    { ...tiles, id: "lakes", type: "fill", "source-layer": "lakes", paint: { "fill-color": MAP.lake } },
    ...(detail.streets ? ground() : []),
    ...(detail.satellite
      ? [
          {
            id: "satellite",
            type: "raster",
            source: "satellite",
            // A picture of 375 m per point has nothing to say about a street.
            paint: { "raster-opacity": ["interpolate", ["linear"], ["zoom"], 9, 1, 12, 0], "raster-saturation": -0.15 },
          } as LayerSpecification,
        ]
      : []),
    {
      ...tiles,
      ...until,
      id: "rivers",
      type: "line",
      "source-layer": "rivers",
      minzoom: 2.5,
      paint: { "line-color": MAP.river, "line-width": ["interpolate", ["linear"], ["zoom"], 3, 0.4, 8, 1.8] },
    },
    {
      ...tiles,
      ...until,
      id: "regions",
      type: "line",
      "source-layer": "admin1",
      minzoom: 3.5,
      paint: { "line-color": MAP.region, "line-width": 0.7, "line-dasharray": [3, 2] },
    },
    {
      ...tiles,
      ...until,
      id: "coast",
      type: "line",
      "source-layer": "land",
      paint: { "line-color": MAP.coast, "line-width": ["interpolate", ["linear"], ["zoom"], 0, 0.4, 6, 1] },
    },
    {
      ...tiles,
      ...until,
      id: "borders",
      type: "line",
      "source-layer": "borders",
      paint: { "line-color": MAP.border, "line-width": ["interpolate", ["linear"], ["zoom"], 0, 0.4, 6, 1.4] },
    },
    {
      ...tiles,
      ...until,
      id: "disputed",
      type: "line",
      "source-layer": "disputed",
      paint: { "line-color": MAP.border, "line-width": 1, "line-dasharray": [2, 2] },
    },
    ...(detail.streets ? streets() : []),
    {
      ...tiles,
      id: "marine-labels",
      type: "symbol",
      "source-layer": "marine",
      layout: {
        "text-field": name,
        "text-font": [SERIF],
        "text-size": ["interpolate", ["linear"], ["zoom"], 0, ["match", ["get", "rank"], 0, 12, 11], 6, 16],
        "text-letter-spacing": 0.08,
        "text-max-width": 7,
      },
      paint: { "text-color": MAP.sea, "text-halo-color": "rgba(13,26,38,0.55)", "text-halo-width": 1, "text-halo-blur": 1 },
    },
    {
      ...tiles,
      ...until,
      id: "place-labels",
      type: "symbol",
      "source-layer": "places",
      minzoom: 3,
      layout: {
        "text-field": ["get", "name"],
        "text-font": [SANS],
        "text-size": ["interpolate", ["linear"], ["zoom"], 3, 11, 9, ["case", [">", ["get", "pop"], 1_000_000], 17, 13]],
        "symbol-sort-key": ["get", "rank"],
        "text-padding": 4,
      },
      paint: { "text-color": MAP.minor, "text-halo-color": MAP.halo, "text-halo-width": 1.2 },
    },
    {
      ...tiles,
      id: "country-labels",
      type: "symbol",
      "source-layer": "country_labels",
      maxzoom: 7,
      layout: {
        "text-field": name,
        "text-font": [SANS],
        "text-size": ["interpolate", ["linear"], ["zoom"], 1, 11, 5, ["match", ["get", "rank"], [0, 1, 2], 18, [3, 4], 15, 12]],
        "symbol-sort-key": ["get", "rank"],
        "text-max-width": 7,
        "text-padding": 6,
      },
      paint: { "text-color": MAP.label, "text-halo-color": MAP.halo, "text-halo-width": 1.4, "text-halo-blur": 0.6 },
    },
    ...(detail.streets ? streetLabels(language) : []),
  ];
  return {
    version: 8,
    // Without `glyphs` the map draws names with the fonts of the page, so none have to be hosted.
    sources: {
      world: {
        type: "vector",
        url: `pmtiles://${new URL("basemap/world.pmtiles", document.baseURI)}`,
      },
      ...(detail.streets && { streets: streetSource() }),
      ...(detail.satellite && { satellite: satelliteSource() }),
    },
    layers,
  };
}
