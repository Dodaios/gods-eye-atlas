/** Makes a name from the data readable when no translation exists. */
export function readable(key: string): string {
  const words = key
    .replace(/_/g, " ")
    .replace(/\bkm\b/, "(km)")
    .replace(/\bid\b/, "ID");
  return words.charAt(0).toUpperCase() + words.slice(1);
}

type Name = (group: string, key: string, fallback: string) => string;

/** Who did something: `operator`, `scheduler`, `agent:<role or model>`, `tool:<name>` or the name of a user. */
export function actor(id: string, name: Name): string {
  const [kind, rest] = id.split(/:(.*)/) as [string, string | undefined];
  if (kind === "user" && rest) return rest;
  if (kind === "agent" && rest) return name("role", rest, rest);
  return kind === "tool" ? name("actor", "system", "system") : name("actor", id, id);
}

const PATTERNS: [RegExp, (words: string, rest: string, name: Name) => string][] = [
  [/^(Weather station|Buoy|Coastal station) (\S+)$/, (w, rest) => `${w} ${rest}`],
  [
    /^(Fire), (\d+) detections?$/,
    (w, n, name) => `${w}, ${n} ${name("title", Number(n) === 1 ? "detection" : "detections", "detections")}`,
  ],
  [
    /^([A-Z][a-z ]+) in (.+)$/,
    (w, rest, name) => `${w} in ${rest.replace(/ and (\d+) more$/, name("title", "and more", " and $1 more"))}`,
  ],
];

/** The title of an entry in the reader's language, if the program knows how its connector builds it. */
export function titled(title: string, name: Name): string {
  const whole = name("title", title, "");
  if (whole) return whole;
  for (const [pattern, build] of PATTERNS) {
    const [, words = "", rest = ""] = pattern.exec(title) ?? [];
    const known = words && name("title", words, "");
    if (known) return build(known, rest, name);
  }
  return title;
}
