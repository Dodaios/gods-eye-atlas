import { useMemo } from "react";
import type { BoardView, LayerData, LayerView } from "../../data/schema";
import { useText } from "../../i18n";
import { frame } from "../../map/frame";
import { WorldMap } from "../../map/WorldMap";

/** The places of a board's cards. Where a card lies on the board has nothing to do with its place on Earth. */
export default function BoardMap({ view }: { view: BoardView }) {
  const { t } = useText();
  const title = t("board.cardsOnMap");
  const layers = useMemo(() => {
    const features = view.nodes.flatMap(({ record: r }) =>
      r?.geometry
        ? {
            type: "Feature",
            geometry: r.geometry,
            properties: { id: r.id, title: r.title, value: r.value, unit: r.unit, t: Date.parse(r.event_time) },
          }
        : [],
    );
    const data: LayerData = {
      type: "FeatureCollection",
      layer_id: "board",
      features,
      total: features.length,
      binned: false,
      note: "data",
      state: "CURRENT",
      time_basis: "current",
    };
    const layer = {
      id: "board",
      kind: "board",
      source_id: "board",
      title,
      group: "",
      simulated: false,
      visible_by_default: true,
      style: { shape: "ring", color: "#f3ead7" },
    } as unknown as LayerView;
    return [{ view: layer, data, loading: false }];
  }, [view, title]);
  const around = useMemo(
    () =>
      frame(
        view.nodes.flatMap(({ record: r }) =>
          r?.geometry?.type === "Point" ? [r.geometry.coordinates as [number, number]] : [],
        ),
      ),
    [view],
  );
  return <WorldMap layers={layers} fields={{}} onGroup={() => {}} onMove={() => {}} frame={around ?? [-170, -55, 190, 75]} />;
}
