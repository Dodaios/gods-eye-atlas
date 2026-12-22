import { create } from "zustand";
import { persist } from "zustand/middleware";

export type Selection = { type: "record"; id: string } | { type: "point"; lon: number; lat: number; name?: string };

export type SavedView = {
  id: string;
  name: string;
  camera: Camera;
  layers: Record<string, boolean>;
  weather: Weather;
};

export type Camera = { lon: number; lat: number; zoom: number };

export type Weather = { field?: string; isobars: boolean; wind: boolean };

type State = {
  /** Only what differs from a layer's own default, so new layers keep theirs. */
  layers: Record<string, boolean>;
  heat: Record<string, boolean>;
  weather: Weather;
  globe: boolean;
  /** The Earth as a weather satellite saw it yesterday, in place of the drawn map. */
  satellite: boolean;
  /** Nothing until the map has been drawn once. */
  camera?: Camera;
  /** Hours before now that the timeline covers. */
  range: number;
  minMagnitude: number;
  savedViews: SavedView[];
  leftOpen: boolean;
  rightOpen?: boolean;
  language: "en" | "de";
  // Not remembered:
  /** The moment shown; nothing means now. */
  at?: string;
  selection?: Selection;
  /** A target for the map, with a counter so the same place can be asked for twice. */
  goal?: Camera & { n: number };
  highlighted?: string;
  liveSince?: number;
  connected: boolean;
};

type Actions = {
  set: (patch: Partial<State>) => void;
  toggleLayer: (id: string, on: boolean) => void;
  flyTo: (camera: Camera) => void;
  select: (selection?: Selection) => void;
};

const browserLanguage = () => (typeof navigator !== "undefined" && navigator.language.startsWith("de") ? "de" : "en");

export const useStore = create<State & Actions>()(
  persist(
    (set) => ({
      layers: {},
      heat: {},
      weather: { field: "temperature_2m", isobars: false, wind: false },
      globe: false,
      satellite: false,
      range: 168,
      minMagnitude: 0,
      savedViews: [],
      leftOpen: true,
      language: browserLanguage(),
      connected: false,
      set: (patch) => set(patch),
      toggleLayer: (id, on) => set((s) => ({ layers: { ...s.layers, [id]: on } })),
      flyTo: (camera) => set((s) => ({ goal: { ...camera, n: (s.goal?.n ?? 0) + 1 } })),
      select: (selection) => set({ selection }),
    }),
    {
      name: "atlas-view",
      version: 1,
      partialize: ({
        layers,
        heat,
        weather,
        globe,
        satellite,
        camera,
        range,
        minMagnitude,
        savedViews,
        leftOpen,
        rightOpen,
        language,
      }) => ({
        layers,
        heat,
        weather,
        globe,
        satellite,
        camera,
        range,
        minMagnitude,
        savedViews,
        leftOpen,
        rightOpen,
        language,
      }),
    },
  ),
);
