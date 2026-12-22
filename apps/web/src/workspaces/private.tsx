import { Map as MapIcon } from "lucide-react";
import { useEffect } from "react";
import { reader } from "#reader";
import { useStore } from "../app/store";
import { queryClient } from "../data/queries";
import { MapWorkspace } from "./MapWorkspace";
import type { RecordActionsProps, Workspace } from "./types";

export const workspaces: Workspace[] = [{ id: "map", title: "nav.map", Icon: MapIcon, Page: MapWorkspace }];

export function RecordActions(_: RecordActionsProps) {
  return null;
}

export function Overlays() {
  return null;
}

/** Loads again what the server says has changed. */
export function useLive() {
  const set = useStore((s) => s.set);
  useEffect(() => {
    const stale = new Set<string>();
    let timer: ReturnType<typeof setTimeout> | undefined;
    const stop = reader.follow(
      (entry) => {
        if (entry.stream !== "event" && entry.stream !== "system") return;
        for (const key of ["layer", "layers", "sources", "grids", "series", "record"]) stale.add(key);
        // A refresh writes several entries at once; one round of loading covers them.
        timer ??= setTimeout(() => {
          timer = undefined;
          for (const key of stale) queryClient.invalidateQueries({ queryKey: [key] });
          stale.clear();
        }, 600);
      },
      (connected) => {
        if (connected && !useStore.getState().connected) queryClient.invalidateQueries();
        set({ connected });
      },
    );
    return () => {
      clearTimeout(timer);
      stop();
    };
  }, [set]);
}
