import type { Grid } from "../data/schema";

/** How far a model step may be from the wanted time and still describe it. */
const REACH = 6 * 3_600_000;

/** The stored model step closest to a moment, or nothing if none is close. */
export function nearestStep(grids: Grid[], metric: string, at: number): Grid | undefined {
  let best: Grid | undefined;
  let distance = REACH;
  for (const g of grids) {
    const d = Math.abs(Date.parse(g.valid_at) - at);
    if (g.metric === metric && d <= distance) [best, distance] = [g, d];
  }
  return best;
}
