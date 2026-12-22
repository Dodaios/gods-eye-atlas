import { FILE_SOURCE } from "./templates";

type Row = Record<string, unknown>;
type Suggestion = { manifest: Record<string, unknown>; sample: string };

const NAMES = {
  title: /^(name|title|label|titel|bezeichnung|ort|place|station|site)$/i,
  key: /^(id|uuid|key|code|nummer|number|objectid|fid|gid)$/i,
  time: /(date|time|datum|zeit|stand|_at$|^at$)/i,
  longitude: /^(lon|lng|long|longitude|laenge|länge|x)$/i,
  latitude: /^(lat|latitude|breite|y)$/i,
};
/** Rows shown in the preview. */
const SHOWN = 200;

const isObject = (v: unknown): v is Row => typeof v === "object" && v !== null && !Array.isArray(v);

/** The first list of objects in a document, with the pointer that leads to it. */
function findList(v: unknown, at = "", depth = 0): { at: string; rows: Row[] } | undefined {
  if (Array.isArray(v)) return v.some(isObject) ? { at, rows: v.filter(isObject) } : undefined;
  if (!isObject(v) || depth > 3) return undefined;
  for (const [k, inner] of Object.entries(v)) {
    const found = findList(inner, `${at}/${k.replace(/~/g, "~0").replace(/\//g, "~1")}`, depth + 1);
    if (found) return found;
  }
  return undefined;
}

/** Only the first line and column names are needed; the program itself reads the file properly later. */
function csvRows(text: string): Row[] {
  const lines = text.split(/\r?\n/).filter(Boolean);
  const first = lines[0] ?? "";
  const mark = [",", ";", "\t"].reduce((a, b) => (first.split(b).length > first.split(a).length ? b : a));
  const cells = (l: string) => l.split(mark).map((c) => c.trim().replace(/^"|"$/g, ""));
  const head = cells(first);
  return lines.slice(1, 50).map((l) => Object.fromEntries(cells(l).map((c, i) => [head[i] ?? `column${i}`, c])));
}

const isTime = (v: unknown) =>
  typeof v === "string" && /^\d{4}-\d\d-\d\d([T ]\d\d:\d\d)?/.test(v) && !Number.isNaN(Date.parse(v.slice(0, 10)));

/** Describes a chosen file as well as its contents allow. A person checks the result in the preview. */
export function suggest(fileName: string, text: string, today = new Date()): Suggestion {
  const base = fileName.replace(/\.[^.]+$/, "");
  const id = `file-${base
    .toLowerCase()
    .normalize("NFKD")
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 50)}`;
  let format = "csv";
  let items: string | undefined;
  let prefix = "/";
  let rows: Row[];
  let sample = text;
  let hasId = false;
  if (/^\s*[[{]/.test(text)) {
    const doc = JSON.parse(text) as unknown;
    const features =
      isObject(doc) && doc.type === "FeatureCollection" && Array.isArray(doc.features) ? (doc.features as Row[]) : undefined;
    if (features) {
      format = "geojson";
      prefix = "/properties/";
      rows = features.map((f) => (isObject(f.properties) ? f.properties : {}));
      hasId = features.length > 0 && features.every((f) => f.id != null);
      sample = JSON.stringify({ ...(doc as Row), features: features.slice(0, SHOWN) });
    } else {
      const list = findList(doc);
      if (!list) throw new Error("no list of entries was found in this file");
      format = "json";
      items = list.at || undefined;
      rows = list.rows;
    }
  } else {
    rows = csvRows(text);
    sample = text
      .split("\n")
      .slice(0, SHOWN + 1)
      .join("\n");
  }
  const some = rows.slice(0, 50);
  const columns = [...new Set(some.flatMap((r) => Object.keys(r)))];
  const at = (k: string) => prefix + k.replace(/~/g, "~0").replace(/\//g, "~1");
  const values = (k: string) => some.map((r) => r[k]).filter((v) => v != null && v !== "");
  const isNumber = (k: string) =>
    values(k).length > 0 && values(k).every((v) => typeof v === "number" || (format === "csv" && !Number.isNaN(Number(v))));
  const named = (what: keyof typeof NAMES) => columns.find((k) => NAMES[what].test(k));
  const unique = (k: string) => new Set(values(k)).size === some.length;

  const title =
    named("title") ??
    columns.find((k) => values(k).some((v) => typeof v === "string" && !isTime(v)) && !isNumber(k)) ??
    columns[0];
  const key = [named("key"), title, ...columns].find((k) => k && unique(k)) ?? title;
  // Only a column that is named like a time and filled everywhere: the day a park was opened is not when something happened.
  const time = columns.find((k) => NAMES.time.test(k) && values(k).length === some.length && values(k).every(isTime));
  const [longitude, latitude] = format === "geojson" ? [] : [named("longitude"), named("latitude")];
  const special = [title, key, time, longitude, latitude];
  const attributes = Object.fromEntries(
    columns
      .filter((k) => !special.includes(k) && values(k).some((v) => typeof v !== "object"))
      .slice(0, 30)
      .map((k) => [k.toLowerCase().replace(/[^a-z0-9äöüß]+/g, "_"), at(k)]),
  );
  return {
    sample,
    manifest: {
      ...FILE_SOURCE,
      id: id.length > 5 ? id : FILE_SOURCE.id,
      name: base,
      format,
      mapping: {
        ...(items && { items }),
        key: hasId ? "/id" : key ? at(key) : { const: "1" },
        title: title ? at(title) : { const: base },
        ...(longitude && latitude && { longitude: at(longitude), latitude: at(latitude) }),
        // Without a time of their own the entries are dated to the day of the import.
        time: { from: time ? at(time) : { const: today.toISOString().slice(0, 10) } },
        ...(Object.keys(attributes).length > 0 && { attributes }),
      },
      layer: { ...FILE_SOURCE.layer, title: base },
    },
  };
}
