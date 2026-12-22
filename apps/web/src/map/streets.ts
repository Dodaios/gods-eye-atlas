import type {
  ExpressionSpecification,
  LayerSpecification,
  RasterSourceSpecification,
  VectorSourceSpecification,
} from "maplibre-gl";
import { reader } from "#reader";
import { MAP, SANS, SERIF } from "./basemap";

/** From here on the street map takes over from the outlines that come with the program. */
export const STREETS_FROM = 7;

const source = { source: "streets" } as const;

export const streetSource = (): VectorSourceSpecification => ({
  type: "vector",
  tiles: [`${reader.tiles}streets/{z}/{x}/{y}`],
  minzoom: STREETS_FROM,
  maxzoom: 14,
});

export const satelliteSource = (): RasterSourceSpecification => ({
  type: "raster",
  tiles: [`${reader.tiles}satellite/{z}/{x}/{y}`],
  tileSize: 256,
  maxzoom: 9,
});

const width = (...stops: number[]): ExpressionSpecification =>
  ["interpolate", ["exponential", 1.5], ["zoom"], ...stops] as unknown as ExpressionSpecification;
const of = (...classes: string[]): ExpressionSpecification => ["match", ["get", "class"], classes, true, false];

const ROAD = { small: "#333f4b", middle: "#3f4d5b", large: "#52606e", rail: "#3a4652", building: "#364350", edge: "#4c5c6b" };

/** The ground: drawn above the outlines of the whole Earth and below all data. */
export function ground(): LayerSpecification[] {
  return [
    { id: "ground", type: "background", minzoom: STREETS_FROM, paint: { "background-color": MAP.land } },
    {
      ...source,
      id: "green",
      type: "fill",
      "source-layer": "landcover",
      filter: of("wood", "grass", "farmland", "wetland"),
      paint: {
        "fill-color": ["match", ["get", "class"], "wood", "#26352f", "#29342f"],
        "fill-opacity": 0.7,
        "fill-antialias": false,
      },
    },
    { ...source, id: "glacier", type: "fill", "source-layer": "landcover", filter: of("ice"), paint: { "fill-color": MAP.ice } },
    {
      ...source,
      id: "built-up",
      type: "fill",
      "source-layer": "landuse",
      filter: of("residential", "suburb", "neighbourhood", "commercial", "industrial"),
      paint: { "fill-color": "#2e3841", "fill-opacity": 0.8 },
    },
    { ...source, id: "parks", type: "fill", "source-layer": "park", paint: { "fill-color": "#26352f", "fill-opacity": 0.6 } },
    { ...source, id: "water", type: "fill", "source-layer": "water", paint: { "fill-color": MAP.shelf } },
    {
      ...source,
      id: "waterways",
      type: "line",
      "source-layer": "waterway",
      paint: { "line-color": MAP.river, "line-width": width(8, 0.5, 14, 2.5) },
    },
  ];
}

/** Roads, rails, buildings and borders. */
export function streets(): LayerSpecification[] {
  const road = (id: string, minzoom: number, classes: string[], colour: string, ...w: number[]): LayerSpecification => ({
    ...source,
    id,
    type: "line",
    "source-layer": "transportation",
    minzoom,
    filter: of(...classes),
    layout: { "line-cap": "round", "line-join": "round" },
    paint: { "line-color": colour, "line-width": width(...w) },
  });
  return [
    {
      ...source,
      id: "runways",
      type: "line",
      "source-layer": "aeroway",
      filter: of("runway", "taxiway"),
      paint: {
        "line-color": ROAD.middle,
        "line-width": [
          "interpolate",
          ["exponential", 2],
          ["zoom"],
          10,
          ["match", ["get", "class"], "runway", 1.5, 0.4],
          16,
          ["match", ["get", "class"], "runway", 50, 14],
        ] as unknown as ExpressionSpecification,
      },
    },
    {
      ...source,
      id: "buildings",
      type: "fill",
      "source-layer": "building",
      minzoom: 13,
      paint: {
        "fill-color": ROAD.building,
        "fill-outline-color": ROAD.edge,
        "fill-opacity": ["interpolate", ["linear"], ["zoom"], 13, 0, 14, 1],
      },
    },
    road("roads-small", 12, ["minor", "service", "track", "path", "pedestrian"], ROAD.small, 12, 0.4, 14, 1.4, 17, 9),
    road("roads-middle", 9, ["secondary", "tertiary"], ROAD.middle, 9, 0.4, 12, 1.2, 17, 13),
    road("roads-large", STREETS_FROM, ["motorway", "trunk", "primary"], ROAD.large, 7, 0.5, 10, 1.4, 14, 4, 17, 18),
    {
      ...road("rails", 10, ["rail", "transit"], ROAD.rail, 10, 0.6, 16, 2),
      paint: { "line-color": ROAD.rail, "line-width": width(10, 0.6, 16, 2), "line-dasharray": [3, 2] },
    } as LayerSpecification,
    {
      ...source,
      id: "street-borders",
      type: "line",
      "source-layer": "boundary",
      filter: ["all", ["<=", ["coalesce", ["get", "admin_level"], 99], 4], ["!=", ["get", "maritime"], 1]],
      paint: {
        "line-color": ["match", ["get", "admin_level"], 2, MAP.border, MAP.region],
        "line-width": ["match", ["get", "admin_level"], 2, 1.4, 0.8],
        "line-dasharray": [4, 2],
      },
    },
  ];
}

export function streetLabels(language: "en" | "de"): LayerSpecification[] {
  const name = ["coalesce", ["get", `name:${language}`], ["get", "name:latin"], ["get", "name"]] as unknown as string;
  const halo = { "text-halo-color": MAP.halo, "text-halo-width": 1.3 };
  return [
    {
      ...source,
      id: "water-names",
      type: "symbol",
      "source-layer": "water_name",
      minzoom: 9,
      layout: { "text-field": name, "text-font": [SERIF], "text-size": 13, "text-max-width": 6 },
      paint: { "text-color": MAP.sea, "text-halo-color": "rgba(13,26,38,0.6)", "text-halo-width": 1 },
    },
    {
      ...source,
      id: "street-names",
      type: "symbol",
      "source-layer": "transportation_name",
      minzoom: 12.5,
      layout: {
        "symbol-placement": "line",
        "text-field": name,
        "text-font": [SANS],
        "text-size": ["interpolate", ["linear"], ["zoom"], 12, 10, 17, 13],
        "symbol-spacing": 280,
      },
      paint: { "text-color": MAP.minor, ...halo },
    },
    {
      ...source,
      id: "town-names",
      type: "symbol",
      "source-layer": "place",
      minzoom: STREETS_FROM,
      filter: of("city", "town", "village", "suburb", "neighbourhood", "quarter"),
      layout: {
        "text-field": name,
        "text-font": [SANS],
        "text-size": [
          "interpolate",
          ["linear"],
          ["zoom"],
          7,
          ["match", ["get", "class"], "city", 13, 10.5],
          14,
          ["match", ["get", "class"], "city", 20, "town", 16, 12.5],
        ] as unknown as ExpressionSpecification,
        "symbol-sort-key": ["coalesce", ["get", "rank"], 99],
        "text-max-width": 7,
        "text-padding": 5,
      },
      paint: { "text-color": ["match", ["get", "class"], ["city", "town"], MAP.label, MAP.minor], ...halo },
    },
  ];
}
