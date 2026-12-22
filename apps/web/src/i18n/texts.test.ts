import { describe, expect, it } from "vitest";
import { de } from "./de";
import { en } from "./en";
import { addTexts, type Key, translator } from "./index";
import { workDe } from "./work.de";
import { workEn } from "./work.en";

addTexts({ en: workEn, de: workDe });
const placeholders = (s: string) => [...new Set([...s.matchAll(/\{(\w+)/g)].map((m) => m[1]))].sort();

describe("texts", () => {
  it.each([
    ["public", en, de],
    ["private", workEn, workDe],
  ] as [string, Record<string, string>, Record<string, string>][])(
    "%s: German fills in the same values",
    (_, english, german) => {
      for (const [key, text] of Object.entries(english)) {
        expect(text.trim(), key).not.toBe("");
        if (german[key] !== undefined) expect(placeholders(german[key]), key).toEqual(placeholders(text));
      }
      expect(Object.keys(english).filter((k) => !german[k])).toEqual([]);
    },
  );

  it("choose the word that fits the number", () => {
    const key = "test.n" as Key;
    addTexts({ en: { "test.n": "{n} {n:entry|entries} of {who}" }, de: { "test.n": "{n} {n:Eintrag|Einträge} von {who}" } });
    // The table was read when the language was first used, so the new text is there as well.
    expect(translator("en").t(key, { n: 1, who: "me" })).toBe("1 entry of me");
    expect(translator("de").t(key, { n: 0, who: "mir" })).toBe("0 Einträge von mir");
  });
});

describe("numbers and times", () => {
  const now = Date.parse("2026-12-22T12:00:00Z");
  const ago = (seconds: number, language: "en" | "de" = "en") => translator(language).ago(now - seconds * 1000, now);
  it("say how long ago something was", () => {
    expect([ago(30), ago(600), ago(5 * 3600), ago(3 * 86_400)]).toEqual(["30 sec ago", "10 min ago", "5 hr ago", "3 days ago"]);
    expect([ago(90 * 86_400), ago(-3600)]).toEqual(["3 mo ago", "in 60 min"]);
    expect(ago(600, "de")).toBe("vor 10 Min.");
  });
  it("follow the language", () => {
    expect([translator("en").number(12345.67), translator("de").number(12345.67)]).toEqual(["12,345.7", "12.345,7"]);
    expect([translator("en").number(1206), translator("en").bytes(1_270_000)]).toEqual(["1206", "1.3 MB"]);
    expect(translator("de").utc("2026-12-22T06:00:00Z")).toContain("UTC");
  });
});
