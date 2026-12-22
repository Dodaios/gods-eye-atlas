import { keepPreviousData, QueryClient, useQueries, useQuery } from "@tanstack/react-query";
import { reader } from "#reader";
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

export type LoadedLayer = { view: LayerView; data?: LayerData; loading: boolean; failed?: string };

/** The data of the given layers at one moment. The previous picture stays until the next is there. */
export function useLayerData(views: LayerView[], query: (view: LayerView) => LayerQuery): LoadedLayer[] {
  return useQueries({
    queries: views.map((v) => ({
      queryKey: ["layer", v.id, query(v)],
      queryFn: () => reader.layer(v.id, query(v)),
      placeholderData: keepPreviousData,
      refetchInterval: 5 * 60_000,
    })),
    combine: (results) =>
      results.map((r, i) => ({
        view: views[i] as LayerView,
        data: r.data,
        loading: r.isFetching,
        failed: r.error?.message,
      })),
  });
}
