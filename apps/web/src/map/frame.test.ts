import { expect, it } from "vitest";
import { focusOf, frame, overlaps } from "./frame";

it("encloses points by the shorter way around the Earth", () => {
  expect(frame([])).toBeUndefined();
  expect(frame([[8, 50]])).toEqual([8, 50, 8, 50]);
  expect(frame([[-10, 5], [30, -20], [12, 60]])).toEqual([-10, -20, 30, 60]); // biome-ignore format: a list of points
});

it("crosses the 180th meridian when that is shorter", () => {
  const f = frame([[142, 38], [-71, -30], [179, 0]]); // biome-ignore format: a list of points
  expect(f).toEqual([142, -30, 289, 38]);
});

it("asks for the same part of dense data until the map has really moved", () => {
  expect(focusOf([-200, -80, 220, 80], 1.6)).toEqual({ cell: 11.25 });
  const at = (shift: number) => focusOf([5 + shift, 45, 15 + shift, 55], 5.4);
  expect(at(0)).toEqual({ bbox: "0,45,16.875,56.25", cell: 22.5 / 32 });
  expect(at(0.4)).toEqual(at(0));
  expect(at(9)).not.toEqual(at(0));
  // From New Zealand to Samoa, across the 180th meridian.
  expect(focusOf([172, -42, 189, -12], 5).bbox).toBe("168.75,-45,-168.75,-11.25");
  expect(focusOf([172, -42, 180, -12], 5).bbox).toBe("168.75,-45,180,-11.25");
});

it("knows whether a source covers something of the view", () => {
  const newYork = { west: -74.3, south: 40.4, east: -73.6, north: 41 };
  expect([overlaps(newYork), overlaps(newYork, [-74, 40, -73, 42]), overlaps(newYork, [0, 50, 1, 52])]).toEqual([
    true,
    true,
    false,
  ]);
  // The map was turned once around the Earth.
  expect(overlaps(newYork, [285, 40, 287, 42])).toBe(true);
});
