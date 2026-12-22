import { expect, test } from "vitest";
import { describe } from "./Catalog";

const dataset = {
  id: "works",
  title: "Road works",
  description: "",
  publisher: "City",
  license: "CC BY 4.0",
  license_url: "https://creativecommons.org/licenses/by/4.0/",
  files: [],
};
const file = { name: "Works", format: "csv", url: "https://data.example.org/works.csv" };

test("a description takes over what the catalogue says and stays private", () => {
  const m = describe(dataset, file, "id;name;lon;lat\n1;Bridge;7,7;50,1\n2;Lane;7,6;50,3");
  expect(m).toMatchObject({
    id: "catalog-road-works",
    provider: "City",
    license: { name: "CC BY 4.0", attribution: "City", url: dataset.license_url },
    request: { url: file.url, interval_secs: 86400 },
    policy: { classification: "private", public_web: false, ai_external: false },
  });
});

test("a missing licence stays visibly missing", () => {
  const m = describe({ ...dataset, license: null, license_url: null, publisher: null }, file, "id,name\n1,A\n2,B");
  // An empty name is refused when it is saved, so somebody has to find out.
  expect(m.license).toEqual({ name: "", attribution: "data.example.org" });
});
