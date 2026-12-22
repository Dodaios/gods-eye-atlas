export type Frame = [west: number, south: number, east: number, north: number];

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
