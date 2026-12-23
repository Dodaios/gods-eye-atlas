export type Frame = [west: number, south: number, east: number, north: number];

/** The part of the map being looked at and how fine a summary of it should be. */
export type Focus = { bbox?: string; cell: number };

/** The same for small movements of the map, so that not every one of them asks for new data. */
export function focusOf([west, south, east, north]: Frame, zoom: number): Focus {
  const level = 2 ** Math.max(0, Math.floor(zoom));
  const cell = Math.max(0.05, 22.5 / level);
  const step = Math.min(90, 180 / level);
  const [w, e] = [Math.floor(west / step) * step, Math.ceil(east / step) * step];
  const [s, n] = [Math.max(-90, Math.floor(south / step) * step), Math.min(90, Math.ceil(north / step) * step)];
  if (e - w >= 360) return { cell };
  // Beyond the 180th meridian the count starts again from the other side.
  const wrap = (lon: number, edge: number) => (lon === edge ? edge : ((((lon + 180) % 360) + 360) % 360) - 180);
  return { bbox: [wrap(w, -180), s, wrap(e, 180), n].join(), cell };
}

/** The smallest part of the Earth with all points in it. It may cross the 180th meridian, where east passes 180. */
export function frame(points: [lon: number, lat: number][]): Frame | undefined {
  if (!points.length) return undefined;
  const lons = points.map(([lon]) => ((((lon + 180) % 360) + 360) % 360) - 180).sort((a, b) => a - b);
  const lats = points.map(([, lat]) => lat);
  // The widest empty stretch between neighbours is left out.
  let [west, widest] = [0, -1];
  for (let i = 0; i < lons.length; i++) {
    const next = i + 1 < lons.length ? (lons[i + 1] as number) : (lons[0] as number) + 360;
    if (next - (lons[i] as number) > widest) [west, widest] = [next, next - (lons[i] as number)];
  }
  if (west >= 180) west -= 360;
  return [west, Math.min(...lats), west + 360 - widest, Math.max(...lats)];
}

type Area = { west: number; south: number; east: number; north: number };

/** Whether an area lies in the view at least in part. The view may reach past the 180th meridian. */
export function overlaps(area: Area, view?: Frame): boolean {
  if (!view) return true;
  const [west, south, east, north] = view;
  const across = [-360, 0, 360].some((turn) => area.west + turn < east && area.east + turn > west);
  return across && area.south < north && area.north > south;
}
