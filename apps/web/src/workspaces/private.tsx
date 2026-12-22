import "../styles/work.css";
import {
  Activity as ActivityIcon,
  Bot,
  ChartSpline,
  Database,
  FolderKanban,
  Map as MapIcon,
  NotebookTabs,
  Plug,
  Settings2,
  Waypoints,
} from "lucide-react";
import { lazy, useEffect } from "react";
import { reader } from "#reader";
import { useStore } from "../app/store";
import { client } from "../data/api";
import { announce } from "../data/live";
import { queryClient } from "../data/queries";
import { useBoards, useMay } from "../data/work";
import { addTexts, useText } from "../i18n";
import { workDe } from "../i18n/work.de";
import { workEn } from "../i18n/work.en";
import { Section } from "../panels/Layers";
import { MapWorkspace } from "./MapWorkspace";
import type { Workspace } from "./types";

export { RecordActions } from "./RecordActions";
export { Review } from "./Review";
export { Gate } from "./SignIn";

addTexts({ en: workEn, de: workDe });

const Board = lazy(() => import("./board/BoardWorkspace").then((m) => ({ default: m.BoardWorkspace })));
const Graph = lazy(() => import("./Graph").then((m) => ({ default: m.GraphWorkspace })));
const Feed = lazy(() => import("./Feed").then((m) => ({ default: m.FeedWorkspace })));
const Agents = lazy(() => import("./Agents").then((m) => ({ default: m.AgentsWorkspace })));
const Forecasts = lazy(() => import("./Forecasts").then((m) => ({ default: m.ForecastsWorkspace })));
const Sources = lazy(() => import("./Sources").then((m) => ({ default: m.SourcesWorkspace })));
const Integrations = lazy(() => import("./Integrations").then((m) => ({ default: m.IntegrationsWorkspace })));
const Settings = lazy(() => import("./Settings").then((m) => ({ default: m.SettingsWorkspace })));

const World = () => <MapWorkspace extra={<Projects />} />;

export const workspaces: Workspace[] = [
  { id: "map", title: "nav.map", Icon: MapIcon, Page: World },
  { id: "board", title: "nav.board", Icon: NotebookTabs, Page: Board },
  { id: "feed", title: "nav.feed", Icon: ActivityIcon, Page: Feed },
  { id: "forecasts", title: "nav.forecasts", Icon: ChartSpline, Page: Forecasts },
  { id: "graph", title: "nav.graph", Icon: Waypoints, Page: Graph },
  { id: "agents", title: "nav.agents", Icon: Bot, Page: Agents },
  { id: "sources", title: "nav.sources", Icon: Database, Page: Sources },
  { id: "integrations", title: "nav.integrations", Icon: Plug, Page: Integrations },
  { id: "settings", title: "nav.settings", Icon: Settings2, Page: Settings },
];

/** The workspaces the signed-in person can do something in. */
export function useWorkspaces(): Workspace[] {
  const admin = useMay("Administer");
  const mayAsk = useMay("UseAi");
  const mayFollow = useMay("MissionsRead");
  return workspaces.filter((w) => (w.id === "integrations" ? admin : w.id === "agents" ? mayAsk || mayFollow : true));
}

/** The research projects at the side of the map. */
function Projects() {
  const { t } = useText();
  const list = useBoards().data ?? [];
  const editable = useMay("BoardsWrite");
  return (
    <Section title={t("side.projects")} icon={<FolderKanban size={16} aria-hidden="true" />} open={false}>
      {list.length === 0 && <p className="quiet">{t(editable ? "board.noneHelp" : "board.none")}</p>}
      <ul className="plain-list">
        {list.map((b) => (
          <li key={b.id}>
            <a href={`#/board/${encodeURIComponent(b.id)}`}>{b.title}</a>
          </li>
        ))}
      </ul>
      <a href="#/board">{t("board.all")}</a>
    </Section>
  );
}

// A session can end while the page is open. Asking again who is there brings the sign-in form back.
client.use({
  onResponse: ({ response, schemaPath }) => {
    if (response.status === 401 && schemaPath !== "/api/v1/session") queryClient.invalidateQueries({ queryKey: ["meta"] });
  },
});

/** What to load again after an entry of the journal. */
const STALE: Record<string, string[]> = {
  event: ["layer", "layers", "sources", "grids", "series", "record", "forecast"],
  system: ["layer", "layers", "sources", "grids", "series", "record", "integrations"],
  research: ["boards", "board"],
  agent: ["missions", "mission", "boards", "board"],
};

/** Loads again what the server says has changed. */
export function useLive() {
  const set = useStore((s) => s.set);
  useEffect(() => {
    const stale = new Set<string>();
    let timer: ReturnType<typeof setTimeout> | undefined;
    const stop = reader.follow(
      (entry) => {
        announce(entry);
        for (const key of STALE[entry.stream] ?? []) stale.add(key);
        // A refresh writes several entries at once; one round of loading covers them.
        timer ??= setTimeout(() => {
          timer = undefined;
          for (const key of stale) queryClient.invalidateQueries({ queryKey: [key] });
          stale.clear();
        }, 600);
      },
      (connected) => {
        if (connected && !useStore.getState().connected) queryClient.invalidateQueries();
        set({ connected });
      },
    );
    return () => {
      clearTimeout(timer);
      stop();
    };
  }, [set]);
}
