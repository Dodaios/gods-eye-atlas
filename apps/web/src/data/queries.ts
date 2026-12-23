import { keepPreviousData, QueryClient, useQueries, useQuery } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import { reader } from "#reader";
import type { Focus, Frame } from "../map/frame";
import type { LayerQuery } from "./reader";
import type { LayerData, LayerView, LookState } from "./schema";

export const queryClient = new QueryClient({
  // New data is announced by the server's event stream, so nothing here polls quickly.
  defaultOptions: { queries: { staleTime: 60_000, refetchOnWindowFocus: false, retry: 1, networkMode: "always" } },
});

export const useMeta = () => useQuery({ queryKey: ["meta"], queryFn: reader.meta });
export const useSources = () => useQuery({ queryKey: ["sources"], queryFn: reader.sources, refetchInterval: 60_000 });
export const useLayers = () => useQuery({ queryKey: ["layers"], queryFn: reader.layers, refetchInterval: 60_000 });
export const useGrids = () => useQuery({ queryKey: ["grids"], queryFn: reader.grids });
export const useSeriesList = () => useQuery({ queryKey: ["series"], queryFn: reader.series });

export function useGrid(metric: string | undefined, at: string | undefined) {
  return useQuery({
    queryKey: ["grid", metric, at],
    queryFn: () => reader.grid(metric as string, at as string),
    enabled: Boolean(metric && at),
    // A model step for a given run does not change, and it is large.
    staleTime: 600_000,
    placeholderData: keepPreviousData,
  });
}

export function useRecord(id: string | undefined) {
  return useQuery({ queryKey: ["record", id], queryFn: () => reader.record(id as string), enabled: Boolean(id) });
}

export type LoadedLayer = {
  view: LayerView;
  data?: LayerData;
  /** How many entries there are, also outside the part of the map being looked at. */
  total?: number;
  loading: boolean;
  failed?: string;
  /** Shown only from closer by. */
  far?: boolean;
};

type LayerRequest = { view: LayerView; query: LayerQuery; enabled?: boolean };

const layerQuery = ({ view, query, enabled = true }: LayerRequest) => ({
  queryKey: ["layer", view.id, query],
  queryFn: () => reader.layer(view.id, query),
  placeholderData: keepPreviousData,
  refetchInterval: 5 * 60_000,
  enabled,
});

/**
 * The data of the given layers at one moment. The previous picture stays until the next is there.
 * A layer with too many entries for one map is asked for once more for the part being looked at.
 */
export function useLayerData(
  views: LayerView[],
  query: (view: LayerView) => LayerQuery | undefined,
  focus?: Focus,
): LoadedLayer[] {
  const asked = views.map(query);
  const whole = useQueries({
    queries: views.map((view, i) => layerQuery({ view, query: asked[i] ?? {}, enabled: Boolean(asked[i]) })),
  });
  const parts = useQueries({
    queries: views.map((view, i) =>
      layerQuery({
        view,
        query: { ...asked[i], ...focus },
        enabled: Boolean(asked[i] && !asked[i]?.bbox && reader.hasParts && focus && whole[i]?.data?.binned),
      }),
    ),
  });
  const loaded = views.map((view, i): LoadedLayer => {
    if (!asked[i]) return { view, loading: false, far: true };
    const [all, part] = [whole[i], parts[i]];
    const shown = all?.data?.binned && part?.data ? part : all;
    return {
      view,
      data: shown?.data,
      total: all?.data?.total,
      loading: Boolean(all?.isFetching || part?.isFetching),
      failed: shown?.error?.message,
    };
  });
  // The map and the lists compare by identity, so an unchanged picture stays the same object.
  const last = useRef(loaded);
  if (loaded.length !== last.current.length || loaded.some((l, i) => !same(l, last.current[i] as LoadedLayer)))
    last.current = loaded;
  return last.current;
}

const same = (a: LoadedLayer, b: LoadedLayer) =>
  a.view === b.view &&
  a.far === b.far &&
  a.data === b.data &&
  a.total === b.total &&
  a.loading === b.loading &&
  a.failed === b.failed;

/**
 * Has the server ask providers about the part of the map being looked at, for as long as the page is
 * looked at. Whoever only moves past a place asks for nothing.
 */
export function useLook(ids: string[], bounds: Frame | undefined): Record<string, LookState> {
  const [states, setStates] = useState<Record<string, LookState>>({});
  const wanted = ids.join();
  const place = bounds?.map((n) => n.toFixed(2)).join();
  useEffect(() => {
    if (!wanted || !place || !reader.look) return;
    const look = reader.look;
    const [west, south, east, north] = place.split(",").map(Number) as Frame;
    let current = true;
    const timers = new Set<ReturnType<typeof setTimeout>>();
    const later = (id: string, seconds: number) => {
      const timer = setTimeout(() => {
        timers.delete(timer);
        ask(id);
      }, seconds * 1000);
      timers.add(timer);
    };
    const ask = async (id: string) => {
      if (document.hidden) return later(id, 5);
      const report = await look(id, [west, south, east, north]).catch(() => undefined);
      if (!current) return;
      const state = report?.state ?? "failed";
      setStates((old) => (old[id] === state ? old : { ...old, [id]: state }));
      // Somebody else may have asked first, or this page while the map was moving.
      if (state === "updated" || state === "fresh") {
        queryClient.invalidateQueries({ queryKey: ["layer", id] });
        queryClient.invalidateQueries({ queryKey: ["layers"] });
      }
      later(id, Math.max(10, report?.again_in_secs ?? 120));
    };
    for (const id of wanted.split(",")) later(id, 0.8);
    return () => {
      current = false;
      for (const timer of timers) clearTimeout(timer);
    };
  }, [wanted, place]);
  return states;
}
