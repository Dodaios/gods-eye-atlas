import { expect, it } from "vitest";
import { suggest } from "./suggest";

const today = new Date("2026-12-22T10:00:00Z");
const mapping = (name: string, text: string) => suggest(name, text, today).manifest.mapping as Record<string, unknown>;

it("reads GeoJSON and dates entries without a time to the day of the import", () => {
  const text = JSON.stringify({
    type: "FeatureCollection",
    features: ["A", "B"].map((name, i) => ({
      type: "Feature",
      id: i,
      geometry: { type: "Point", coordinates: [8, 50] },
      // When a park was opened is a fact about it, not the time of an event.
      properties: { name, opened: i ? "1905-05-01" : null, area_ha: 3 + i },
    })),
  });
  const s = suggest("Parks in Town.geojson", text, today);
  expect(s.manifest).toMatchObject({ id: "file-parks-in-town", name: "Parks in Town", format: "geojson" });
  expect(s.manifest.mapping).toEqual({
    key: "/id",
    title: "/properties/name",
    time: { from: { const: "2026-12-22" } },
    attributes: { opened: "/properties/opened", area_ha: "/properties/area_ha" },
  });
});

it("reads CSV with semicolons, coordinates and a time", () => {
  const m = mapping(
    "m.csv",
    'id;"Name";lat;lon;Zeit;pm10\n7;"Mitte";52.5;13.4;2026-12-01 10:00;18\n8;Nord;52.6;13.3;2026-12-01 11:00;21\n',
  );
  expect(m).toEqual({
    key: "/id",
    title: "/Name",
    longitude: "/lon",
    latitude: "/lat",
    time: { from: "/Zeit" },
    attributes: { pm10: "/pm10" },
  });
});

it("finds the list inside a JSON document", () => {
  const m = mapping(
    "x.json",
    JSON.stringify({ meta: { n: 1 }, "a/b": { rows: [{ uuid: "k", label: "K", time: "2026-01-01T00:00:00Z" }] } }),
  );
  expect(m).toMatchObject({ items: "/a~1b/rows", key: "/uuid", title: "/label", time: { from: "/time" } });
});

it("does not use a repeated value as the key", () => {
  expect(mapping("d.csv", "code,name\n1,A\n1,B\n").key).toBe("/name");
});

it("says so when there is nothing to read", () => {
  expect(() => suggest("x.json", '{"a": 1}')).toThrow("no list of entries");
  expect(() => suggest("x.json", '{"a": ')).toThrow();
});
