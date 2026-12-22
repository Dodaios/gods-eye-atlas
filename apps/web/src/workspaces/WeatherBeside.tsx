import { useQuery } from "@tanstack/react-query";
import { Lightbulb } from "lucide-react";
import { useWork } from "../app/work";
import { boards, useBoards, useChange, useMay, weatherBeside } from "../data/work";
import { useText } from "../i18n";
import { readable } from "../panels/words";
import { Button, Facts, Problem } from "../ui";
import { freePlace } from "./board/model";

/** Totals of an airport and the weather there, next to each other. */
export function WeatherBeside({ id }: { id: string }) {
  const { t, name, number } = useText();
  const beside = useQuery({ queryKey: ["beside", id], queryFn: () => weatherBeside(id) });
  const list = useBoards().data ?? [];
  const last = useWork((s) => s.boardId);
  const setWork = useWork((s) => s.set);
  const editable = useMay("BoardsWrite");
  const note = useChange(
    async () => {
      const board = (list.find((b) => b.id === last) ?? list[0] ?? (await boards.create(t("beside.title")))).id;
      const at = freePlace(await boards.get(board), { x: 0, y: 0 });
      await boards.noteWeather(board, id, at.x, at.y);
      setWork({ boardId: board });
      return board;
    },
    "board",
    "boards",
  );
  const b = beside.data;
  if (!b?.weather.length) return null;
  const percent = (n?: number | null) => (n == null ? t("beside.unknown") : `${number(n, 1)} %`);
  const usual =
    b.usual_delayed_percent == null ? t("beside.noUsual") : t("beside.usual", { n: percent(b.usual_delayed_percent) });
  // The two parts of the wind are for drawing arrows.
  const weather = b.weather.filter((w) => !/^wind_[uv]_/.test(w.metric));
  return (
    <section className="stack">
      <h3>{t("beside.title")}</h3>
      <Facts
        rows={[
          [t("beside.share"), `${percent(b.delayed_percent)} (${usual})`],
          [t("beside.cancelled"), percent(b.cancelled_percent)],
          ...weather.map((w): [string, string] => [name("metric", w.metric, w.label), `${number(w.value, 1)} ${w.unit}`]),
        ]}
      />
      <p>
        {b.notable.length > 0
          ? `${t("beside.stands")} ${b.notable.map((n) => name("beside", n, readable(n))).join(", ")}.`
          : t("beside.none")}
      </p>
      <p className="quiet">{t("beside.note")}</p>
      {note.error && <Problem error={note.error} />}
      {editable && b.notable.length > 0 && !note.data && (
        <Button icon={<Lightbulb size={14} />} disabled={note.isPending} onClick={() => note.mutate()}>
          {t("beside.add")}
        </Button>
      )}
      {note.data && (
        <p role="status">
          {t("actions.on")}{" "}
          <a href={`#/board/${encodeURIComponent(note.data)}`}>
            {list.find((x) => x.id === note.data)?.title ?? t("beside.title")}
          </a>
        </p>
      )}
    </section>
  );
}
