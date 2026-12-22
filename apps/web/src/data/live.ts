import type { Activity } from "./schema";

type Listener = (entry: Activity) => void;
const listeners = new Set<Listener>();

/** The page keeps one connection to the journal; every part that wants the entries listens here. */
export function onActivity(listener: Listener): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

export const announce = (entry: Activity) => {
  for (const l of listeners) l(entry);
};
