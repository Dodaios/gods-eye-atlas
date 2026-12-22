import { expect, it } from "vitest";
import { frame } from "./frame";

it("encloses points by the shorter way around the Earth", () => {
  expect(frame([])).toBeUndefined();
  expect(frame([[8, 50]])).toEqual([8, 50, 8, 50]);
  expect(frame([[-10, 5], [30, -20], [12, 60]])).toEqual([-10, -20, 30, 60]); // biome-ignore format: a list of points
});

it("crosses the 180th meridian when that is shorter", () => {
  const f = frame([[142, 38], [-71, -30], [179, 0]]); // biome-ignore format: a list of points
  expect(f).toEqual([142, -30, 289, 38]);
});
