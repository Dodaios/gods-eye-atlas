import { Globe2, Layers, Map as MapIcon, Maximize, Minimize, PanelRight } from "lucide-react";
import { lazy, type ReactNode, Suspense, useCallback, useEffect, useMemo, useState } from "react";
import { useStore } from "../app/store";
import { useGrid, useGrids, useLayerData, useLayers, useLook, useMeta, useSources } from "../data/queries";
import type { LayerQuery } from "../data/reader";
import type { LayerView } from "../data/schema";
import { useText } from "../i18n";
import { type DataFeature, without } from "../map/dataLayers";
import { type Focus, focusOf } from "../map/frame";
import { isByPlace, isNear, STREETS_FROM, smallest, stepOf as zoomStep } from "../map/levels";
import { type Bounds, DetailPanel, inside } from "../panels/Details";
import { isShown, LayerPanel } from "../panels/Layers";
import { Timeline } from "../panels/Timeline";
import { nearestStep } from "../panels/time";
import { Button, Outside, Problem, useNow } from "../ui";

// The map library is the largest part of the program, so the frame around it appears first.
const WorldMap = lazy(() => import("../map/WorldMap").then((m) => ({ default: m.WorldMap })));

export function MapWorkspace({ extra }: { extra?: ReactNode }) {
  const { t } = useText();
  const { at, range, minMagnitude, layers: choices, weather, globe, satellite, leftOpen, selection, set, select } = useStore();
  const rightOpen = useStore((s) => s.rightOpen) ?? innerWidth > 1100;
  const [group, setGroup] = useState<string[]>();
  const [bounds, setBounds] = useState<Bounds>();
  const [focus, setFocus] = useState<Focus>();
  const [zoom, setZoom] = useState(0);
  const moved = useCallback((b: Bounds, zoom: number) => {
    setBounds(b);
    setZoom(zoomStep(zoom));
    const next = focusOf(b, zoom);
    setFocus((old) => (old?.bbox === next.bbox && old?.cell === next.cell ? old : next));
  }, []);
  const views = useLayers();
  const grids = useGrids().data ?? [];
  const now = useNow(60_000);

  const all = views.data ?? [];
  const shown = useMemo(() => all.filter((v) => isShown(v, choices)), [all, choices]);
  const ahead = at !== undefined && Date.parse(at) > now;
  const query = useCallback(
    (v: LayerView): LayerQuery | undefined => {
      if (!isNear(v, zoom)) return undefined;
      const least = Math.max(
        smallest(v, zoom) ?? -Infinity,
        v.kind === "earthquake" && minMagnitude > 0 ? minMagnitude : -Infinity,
      );
      return {
        // Nobody knows tomorrow's entries, so for a moment ahead the present ones stay.
        at: ahead ? undefined : at,
        window_hours: v.window_hours ? range : undefined,
        min_value: Number.isFinite(least) ? least : undefined,
        ...(isByPlace(v) && focus),
      };
    },
    [at, ahead, range, minMagnitude, zoom, focus],
  );
  const everything = useLayerData(shown, query, focus);
  const loaded = useMemo(() => {
    // The coarser report about the same things gives way to the closer one, where that one speaks.
    return everything.map((l) => {
      const closer = everything.find((o) => o.view.id === l.view.zoom?.replaced_by)?.data?.features as DataFeature[] | undefined;
      if (!closer?.length || !l.data) return l;
      const features = without(l.data.features as DataFeature[], closer);
      return { ...l, data: { ...l.data, features, total: features.length }, total: features.length };
    });
  }, [everything]);
  const asked = shown.filter((v) => v.on_demand && !at && isNear(v, zoom)).map((v) => v.id);
  const looks = useLook(asked, bounds);
  const meta = useMeta().data;
  const details = Boolean(meta?.detailed_map);
  const detail = useMemo(
    () => ({ streets: details, satellite: details && satellite, offline: meta?.offline }),
    [details, satellite, meta?.offline],
  );

  const moment = at ? Date.parse(at) : now;
  const stepOf = (metric: string | undefined | false) => (metric ? nearestStep(grids, metric, moment) : undefined);
  const wanted = {
    field: stepOf(weather.field),
    pressure: stepOf(weather.isobars && "pressure_msl"),
    u: stepOf(weather.wind && "wind_u_10m"),
    v: stepOf(weather.wind && "wind_v_10m"),
  };
  const field = useGrid(wanted.field?.metric, wanted.field?.valid_at);
  const pressure = useGrid(wanted.pressure?.metric, wanted.pressure?.valid_at);
  const u = useGrid(wanted.u?.metric, wanted.u?.valid_at);
  const v = useGrid(wanted.v?.metric, wanted.v?.valid_at);

  useEffect(() => {
    if (selection || group) set({ rightOpen: true });
  }, [selection, group, set]);

  const openGroup = useCallback(
    (ids: string[]) => {
      select(undefined);
      setGroup(ids);
    },
    [select],
  );

  return (
    <div className={`map-space ${leftOpen ? "left-open" : ""} ${rightOpen ? "right-open" : ""}`}>
      {leftOpen && (
        <aside className="side left" aria-label={t("side.layers")}>
          {views.error ? (
            <Problem error={views.error} retry={() => views.refetch()} />
          ) : (
            <LayerPanel
              views={all}
              loaded={loaded}
              grids={grids}
              step={wanted.field ?? wanted.pressure ?? wanted.u}
              looks={looks}
              bounds={bounds}
              zoom={zoom}
              details={details}
              extra={extra}
            />
          )}
        </aside>
      )}
      <div className="stage">
        <Suspense fallback={<div className="map-wait">{t("loading")} …</div>}>
          <WorldMap
            layers={loaded}
            fields={{
              field: wanted.field && field.data,
              pressure: wanted.pressure && pressure.data,
              u: wanted.u && u.data,
              v: wanted.v && v.data,
            }}
            onGroup={openGroup}
            onMove={moved}
            detail={detail}
          />
        </Suspense>
        <Credits
          streets={details && zoom >= STREETS_FROM}
          satellite={detail.satellite}
          ids={[
            ...loaded
              .filter((l) => (l.data?.features as DataFeature[] | undefined)?.some((f) => !bounds || inside(f, bounds)))
              .map((l) => l.view.source_id),
            ...Object.values(wanted).flatMap((g) => g?.source_id ?? []),
          ]}
        />
        <div className="map-buttons left-side">
          <Button
            icon={<Layers size={17} />}
            aria-label={t(leftOpen ? "side.hide" : "side.show")}
            title={t(leftOpen ? "side.hide" : "side.show")}
            aria-expanded={leftOpen}
            onClick={() => set({ leftOpen: !leftOpen })}
          />
        </div>
        <div className="map-buttons right-side">
          <Button
            icon={globe ? <MapIcon size={17} /> : <Globe2 size={17} />}
            aria-label={t(globe ? "map.flat" : "map.globe")}
            title={t(globe ? "map.flat" : "map.globe")}
            onClick={() => set({ globe: !globe })}
          />
          <FullScreen />
          <Button
            icon={<PanelRight size={17} />}
            aria-label={t(rightOpen ? "panel.hide" : "panel.open")}
            title={t(rightOpen ? "panel.hide" : "panel.open")}
            aria-expanded={rightOpen}
            onClick={() => set({ rightOpen: !rightOpen })}
          />
        </div>
      </div>
      {rightOpen && (
        <aside className="side right" aria-label={t("panel.inView")}>
          <DetailPanel
            loaded={loaded}
            bounds={bounds}
            group={group}
            onBack={() => {
              if (selection) select(undefined);
              else setGroup(undefined);
            }}
          />
        </aside>
      )}
      <Timeline loaded={loaded} grids={grids} />
    </div>
  );
}

const CREDITS_SHOWN = 4;

/** The names the licences ask for, of everything the map shows at the moment. */
function Credits({ ids, streets, satellite }: { ids: string[]; streets: boolean; satellite: boolean }) {
  const { t } = useText();
  const [open, setOpen] = useState(false);
  const all = useSources().data?.filter((s) => ids.includes(s.id)) ?? [];
  // The names of the map itself are always there; a dozen sources would cover the map.
  const sources = open || all.length <= CREDITS_SHOWN ? all : all.slice(0, CREDITS_SHOWN - 1);
  return (
    <ul className="credits">
      <li>
        <Outside href="https://www.naturalearthdata.com">Natural Earth</Outside>
      </li>
      {streets && (
        <li>
          <Outside href="https://openfreemap.org">OpenFreeMap</Outside>{" "}
          <Outside href="https://www.openmaptiles.org">© OpenMapTiles</Outside>{" "}
          <Outside href="https://www.openstreetmap.org/copyright">Data from OpenStreetMap</Outside>
        </li>
      )}
      {satellite && (
        <li>
          <Outside href="https://www.earthdata.nasa.gov/engage/open-data-services-software/earthdata-developer-portal/gibs-api">
            Imagery: NASA GIBS / ESDIS
          </Outside>
        </li>
      )}
      {sources.map((s) => (
        <li key={s.id}>
          <Outside href={s.license.attribution_url ?? s.provider_url}>{s.license.attribution}</Outside>
        </li>
      ))}
      {all.length > CREDITS_SHOWN && (
        <li>
          <button type="button" aria-expanded={open} onClick={() => setOpen(!open)}>
            {t(open ? "credits.fewer" : "credits.more", { n: all.length - sources.length })}
          </button>
        </li>
      )}
    </ul>
  );
}

function FullScreen() {
  const { t } = useText();
  const [on, setOn] = useState(Boolean(document.fullscreenElement));
  useEffect(() => {
    const changed = () => setOn(Boolean(document.fullscreenElement));
    document.addEventListener("fullscreenchange", changed);
    return () => document.removeEventListener("fullscreenchange", changed);
  }, []);
  if (!document.fullscreenEnabled) return null;
  const label = t(on ? "map.leaveFullscreen" : "map.fullscreen");
  return (
    <Button
      icon={on ? <Minimize size={17} /> : <Maximize size={17} />}
      aria-label={label}
      title={label}
      onClick={() => (on ? document.exitFullscreen() : document.documentElement.requestFullscreen())}
    />
  );
}
