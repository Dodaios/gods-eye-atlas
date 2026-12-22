import { useQueries } from "@tanstack/react-query";
import { FolderPlus, Plus } from "lucide-react";
import { useState } from "react";
import { useWork } from "../app/work";
import { boards, useBoards, useChange, useMay } from "../data/work";
import { useText } from "../i18n";
import { Button, Menu, Problem } from "../ui";
import { TextDialog } from "./board/Dialogs";
import { freePlace } from "./board/model";
import type { RecordActionsProps } from "./types";
import { WeatherBeside } from "./WeatherBeside";

/** Takes an entry of the map to a research board, and shows where it already is. */
export function RecordActions({ record }: RecordActionsProps) {
  const { t } = useText();
  const list = useBoards().data ?? [];
  const last = useWork((s) => s.boardId);
  const setWork = useWork((s) => s.set);
  const editable = useMay("BoardsWrite");
  const [naming, setNaming] = useState(false);
  const recent = list.slice(0, 12);
  const views = useQueries({ queries: recent.map((b) => ({ queryKey: ["board", b.id], queryFn: () => boards.get(b.id) })) });
  const on = recent.filter((_, i) => views[i]?.data?.nodes.some((n) => n.record_id === record.id));
  const pin = useChange(
    async (board: string) => {
      const view = await boards.get(board);
      const right = Math.max(0, ...view.nodes.filter((n) => !n.parent_id).map((n) => n.x + 290));
      const at = freePlace(view, view.nodes.length ? { x: right, y: 0 } : { x: 0, y: 0 });
      await boards.pin(board, record.id, at.x, at.y);
      setWork({ boardId: board });
    },
    "board",
    "boards",
  );
  const create = useChange((title: string) => boards.create(title), "boards");
  const board = list.find((b) => b.id === last) ?? list[0];
  return (
    <div className="stack">
      {editable && (
        <div className="buttons">
          {board && !on.includes(board) && (
            <Button icon={<Plus size={14} />} disabled={pin.isPending} onClick={() => pin.mutate(board.id)}>
              {t("actions.addTo", { board: board.title })}
            </Button>
          )}
          <Menu label={t(board ? "actions.other" : "actions.add")} icon={<FolderPlus size={14} />}>
            {list
              .filter((b) => b !== board)
              .map((b) => (
                <button key={b.id} type="button" onClick={() => pin.mutate(b.id)}>
                  {b.title}
                </button>
              ))}
            <button type="button" onClick={() => setNaming(true)}>
              {t("board.new")} …
            </button>
          </Menu>
        </div>
      )}
      {(pin.error ?? create.error) && <Problem error={pin.error ?? create.error} />}
      {on.length > 0 && (
        <p>
          {t("actions.on")}{" "}
          {on.map((b, i) => (
            <span key={b.id}>
              {i > 0 && ", "}
              <a href={`#/board/${encodeURIComponent(b.id)}`}>{b.title}</a>
            </span>
          ))}
        </p>
      )}
      {record.kind === "airport_activity" && <WeatherBeside id={record.id} />}
      {naming && (
        <TextDialog
          title={t("board.new")}
          button={t("board.create")}
          onClose={() => setNaming(false)}
          onDone={(title) => {
            setNaming(false);
            create.mutate(title, { onSuccess: (b) => pin.mutate(b.id) });
          }}
        />
      )}
    </div>
  );
}
