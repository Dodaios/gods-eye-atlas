import type { LayerView } from "../data/schema";
import { STREETS_FROM } from "./streets";

/** The distances from which the Earth is looked at, each with the zoom at which it begins. */
export const LEVELS = [
  { id: "world", from: 0 },
  { id: "continent", from: 3 },
  { id: "country", from: 5 },
  { id: "region", from: 7 },
  { id: "city", from: 9 },
  { id: "street", from: 13 },
] as const;
export type Level = (typeof LEVELS)[number]["id"];

/** Later than this, a layer is only ever asked for in the part of the Earth being looked at. */
const WHOLE_EARTH_UNTIL = 4;

export const levelAt = (zoom: number) => LEVELS.findLast((l) => zoom >= l.from) ?? LEVELS[0];

export const beginsAt = (view: LayerView) => view.zoom?.from ?? 0;
export const isNear = (view: LayerView, zoom: number) => zoom >= beginsAt(view);
export const isByPlace = (view: LayerView) => beginsAt(view) > WHOLE_EARTH_UNTIL;

/** The smallest value that matters from this distance. */
export function smallest(view: LayerView, zoom: number): number | undefined {
  const pairs = (view.zoom?.min_value ?? []) as [number, number][];
  return pairs.findLast(([from]) => zoom >= from)?.[1];
}

/** What becomes visible at each level: layers that begin there, and layers of which more is shown. */
export function plan(views: LayerView[], streets: boolean) {
  return LEVELS.map((level, i) => {
    const until = LEVELS[i + 1]?.from ?? 99;
    const here = (zoom: number) => zoom >= level.from && zoom < until;
    return {
      ...level,
      begins: views.filter((v) => here(beginsAt(v))),
      more: views.filter((v) => !here(beginsAt(v)) && (v.zoom?.min_value ?? []).some(([zoom]) => here(zoom as number))),
      map: streets
        ? {
            world: "borders",
            continent: "regions",
            country: undefined,
            region: "roads",
            city: "smallRoads",
            street: "buildings",
          }[level.id]
        : { world: "borders", continent: "regions", country: undefined, region: undefined, city: undefined, street: undefined }[
            level.id
          ],
    };
  });
}

/** Zooms are compared with whole and half steps, so that small movements change nothing. */
export const stepOf = (zoom: number) => Math.floor(zoom * 2) / 2;

export { STREETS_FROM };
