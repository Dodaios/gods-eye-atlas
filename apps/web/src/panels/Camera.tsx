import { RefreshCw } from "lucide-react";
import { useEffect, useState } from "react";
import { reader } from "#reader";
import type { RecordView } from "../data/schema";
import { useText } from "../i18n";
import { Button, Choice, Outside } from "../ui";

/** No provider renews its pictures faster than this, and nobody should ask for them more often. */
const SHORTEST = 30;

/** What an official camera shows now. The picture is only passed on: it is stored nowhere. */
export function Camera({ record }: { record: RecordView }) {
  const { t, time } = useText();
  const a = record.attributes ?? {};
  const views = Array.isArray(a.views) ? a.views.length : 1;
  const every = Math.max(SHORTEST, Number(a.picture_every_secs) || 60);
  const [view, setView] = useState(0);
  const [shot, setShot] = useState(() => Date.now());
  const [state, setState] = useState<"wait" | "there" | "failed">("wait");
  useEffect(() => {
    const timer = setInterval(() => {
      if (document.hidden) return;
      // Many cameras fail for a moment only.
      setState((s) => (s === "failed" ? "wait" : s));
      setShot(Date.now());
    }, every * 1000);
    return () => clearInterval(timer);
  }, [every]);
  const address = reader.preview(record, view);
  if (!address) return null;
  return (
    <figure className="preview camera">
      {state !== "failed" && (
        <img
          src={`${address}&t=${shot}`}
          alt={t("camera.picture", { name: record.title })}
          onLoad={() => setState("there")}
          onError={() => setState("failed")}
        />
      )}
      <figcaption role="status">
        {t(state === "failed" ? "camera.failed" : state === "wait" ? "camera.wait" : "camera.at", { time: time(shot) })}
      </figcaption>
      <div className="buttons">
        {views > 1 && (
          <Choice
            label={t("camera.views")}
            value={view}
            onChange={(v) => {
              setState("wait");
              setView(v);
            }}
            options={Array.from({ length: views }, (_, i) => ({ value: i, label: String(i + 1) }))}
          />
        )}
        <Button
          icon={<RefreshCw size={14} />}
          onClick={() => {
            if (state === "failed") setState("wait");
            setShot(Date.now());
          }}
        >
          {t("camera.again")}
        </Button>
      </div>
      <p className="quiet">
        {t("camera.note")}{" "}
        {typeof a.official_page === "string" && <Outside href={a.official_page}>{t("camera.official")}</Outside>}
      </p>
    </figure>
  );
}
