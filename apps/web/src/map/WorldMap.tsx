import "maplibre-gl/dist/maplibre-gl.css";
import type { FeatureCollection } from "geojson";
import {
  addProtocol,
  type CanvasSource,
  type GeoJSONSource,
  type MapGeoJSONFeature,
  Map as MapLibre,
  NavigationControl,
  ScaleControl,
  setWorkerUrl,
} from "maplibre-gl";
import workerUrl from "maplibre-gl/dist/maplibre-gl-worker.mjs?url";
import { Protocol } from "pmtiles";
import { useEffect, useRef, useState } from "react";
import { reader } from "#reader";
import { useStore } from "../app/store";
import { type LoadedLayer, useRecord } from "../data/queries";
import type { GridView } from "../data/schema";
import { useText } from "../i18n";
import { titled } from "../panels/words";
import { BELOW_LABELS, BELOW_LINES, basemap, type Detail, keepOutlines, MAP, SANS, SERIF } from "./basemap";
import { ownerOf, type Properties, syncLayers, targets } from "./dataLayers";
import type { Frame } from "./frame";
import { drawMark, markName } from "./marks";
import { imageCorners, showScene } from "./scene";
import { arrows, EDGE, isobars, paint, SCALES } from "./weather";

setWorkerUrl(workerUrl);
addProtocol("pmtiles", new Protocol().tile);

export type Fields = { field?: GridView; pressure?: GridView; u?: GridView; v?: GridView };

type Hover = { x: number; y: number; title: string; value?: string; time?: string; more: number };

const none: FeatureCollection = { type: "FeatureCollection", features: [] };
const canDraw = () => Boolean(document.createElement("canvas").getContext("webgl2"));
/** The zoom at which the Earth fills the given space, as a map across it or as a ball inside it. */
const wholeEarth = (space: HTMLElement, globe: boolean) =>
  Math.log2(
    globe ? (Math.min(space.clientWidth, space.clientHeight) * 0.86 * Math.PI) / 512 : Math.max(320, space.clientWidth) / 512,
  );
/** The outlines that come with the program have nothing more to show beyond this. */
const PLAIN_ZOOM = 12;
const STREET_ZOOM = 18;
const arrowSpacing = (zoom: number) => (zoom < 2 ? 6 : zoom < 3 ? 4 : zoom < 4.5 ? 2 : 1);

type Props = {
  layers: LoadedLayer[];
  fields: Fields;
  /** Several entries at one place were chosen. */
  onGroup: (ids: string[]) => void;
  onMove: (bounds: Frame, zoom: number) => void;
  /** Whether streets and the daily satellite picture can be asked for. */
  detail?: Detail;
  /** Shows this part of the Earth instead of the part looked at last. */
  frame?: Frame;
};

const PLAIN: Detail = { streets: false, satellite: false };

export function WorldMap({ layers, fields, onGroup, onMove, detail = PLAIN, frame: framed }: Props) {
  const box = useRef<HTMLDivElement>(null);
  const map = useRef<MapLibre>(undefined);
  const drawn = useRef(new Map());
  const [ready, setReady] = useState(0);
  const [failed, setFailed] = useState(false);
  /** Pieces of the street map did not come. */
  const [gaps, setGaps] = useState(false);
  const [hover, setHover] = useState<Hover>();
  const [spacing, setSpacing] = useState(6);
  const text = useText();
  const { language, globe, heat, goal, selection } = useStore();
  const latest = useRef({ text, onGroup, onMove, ids: [] as string[] });
  latest.current = { text, onGroup, onMove, ids: layers.map((l) => l.view.id) };
  const own = useRef(!framed);
  const reached = useRef(framed && goal);

  useEffect(() => {
    if (!box.current) return;
    if (!canDraw()) {
      setFailed(true);
      return;
    }
    const { camera: saved } = useStore.getState();
    // The first visit begins with the whole Earth across the map; one tile covers it at 512 pixels.
    const camera = saved ?? { lon: 11, lat: 18, zoom: wholeEarth(box.current, false) };
    const m = new MapLibre({
      container: box.current,
      style: { version: 8, sources: {}, layers: [] },
      center: [camera.lon, camera.lat],
      zoom: camera.zoom,
      minZoom: own.current ? 0.6 : 0,
      maxZoom: PLAIN_ZOOM,
      attributionControl: false,
      // Nothing on this map is tilted, so two fingers can keep their usual meaning.
      maxPitch: 0,
      pitchWithRotate: false,
      dragRotate: false,
    });
    map.current = m;
    m.setMissingStyleImageResolver((id) => {
      const mark = drawMark(id);
      if (mark && !m.hasImage(id)) m.addImage(id, mark.data, { pixelRatio: mark.pixelRatio });
    });
    m.addControl(new NavigationControl({ showCompass: false }), "bottom-right");
    m.addControl(new ScaleControl({ maxWidth: 90 }), "bottom-left");
    const moved = () => {
      const { lng, lat } = m.getCenter().wrap();
      const b = m.getBounds();
      latest.current.onMove([b.getWest(), b.getSouth(), b.getEast(), b.getNorth()], m.getZoom());
      if (own.current) useStore.getState().set({ camera: { lon: lng, lat, zoom: m.getZoom() } });
      setSpacing(arrowSpacing(m.getZoom()));
    };
    let missed = 0;
    m.on("error", (e) => {
      if ((e as { sourceId?: string }).sourceId !== "streets") return console.error(e.error);
      missed++;
      setGaps(true);
    });
    m.on("movestart", () => {
      missed = 0;
    });
    m.on("idle", () => missed === 0 && setGaps(false));
    m.on("moveend", moved);
    m.on("resize", moved);
    moved();

    const hits = (point: { x: number; y: number }, reach: number) => {
      const around: [[number, number], [number, number]] = [
        [point.x - reach, point.y - reach],
        [point.x + reach, point.y + reach],
      ];
      const found = m.queryRenderedFeatures(around, { layers: targets(m, latest.current.ids) });
      // An area lies under everything, so a mark on it always wins.
      return found.sort((a, b) => Number(a.layer.type === "fill") - Number(b.layer.type === "fill"));
    };
    let frame = 0;
    m.on("mousemove", (e) => {
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(() => {
        const found = hits(e.point, 3);
        m.getCanvas().style.cursor = found.length ? "pointer" : "";
        setHover(found.length ? describe(found, e.point, latest.current.text) : undefined);
      });
    });
    m.on("mouseout", () => {
      cancelAnimationFrame(frame);
      setHover(undefined);
    });
    m.on("click", async (e) => {
      const { select } = useStore.getState();
      const found = hits(e.point, e.originalEvent.detail && matchMedia("(pointer: coarse)").matches ? 12 : 4);
      setHover(undefined);
      const first = found[0];
      const p = first?.properties as Properties & { cluster_id?: number };
      if (!first) return select({ type: "point", lon: e.lngLat.wrap().lng, lat: e.lngLat.lat });
      if (p.count === undefined) {
        const ids = [...new Set(found.filter((f) => f.properties.count === undefined).map((f) => String(f.properties.id)))];
        return ids.length > 1 && first.layer.type === "fill"
          ? latest.current.onGroup(ids)
          : select({ type: "record", id: String(p.id) });
      }
      const at = first.geometry.type === "Point" ? (first.geometry.coordinates as [number, number]) : e.lngLat;
      const source = m.getSource<GeoJSONSource>(first.source);
      if (p.cluster_id !== undefined && source) {
        const zoom = await source.getClusterExpansionZoom(p.cluster_id);
        // Members at the very same place never come apart, so they are listed instead.
        if (zoom > 14) {
          const members = await source.getClusterLeaves(p.cluster_id, 100, 0);
          return latest.current.onGroup(members.map((f) => String(f.properties?.id)).filter((id) => id !== "undefined"));
        }
        return void m.easeTo({ center: at, zoom });
      }
      m.easeTo({ center: at, zoom: m.getZoom() + 2 });
    });
    // Only for the automatic browser tests, which cannot see inside a canvas.
    (box.current as HTMLDivElement & { map?: MapLibre }).map = m;
    return () => {
      map.current = undefined;
      drawn.current.clear();
      m.remove();
    };
  }, []);

  const { streets, satellite, offline } = detail;
  // The style carries the language of the names, so another language is another style.
  useEffect(() => {
    const m = map.current;
    if (!m) return;
    let current = true;
    const apply = () => {
      if (!current) return;
      drawn.current.clear();
      m.setMaxZoom(streets ? STREET_ZOOM : PLAIN_ZOOM);
      m.setStyle(basemap(language, { streets, satellite }), { diff: false });
      m.once("style.load", () => {
        if (!current) return;
        addWeather(m);
        m.addSource("picked", { type: "geojson", data: none });
        m.addLayer({
          id: "picked-area",
          type: "line",
          source: "picked",
          filter: ["!=", ["geometry-type"], "Point"],
          paint: { "line-color": MAP.picked, "line-width": 2 },
        });
        m.addLayer({
          id: "picked-point",
          type: "circle",
          source: "picked",
          filter: ["==", ["geometry-type"], "Point"],
          paint: {
            "circle-radius": 13,
            "circle-color": "rgba(0,0,0,0)",
            "circle-stroke-color": MAP.picked,
            "circle-stroke-width": 2,
          },
        });
        setReady((n) => n + 1);
      });
    };
    // Names are drawn once and kept, so the fonts have to be there first.
    Promise.all([document.fonts.load(`16px "${SANS}"`), document.fonts.load(`16px "${SERIF}"`)]).then(apply, apply);
    return () => {
      current = false;
    };
  }, [language, streets, satellite]);

  useEffect(() => {
    if (map.current && ready) keepOutlines(map.current, Boolean(offline || gaps));
  }, [ready, offline, gaps]);

  const projected = useRef(globe);
  useEffect(() => {
    const m = map.current;
    if (!ready || !m) return;
    m.setProjection({ type: globe ? "globe" : "mercator" });
    // The same zoom shows a small ball or a wide map, so the overview is fitted again.
    if (projected.current !== globe && m.getZoom() < 2.5) m.easeTo({ zoom: wholeEarth(m.getContainer(), globe) });
    projected.current = globe;
  }, [globe, ready]);

  useEffect(() => {
    if (ready && map.current) {
      syncLayers(
        map.current,
        layers.map((l) => ({ view: l.view, data: l.data, heat: Boolean(heat[l.view.id]) })),
        drawn.current,
      );
      if (map.current.getLayer("scene")) map.current.moveLayer("scene", BELOW_LABELS);
      for (const id of ["picked-area", "picked-point"]) map.current.moveLayer(id);
    }
  }, [layers, heat, ready]);

  const { field, pressure, u, v } = fields;
  useEffect(() => {
    const m = map.current;
    if (!ready || !m) return;
    const source = m.getSource<CanvasSource>("field");
    const scale = field && SCALES[field.metric];
    m.setLayoutProperty("field", "visibility", scale ? "visible" : "none");
    if (!scale || !source) return;
    paint(source.getCanvas(), field, scale.stops);
    // A still canvas is copied to the map once, when it is told to play.
    source.play();
    m.once("render", () => source.pause());
    m.triggerRepaint();
  }, [field, ready]);

  useEffect(() => {
    if (ready) map.current?.getSource<GeoJSONSource>("isobars")?.setData(pressure ? isobars(pressure) : none);
  }, [pressure, ready]);

  useEffect(() => {
    if (ready) map.current?.getSource<GeoJSONSource>("wind")?.setData(u && v ? arrows(u, v, spacing) : none);
  }, [u, v, spacing, ready]);

  useEffect(() => {
    const m = map.current;
    if (!ready || !m) return;
    const source = m.getSource<GeoJSONSource>("picked");
    if (!selection) source?.setData(none);
    else if (selection.type === "point") source?.setData({ type: "Point", coordinates: [selection.lon, selection.lat] });
    else {
      const all = layers.flatMap((l) => (l.data?.features ?? []) as MapGeoJSONFeature[]);
      const found = all.find((f) => f.properties.id === selection.id);
      source?.setData(found ? found.geometry : none);
    }
  }, [selection, layers, ready]);

  const { data: chosen } = useRecord(selection?.type === "record" ? selection.id : undefined);
  const preview = chosen && reader.preview(chosen);
  const corners = chosen && imageCorners(chosen.attributes?.image_corners);
  const place = corners?.join();
  // biome-ignore lint/correctness/useExhaustiveDependencies: `place` stands for the corners
  useEffect(() => {
    const m = map.current;
    if (!ready || !m || !preview || !corners) return;
    let current = true;
    // The panel shows the same picture. Here it is asked for first, because the map would report one
    // that is not there as an error.
    const picture = new Image();
    picture.onload = () => current && showScene(m, { url: picture.src, corners });
    picture.src = preview;
    return () => {
      current = false;
      if (map.current && m.style) showScene(m);
    };
  }, [preview, place, ready]);

  const edges = framed?.join();
  useEffect(() => {
    if (!edges || !map.current) return;
    const [west, south, east, north] = edges.split(",").map(Number) as Frame;
    map.current.fitBounds([west, south, east, north], { padding: 60, maxZoom: 6, animate: false });
  }, [edges]);

  useEffect(() => {
    // A place that was asked for before this part of the Earth was opened is not meant for it.
    if (goal && goal !== reached.current && map.current)
      map.current.flyTo({ center: [goal.lon, goal.lat], zoom: goal.zoom, duration: 1400 });
  }, [goal]);

  // The map keeps its own size, which is wrong after a panel opens or closes.
  useEffect(() => {
    const observer = new ResizeObserver(() => map.current?.resize());
    if (box.current) observer.observe(box.current);
    return () => observer.disconnect();
  }, []);

  if (failed) {
    return (
      <div className="map-missing" role="alert">
        <h2>{text.t("map.noWebgl")}</h2>
        <p>{text.t("map.noWebglHelp")}</p>
      </div>
    );
  }
  return (
    <div className="map">
      <section ref={box} className="map-canvas" aria-label={text.t("map.label")} />
      {hover && (
        <div className="map-tip" style={{ transform: `translate(${hover.x}px, ${hover.y}px)` }}>
          <div>
            {hover.value && <strong>{hover.value}</strong>}
            <span>{hover.title}</span>
            {hover.time && <small>{hover.time}</small>}
            {hover.more > 0 && <small>{text.t("map.more", { n: hover.more })}</small>}
          </div>
        </div>
      )}
    </div>
  );
}

function describe(found: MapGeoJSONFeature[], point: { x: number; y: number }, text: ReturnType<typeof useText>): Hover {
  const first = found[0] as MapGeoJSONFeature;
  const p = first.properties as Properties;
  const at = { x: Math.round(point.x), y: Math.round(point.y) };
  if (p.count !== undefined) {
    const layer = text.name("layer", ownerOf(first.layer.id), ownerOf(first.layer.id));
    return { ...at, title: layer, value: text.number(p.count, 0), more: 0 };
  }
  const others = new Set(
    found.filter((f) => f.properties.id !== p.id && f.properties.count === undefined).map((f) => f.properties.id),
  );
  return {
    ...at,
    title: titled(p.title ?? "", text.name),
    value: typeof p.value === "number" ? `${text.number(p.value)} ${p.unit ?? ""}`.trim() : undefined,
    time: p.t ? text.full(p.t) : undefined,
    more: others.size,
  };
}

function addWeather(m: MapLibre) {
  const canvas = document.createElement("canvas");
  canvas.width = canvas.height = 1024;
  m.addSource("field", {
    type: "canvas",
    canvas,
    animate: false,
    coordinates: [
      [-180, EDGE],
      [180, EDGE],
      [180, -EDGE],
      [-180, -EDGE],
    ],
  });
  m.addLayer(
    {
      id: "field",
      type: "raster",
      source: "field",
      layout: { visibility: "none" },
      // One value for a hundred kilometres says nothing about a street.
      paint: { "raster-fade-duration": 0, "raster-opacity": ["interpolate", ["linear"], ["zoom"], 5.5, 1, 8, 0.12] },
    },
    BELOW_LINES,
  );
  m.addSource("isobars", { type: "geojson", data: none });
  m.addLayer(
    {
      id: "isobars",
      type: "line",
      source: "isobars",
      paint: {
        "line-color": "#d5dde6",
        "line-opacity": ["case", ["==", ["%", ["get", "hpa"], 20], 0], 0.75, 0.38],
        "line-width": 1,
      },
    },
    BELOW_LABELS,
  );
  m.addLayer({
    id: "isobar-labels",
    type: "symbol",
    source: "isobars",
    layout: {
      "symbol-placement": "line",
      "symbol-spacing": 320,
      "text-field": ["to-string", ["get", "hpa"]],
      "text-font": [SANS],
      "text-size": 10.5,
    },
    paint: { "text-color": "#d5dde6", "text-halo-color": MAP.halo, "text-halo-width": 1.4 },
  });
  m.addSource("wind", { type: "geojson", data: none });
  m.addLayer({
    id: "wind",
    type: "symbol",
    source: "wind",
    layout: {
      "icon-image": markName("arrow", "#dfeae8"),
      "icon-rotate": ["get", "to"],
      "icon-rotation-alignment": "map",
      "icon-size": ["interpolate", ["linear"], ["get", "speed"], 2, 0.5, 25, 1.15],
      "icon-padding": 1,
    },
    paint: { "icon-opacity": ["interpolate", ["linear"], ["get", "speed"], 1, 0.35, 12, 0.95] },
  });
}
