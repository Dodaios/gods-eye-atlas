import { keepPreviousData, QueryClient, useQueries, useQuery } from "@tanstack/react-query";
import { useRef } from "react";
import { reader } from "#reader";
import type { Focus } from "../map/frame";
import type { LayerQuery } from "./reader";
import type { LayerData, LayerView } from "./schema";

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
export function useLayerData(views: LayerView[], query: (view: LayerView) => LayerQuery, focus?: Focus): LoadedLayer[] {
  const whole = useQueries({ queries: views.map((view) => layerQuery({ view, query: query(view) })) });
  const parts = useQueries({
    queries: views.map((view, i) =>
      layerQuery({
        view,
        query: { ...query(view), ...focus },
        enabled: Boolean(reader.hasParts && focus && whole[i]?.data?.binned),
      }),
    ),
  });
  const loaded = views.map((view, i): LoadedLayer => {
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
  a.view === b.view && a.data === b.data && a.total === b.total && a.loading === b.loading && a.failed === b.failed;
