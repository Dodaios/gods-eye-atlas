import { describe, expect, it } from "vitest";
import { translator } from "../i18n";
import { titled } from "./words";

describe("titles that a connector builds", () => {
  const de = (title: string) => titled(title, translator("de").name);
  it("are told in the reader's language", () => {
    expect(["Weather station EDDF", "Fire, 1 detection", "Fire, 25 detections", "Icy surfaces", "Aircraft"].map(de)).toEqual([
      "Wetterstation EDDF",
      "Brand, 1 Erkennung",
      "Brand, 25 Erkennungen",
      "Glätte",
      "Flugzeug",
    ]);
    expect(de("Drought in Belize, Mexico and 7 more")).toBe("Dürre in Belize, Mexico und 7 weitere");
  });
  it("stay as they are where names could be meant", () => {
    for (const t of [
      "Flood Warning",
      "UAL1598",
      "M 4.5 - 41 km WSW of Carahue, Chile",
      "Life in Reykjavik",
      "FIRE RIVER AT BUOY 7",
    ])
      expect(de(t)).toBe(t);
    expect(titled("Buoy 44065", translator("en").name)).toBe("Buoy 44065");
  });
});
