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
