import { Info, Map as MapIcon } from "lucide-react";
import type { ReactNode } from "react";
import { useMeta, useSources } from "../data/queries";
import { useText } from "../i18n";
import { Ago, Empty, Facts, Outside, Problem, State } from "../ui";
import { MapWorkspace } from "./MapWorkspace";
import type { RecordActionsProps, Workspace } from "./types";

/** A visitor can read everything here and change nothing. */
export const Gate = ({ children }: { children: ReactNode }) => children;
export const RecordActions = (_: RecordActionsProps) => null;
export const Review = (_: { sourceId: string }) => null;
export const useLive = () => {};
export const useWorkspaces = () => workspaces;

export const workspaces: Workspace[] = [
  { id: "map", title: "nav.map", Icon: MapIcon, Page: () => <MapWorkspace /> },
  { id: "about", title: "nav.about", Icon: Info, Page: About },
];

function About() {
  const { t, full, number } = useText();
  const meta = useMeta().data;
  const list = useSources();
  return (
    <div className="page">
      <header className="page-head">
        <div>
          <h1>{t("nav.about")}</h1>
          {meta?.generated_at && <p className="quiet">{t("about.snapshot", { time: full(meta.generated_at) })}</p>}
        </div>
      </header>
      {list.error && <Problem error={list.error} retry={() => list.refetch()} />}
      {list.data?.length === 0 && <Empty title={t("about.none")} />}
      {list.data?.map((s) => (
        <section key={s.id} className="stack about-source">
          <h2>{s.name}</h2>
          <p>{s.description}</p>
          <Facts
            rows={[
              [t("about.state"), <State key="s" state={s.status.state} />],
              [t("about.data"), s.status.data_timestamp && <Ago key="t" at={s.status.data_timestamp} />],
              [t("about.count"), s.status.record_count > 0 && number(s.status.record_count, 0)],
              [t("about.coverage"), s.coverage.description],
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
              [t("about.attribution"), s.license.attribution],
            ]}
          />
          {s.known_limitations && s.known_limitations.length > 0 && (
            <>
              <h3>{t("about.limits")}</h3>
              <ul>
                {s.known_limitations.map((l) => (
                  <li key={l}>{l}</li>
                ))}
              </ul>
            </>
          )}
        </section>
      ))}
      <p>
        <a href="./third-party-licences.txt" download="third-party-licences.txt">
          {t("about.licences")}
        </a>
      </p>
    </div>
  );
}
