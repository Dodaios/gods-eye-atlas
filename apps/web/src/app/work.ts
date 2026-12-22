import { useEffect, useState } from "react";
import { create } from "zustand";
import { persist } from "zustand/middleware";

type Work = {
  /** The board used last; new pins go there. */
  boardId?: string;
  mapBeside: boolean;
  set: (patch: Partial<Work>) => void;
};

/** What the private workspaces remember on this device. */
export const useWork = create<Work>()(
  persist((set) => ({ mapBeside: false, set: (patch) => set(patch) }), {
    name: "atlas-work",
    version: 1,
    partialize: ({ boardId, mapBeside }) => ({ boardId, mapBeside }),
  }),
);

const parts = () =>
  location.hash
    .replace(/^#\/?/, "")
    .split("/")
    .map((p) => decodeURIComponent(p));

/** The part of the address behind the workspace, such as the board that is open. */
export function useSubPath(workspace: string): [string | undefined, (id?: string) => void] {
  const read = () => (parts()[0] === workspace ? parts()[1] || undefined : undefined);
  const [id, setId] = useState(read);
  useEffect(() => {
    const changed = () => setId(read());
    addEventListener("hashchange", changed);
    return () => removeEventListener("hashchange", changed);
  });
  return [
    id,
    (next) => {
      location.hash = next ? `/${workspace}/${encodeURIComponent(next)}` : `/${workspace}`;
    },
  ];
}
