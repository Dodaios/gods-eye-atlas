import { useCallback, useEffect, useRef, useState } from "react";
import { queryClient } from "../../data/queries";
import type { BoardView } from "../../data/schema";
import { boards, useBoard } from "../../data/work";
import { added, applied, type BoardPatch, isEmpty, reverse } from "./model";

const KEPT_STEPS = 100;
type Step = { redo: BoardPatch; undo: BoardPatch };

/** One board with its history. Changes show at once and are saved in the order they were made. */
export function useBoardEditor(id: string) {
  const query = useBoard(id);
  const [past, setPast] = useState<Step[]>([]);
  const [future, setFuture] = useState<Step[]>([]);
  const [error, setError] = useState<string>();
  const queue = useRef<Promise<unknown>>(Promise.resolve());
  const waiting = useRef(0);
  const [saving, setSaving] = useState(false);

  const current = useCallback(() => queryClient.getQueryData<BoardView>(["board", id]), [id]);

  const enqueue = useCallback(
    <T>(work: () => Promise<T>, done: (result: T) => void) => {
      waiting.current++;
      setSaving(true);
      const settle = () => {
        waiting.current--;
        if (waiting.current === 0) setSaving(false);
      };
      queue.current = queue.current.then(async () => {
        try {
          const result = await work();
          settle();
          done(result);
        } catch (e) {
          settle();
          setError(e instanceof Error ? e.message : String(e));
          // What the server has is what counts.
          await queryClient.invalidateQueries({ queryKey: ["board", id] });
        }
      });
      return queue.current;
    },
    [id],
  );

  const send = useCallback(
    (p: BoardPatch) => {
      queryClient.cancelQueries({ queryKey: ["board", id] });
      queryClient.setQueryData<BoardView>(["board", id], (v) => v && applied(v, p));
      enqueue(
        () => boards.change(id, p),
        // An answer that later changes have overtaken would jump back for a moment.
        (view) => waiting.current === 0 && queryClient.setQueryData(["board", id], view),
      );
    },
    [id, enqueue],
  );

  const change = useCallback(
    (p: BoardPatch | undefined) => {
      const view = current();
      if (!p || !view || isEmpty(p)) return;
      const step = { redo: p, undo: reverse(view, p) };
      setPast((s) => [...s.slice(-KEPT_STEPS), step]);
      setFuture([]);
      setError(undefined);
      send(p);
    },
    [current, send],
  );

  /** Something the server works out itself, such as a comparison. It can be taken back like the rest. */
  const perform = useCallback(
    (work: () => Promise<unknown>) => {
      setError(undefined);
      return enqueue(
        async () => {
          const before = current();
          await work();
          const after = await boards.get(id);
          return { before, after };
        },
        ({ before, after }) => {
          queryClient.setQueryData(["board", id], after);
          if (!before) return;
          const redo = added(before, after);
          if (!isEmpty(redo)) setPast((s) => [...s.slice(-KEPT_STEPS), { redo, undo: reverse(before, redo) }]);
          setFuture([]);
        },
      );
    },
    [current, enqueue, id],
  );

  const undo = useCallback(() => {
    const step = past.at(-1);
    if (!step) return;
    setPast(past.slice(0, -1));
    setFuture([...future, step]);
    send(step.undo);
  }, [past, future, send]);

  const redo = useCallback(() => {
    const step = future.at(-1);
    if (!step) return;
    setFuture(future.slice(0, -1));
    setPast([...past, step]);
    send(step.redo);
  }, [past, future, send]);

  useEffect(() => {
    if (!saving) return;
    const warn = (e: BeforeUnloadEvent) => e.preventDefault();
    addEventListener("beforeunload", warn);
    return () => removeEventListener("beforeunload", warn);
  }, [saving]);

  return {
    query,
    view: query.data,
    change,
    perform,
    undo: past.length ? undo : undefined,
    redo: future.length ? redo : undefined,
    saving,
    error,
    clearError: () => setError(undefined),
  };
}

export type BoardEditor = ReturnType<typeof useBoardEditor>;
