import { expect, it } from "vitest";
import { imageCorners } from "./scene";

it("accepts four corners only, and keeps a picture across the date line in one piece", () => {
  const box = [[8, 51], [9, 51], [9, 50], [8, 50]]; // biome-ignore format: a list of corners
  expect(imageCorners(box)).toEqual(box);
  expect(imageCorners([[179.5, 1], [-179.5, 1], [-179.6, 0], [179.4, 0]])?.map((c) => c[0])).toEqual([179.5, 180.5, 180.4, 179.4]); // biome-ignore format: a list of corners
  for (const wrong of [undefined, "x", box.slice(1), [...box.slice(1), [1]], [...box.slice(1), [1, "2"]]])
    expect(imageCorners(wrong)).toBeUndefined();
});
