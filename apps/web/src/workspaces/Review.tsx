import { useState } from "react";
import { useSources } from "../data/queries";
import type { SourceView } from "../data/schema";
import { sources, useChange, useMay } from "../data/work";
import { useText } from "../i18n";
import { Button, Dialog, Facts, Outside, Problem } from "../ui";

/** Shows under which conditions a source may be used, and switches it on for whoever accepts them. */
export function ReviewDialog({ source: s, onClose }: { source: SourceView; onClose: () => void }) {
  const { t } = useText();
  const on = useChange(() => sources.switch(s.id, true), "sources", "layers", "layer");
  return (
    <Dialog title={t("review.title", { name: s.name })} onClose={onClose}>
      <div className="stack">
        <p>{t("review.why")}</p>
        <Facts
          rows={[
            [
              t("about.provider"),
              <Outside key="p" href={s.provider_url}>
                {s.provider}
              </Outside>,
            ],
            [
              t("record.license"),
              <Outside key="l" href={s.license.url}>
                {s.license.name}
              </Outside>,
            ],
          ]}
        />
        <ul>
          {(s.known_limitations ?? []).map((l) => (
            <li key={l}>{l}</li>
          ))}
        </ul>
        {on.error && <Problem error={on.error} />}
        <footer>
          <Button onClick={onClose}>{t("review.leave")}</Button>
          <Button look="main" disabled={on.isPending} onClick={() => on.mutate(undefined, { onSuccess: onClose })}>
            {t("review.accept")}
          </Button>
        </footer>
      </div>
    </Dialog>
  );
}

/** Stands at a layer whose source waits for that decision. */
export function Review({ sourceId }: { sourceId: string }) {
  const { t } = useText();
  const may = useMay("Administer");
  const source = useSources().data?.find((s) => s.id === sourceId) as SourceView | undefined;
  const [open, setOpen] = useState(false);
  if (!source || !may) return <small>{t("review.off")}</small>;
  return (
    <>
      <Button onClick={() => setOpen(true)}>{t("review.open")}</Button>
      {open && <ReviewDialog source={source} onClose={() => setOpen(false)} />}
    </>
  );
}
