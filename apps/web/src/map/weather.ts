import { contours } from "d3-contour";
import type { Feature, FeatureCollection, LineString, Point } from "geojson";
import type { GridView } from "../data/schema";

type Stop = [value: number, colour: string, opacity: number];

/**
 * One scale per field. Temperature diverges around the freezing point, everything else runs in one
 * hue. Low amounts are transparent, so an empty sky looks empty.
 */
export const SCALES: Record<string, { stops: Stop[]; ticks: number[] }> = {
  temperature_2m: {
    stops: [
      [-50, "#b5d6f7", 0.62],
      [-30, "#6a9fd6", 0.55],
      [-12, "#3f6796", 0.5],
      [0, "#3a444e", 0.42],
      [12, "#6d4c3d", 0.42],
      [25, "#ab6540", 0.5],
      [42, "#f0b48a", 0.68],
    ],
    ticks: [-40, -20, 0, 20, 40],
  },
  precipitation_rate: {
    stops: [
      [0, "#1c5fa8", 0],
      [0.1, "#1c5fa8", 0.12],
      [1, "#2f7fd6", 0.6],
      [5, "#79b5f5", 0.8],
      [20, "#e3f0ff", 0.92],
    ],
    ticks: [0.1, 1, 5, 20],
  },
  wind_speed_10m: {
    stops: [
      [0, "#0f5c55", 0],
      [5, "#0f5c55", 0.35],
      [12, "#169c8a", 0.62],
      [20, "#5fd6bf", 0.78],
      [32, "#e2fff7", 0.9],
    ],
    ticks: [5, 12, 20, 32],
  },
  aurora_probability: {
    stops: [
      [0, "#1c7a4b", 0],
      [5, "#1c7a4b", 0.2],
      [20, "#36b56b", 0.55],
      [50, "#93e070", 0.75],
      [90, "#f2f3a0", 0.9],
    ],
    ticks: [5, 20, 50, 90],
  },
};

const channel = (hex: string, i: number) => Number.parseInt(hex.slice(1 + 2 * i, 3 + 2 * i), 16);

export function colourAt(stops: Stop[], value: number): [number, number, number, number] {
  const last = stops.length - 1;
  let i = 0;
  while (i < last - 1 && value > (stops[i + 1] as Stop)[0]) i++;
  const [low, lowColour, lowOpacity] = stops[i] as Stop;
  const [high, highColour, highOpacity] = stops[i + 1] as Stop;
  const f = Math.min(1, Math.max(0, (value - low) / (high - low)));
  const mix = (c: number) => channel(lowColour, c) * (1 - f) + channel(highColour, c) * f;
  return [mix(0), mix(1), mix(2), 255 * (lowOpacity * (1 - f) + highOpacity * f)];
}

/** Where a value sits on the legend, from 0 to 1. The stops are spread evenly, so that small amounts stay readable. */
export function legendShare(stops: Stop[], value: number): number {
  const i = Math.max(
    0,
    Math.min(
      stops.length - 2,
      stops.findLastIndex(([v]) => value >= v),
    ),
  );
  const [low, high] = [(stops[i] as Stop)[0], (stops[i + 1] as Stop)[0]];
  return (i + (value - low) / (high - low)) / (stops.length - 1);
}

export function gradient(stops: Stop[]): string {
  const parts = stops.map(([, c, o]) => {
    const alpha = Math.round(o * 255)
      .toString(16)
      .padStart(2, "0");
    return `${c}${alpha}`;
  });
  return `linear-gradient(90deg, ${parts.join(", ")})`;
}

/** The value between the four grid points around a place, or nothing where the grid has gaps. */
export function sample(grid: GridView, lon: number, lat: number): number | undefined {
  const { width, height, bbox, values } = grid;
  const x = ((lon - bbox.west) / (bbox.east - bbox.west)) * (width - 1);
  const y = ((bbox.north - lat) / (bbox.north - bbox.south)) * (height - 1);
  if (x < 0 || y < 0 || x > width - 1 || y > height - 1) return undefined;
  const [x0, y0] = [Math.min(Math.floor(x), width - 2), Math.min(Math.floor(y), height - 2)];
  const [fx, fy] = [x - x0, y - y0];
  const at = (dx: number, dy: number) => values[(y0 + dy) * width + x0 + dx];
  const [a, b, c, d] = [at(0, 0), at(1, 0), at(0, 1), at(1, 1)];
  if (a == null || b == null || c == null || d == null) return undefined;
  return (a * (1 - fx) + b * fx) * (1 - fy) + (c * (1 - fx) + d * fx) * fy;
}

/** The edge of the square web map in degrees of latitude. */
export const EDGE = 85.0511;
const latitude = (share: number) => (Math.atan(Math.sinh(Math.PI * (1 - 2 * share))) * 180) / Math.PI;

/** Draws a field in the projection of the map, because an image is only stretched, not projected. */
export function paint(canvas: HTMLCanvasElement, grid: GridView, stops: Stop[]) {
  const context = canvas.getContext("2d");
  if (!context) return;
  const { width: w, height: h } = canvas;
  const image = context.createImageData(w, h);
  const [low, high] = [(stops[0] as Stop)[0], (stops.at(-1) as Stop)[0]];
  const table = new Uint8ClampedArray(1024 * 4);
  for (let i = 0; i < 1024; i++) table.set(colourAt(stops, low + ((high - low) * i) / 1023), i * 4);
  for (let row = 0; row < h; row++) {
    const lat = latitude((row + 0.5) / h);
    for (let column = 0; column < w; column++) {
      const value = sample(grid, -180 + (360 * (column + 0.5)) / w, lat);
      if (value === undefined) continue;
      const step = Math.round(Math.min(1, Math.max(0, (value - low) / (high - low))) * 1023) * 4;
      image.data.set(table.subarray(step, step + 4), (row * w + column) * 4);
    }
  }
  context.putImageData(image, 0, 0);
}

const place = (grid: GridView, x: number, y: number): [number, number] => {
  const { bbox, width, height } = grid;
  // d3 puts the value of a cell at its centre.
  const lon = bbox.west + ((x - 0.5) / (width - 1)) * (bbox.east - bbox.west);
  const lat = bbox.north - ((y - 0.5) / (height - 1)) * (bbox.north - bbox.south);
  return [lon, lat];
};

/** Lines of equal pressure every four hectopascals, the step of common weather charts. */
export function isobars(grid: GridView, step = 4): FeatureCollection<LineString> {
  const values = grid.values.map((v) => v ?? Number.NaN);
  const known = values.filter(Number.isFinite);
  const low = Math.ceil(known.reduce((a, b) => Math.min(a, b), Number.POSITIVE_INFINITY) / step) * step;
  const high = known.reduce((a, b) => Math.max(a, b), Number.NEGATIVE_INFINITY);
  const levels: number[] = [];
  for (let level = low; level <= high; level += step) levels.push(level);
  const features: Feature<LineString>[] = [];
  const onEdge = ([x, y]: number[]) =>
    (x as number) <= 0.5 || (y as number) <= 0.5 || (x as number) >= grid.width - 0.5 || (y as number) >= grid.height - 0.5;
  for (const shape of contours().size([grid.width, grid.height]).thresholds(levels)(values)) {
    for (const ring of shape.coordinates.flat()) {
      // Where an area meets the edge of the grid, its outline is no line of equal pressure.
      let line: [number, number][] = [];
      const finish = () => {
        if (line.length > 3)
          features.push({
            type: "Feature",
            properties: { hpa: shape.value },
            geometry: { type: "LineString", coordinates: line },
          });
        line = [];
      };
      for (const point of ring) {
        const at = place(grid, point[0] as number, point[1] as number);
        if (onEdge(point) || Math.abs(at[1]) > EDGE) finish();
        else line.push(at);
      }
      finish();
    }
  }
  return { type: "FeatureCollection", features };
}

/** Wind arrows on a grid of the given width in degrees; `to` is where the air moves, clockwise from north. */
export function arrows(u: GridView, v: GridView, degrees: number): FeatureCollection<Point> {
  const features: Feature<Point>[] = [];
  for (let lat = 80; lat >= -80; lat -= degrees) {
    // Meridians meet towards the poles, so fewer arrows are needed there.
    const step = degrees * Math.max(1, Math.round(1 / Math.cos((lat * Math.PI) / 180)));
    for (let lon = -180; lon < 180; lon += step) {
      const [east, north] = [sample(u, lon, lat), sample(v, lon, lat)];
      if (east === undefined || north === undefined) continue;
      const speed = Math.hypot(east, north);
      if (speed < 1) continue;
      const to = (Math.atan2(east, north) * 180) / Math.PI;
      features.push({ type: "Feature", properties: { speed, to }, geometry: { type: "Point", coordinates: [lon, lat] } });
    }
  }
  return { type: "FeatureCollection", features };
}
