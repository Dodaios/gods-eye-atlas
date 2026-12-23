import { expect, it } from "vitest";
import type { LayerData, LayerView } from "../data/schema";
import { type DataFeature, split, without } from "./dataLayers";
import { isByPlace, isNear, levelAt, plan, smallest } from "./levels";

const view = (id: string, zoom: object) => ({ id, title: id, kind: id, zoom }) as unknown as LayerView;

it("knows from where the Earth is looked at", () => {
  expect([0, 2.9, 3, 6, 8, 9, 13, 18].map((z) => levelAt(z).id)).toEqual([
    "world",
    "world",
    "continent",
    "country",
    "region",
    "city",
    "street",
    "street",
  ]);
});

it("shows more the closer one looks, and asks only for the place looked at", () => {
  const quakes = view("quakes", { from: 0, min_value: [[0, 4.5], [3, 2.5], [5, -10]] }); // biome-ignore format: pairs
  expect([1, 3, 4.5, 5, 12].map((z) => smallest(quakes, z))).toEqual([4.5, 2.5, 2.5, -10, -10]);
  const cameras = view("cameras", { from: 8 });
  expect([isNear(cameras, 7.5), isNear(cameras, 8), isByPlace(cameras), isByPlace(quakes)]).toEqual([false, true, true, false]);
  const list = plan([quakes, cameras], false);
  expect(list.map((l) => [l.id, l.begins.map((v) => v.id), l.more.map((v) => v.id)])).toEqual([
    ["world", ["quakes"], []],
    ["continent", [], ["quakes"]],
    ["country", [], ["quakes"]],
    ["region", ["cameras"], []],
    ["city", [], []],
    ["street", [], []],
  ]);
  expect([list[5]?.map, plan([], true)[5]?.map]).toEqual([undefined, "buildings"]);
});

it("puts the mark of an area across the date line where the area is", () => {
  const part = (w: number, e: number) => [[[w, 50], [e, 50], [e, 54], [w, 54], [w, 50]]]; // biome-ignore format: a ring
  const area = (coordinates: unknown, type = "MultiPolygon") => {
    const features = [{ type: "Feature", properties: { id: "a" }, geometry: { type, coordinates } }];
    return split({ features } as unknown as LayerData).points[0]?.geometry.coordinates;
  };
  expect(area([part(176, 180), part(-180, -172)])).toEqual([-178, 52]);
  expect(area(part(10, 20), "Polygon")).toEqual([15, 52]);
});

it("keeps the coarse report where the exact one says nothing", () => {
  const at = (...points: [number, number][]) =>
    points.map(
      (coordinates) => ({ type: "Feature", properties: {}, geometry: { type: "Point", coordinates } }) as unknown as DataFeature,
    );
  const world = at([0, 0], [8, 50], [100, 10]);
  expect(without(world, at([7, 49], [9, 51]))).toEqual([world[0], world[2]]);
  expect(without(world, [])).toEqual(world);
});
