import { useStore } from "../app/store";
import { de } from "./de";
import { en } from "./en";
import type { workEn } from "./work.en";

export type Key = keyof typeof en | keyof typeof workEn;
type Values = Record<string, string | number>;

const texts = { en, de };

/** Adds the texts of the private workspaces, which the public website does not contain. */
export function addTexts(more: Record<keyof typeof texts, Record<string, string>>) {
  Object.assign(texts.en, more.en);
  Object.assign(texts.de, more.de);
}

/** `{n}` is replaced by the value, `{n:entry|entries}` by the word that fits the number. */
function fill(text: string, values?: Values): string {
  if (!values) return text;
  return text
    .replace(/\{(\w+):([^|}]*)\|([^}]*)\}/g, (_, name, one, many) => (String(values[name]) === "1" ? one : many))
    .replace(/\{(\w+)\}/g, (whole, name) => String(values[name] ?? whole));
}

/** The interface texts and number formats of the chosen language. */
export function useText() {
  const language = useStore((s) => s.language);
  return translator(language);
}

const made = new Map<string, ReturnType<typeof build>>();

export function translator(language: "en" | "de") {
  let t = made.get(language);
  if (!t) {
    t = build(language);
    made.set(language, t);
  }
  return t;
}

function build(language: "en" | "de") {
  const table = texts[language] as Record<string, string>;
  const locale = language === "de" ? "de-DE" : "en-GB";
  const time = new Intl.DateTimeFormat(locale, { hour: "2-digit", minute: "2-digit" });
  const day = new Intl.DateTimeFormat(locale, { day: "numeric", month: "short" });
  const full = new Intl.DateTimeFormat(locale, {
    day: "numeric",
    month: "short",
    year: "numeric",
    hour: "2-digit",
    minute: "2-digit",
    timeZoneName: "short",
  });
  const run = new Intl.DateTimeFormat(locale, { day: "numeric", month: "short", hour: "2-digit", timeZone: "UTC" });
  const relative = new Intl.RelativeTimeFormat(locale, { numeric: "auto", style: "short" });
  return {
    language,
    locale,
    /** A text of the interface. */
    t: (key: Key, values?: Values) => fill(table[key] ?? key, values),
    /** The translation of a name that comes with the data, or the name itself. */
    name: (group: string, id: string, fallback: string) => table[`${group}.${id}`] ?? fallback,
    number: (value: number, digits = 1) =>
      new Intl.NumberFormat(locale, { maximumFractionDigits: digits, useGrouping: Math.abs(value) >= 10_000 }).format(value),
    bytes: (value: number) => {
      const [size, unit] = value >= 1e9 ? [value / 1e9, "GB"] : value >= 1e6 ? [value / 1e6, "MB"] : [value / 1e3, "kB"];
      return `${new Intl.NumberFormat(locale, { maximumFractionDigits: 1 }).format(size)} ${unit}`;
    },
    time: (at: string | number | Date) => time.format(new Date(at)),
    day: (at: string | number | Date) => day.format(new Date(at)),
    /** The run of a model is named by its hour in universal time everywhere. */
    utc: (at: string) => `${run.format(new Date(at))} UTC`,
    full: (at: string | number | Date) => full.format(new Date(at)),
    ago: (at: string | number | Date, now = Date.now()) => {
      const seconds = (new Date(at).getTime() - now) / 1000;
      const size = Math.abs(seconds);
      if (size < 90) return relative.format(Math.round(seconds), "second");
      if (size < 90 * 60) return relative.format(Math.round(seconds / 60), "minute");
      if (size < 36 * 3600) return relative.format(Math.round(seconds / 3600), "hour");
      if (size < 60 * 86_400) return relative.format(Math.round(seconds / 86_400), "day");
      if (size < 700 * 86_400) return relative.format(Math.round(seconds / 2_629_800), "month");
      return relative.format(Math.round(seconds / 31_557_600), "year");
    },
  };
}

export type Text = ReturnType<typeof build>;
