import { Ellipsis, WifiOff } from "lucide-react";
import { Component, type ReactNode, Suspense, useEffect, useState } from "react";
import { useLive, useWorkspaces, workspaces } from "#workspaces";
import { useMeta } from "../data/queries";
import { useText } from "../i18n";
import { Choice, Problem } from "../ui";
import { Search } from "./Search";
import { useStore } from "./store";

const fromAddress = () => workspaces.find((w) => w.id === location.hash.replace(/^#\/?/, "").split("/")[0])?.id ?? "map";

export function useWorkspace(): [string, (id: string) => void] {
  const [id, setId] = useState(fromAddress);
  useEffect(() => {
    const changed = () => setId(fromAddress());
    addEventListener("hashchange", changed);
    return () => removeEventListener("hashchange", changed);
  }, []);
  return [
    id,
    (next) => {
      location.hash = `/${next}`;
    },
  ];
}

export function App() {
  const { t, language } = useText();
  const [current, open] = useWorkspace();
  const [menu, setMenu] = useState(false);
  const { set, connected } = useStore();
  const meta = useMeta();
  useLive();
  useEffect(() => {
    document.documentElement.lang = language;
  }, [language]);
  const shown = useWorkspaces();
  const active = workspaces.find((w) => w.id === current) ?? workspaces[0];
  const Page = active?.Page;
  const title = active ? t(active.title) : "";
  useEffect(() => {
    document.title = `${title} – God's Eye Atlas`;
  }, [title]);

  const link = (w: (typeof workspaces)[number]) => (
    <a key={w.id} href={`#/${w.id}`} aria-current={w.id === current ? "page" : undefined} onClick={() => setMenu(false)}>
      <w.Icon size={17} aria-hidden="true" />
      <span>{t(w.title)}</span>
    </a>
  );
  return (
    <div className="app">
      <header className="top">
        <a className="brand" href="#/map" aria-label="God's Eye Atlas">
          <img src="./logo.svg" alt="" width="22" height="22" />
          <span>God's Eye Atlas</span>
        </a>
        <nav className="tabs" aria-label={t("menu")}>
          {shown.map(link)}
        </nav>
        <Search onChosen={() => current !== "map" && open("map")} />
        <div className="status" role="status">
          {meta.data?.offline ? (
            <span className="state idle" title={t("offlineHelp")}>
              <WifiOff size={13} aria-hidden="true" /> {t("offline")}
            </span>
          ) : (
            meta.data &&
            !meta.data.generated_at &&
            !connected && (
              <span className="state bad" title={t("disconnectedHelp")}>
                {t("disconnected")}
              </span>
            )
          )}
        </div>
        <Choice
          label={t("language")}
          value={language}
          onChange={(l) => set({ language: l })}
          options={[
            { value: "en", label: "EN" },
            { value: "de", label: "DE" },
          ]}
        />
      </header>
      <main className="work">
        <Guard key={current}>
          <Suspense fallback={<div className="map-wait">{t("loading")} …</div>}>{Page && <Page />}</Suspense>
        </Guard>
      </main>
      <nav className="bottom-bar" aria-label={t("menu")}>
        {shown.slice(0, 4).map(link)}
        {shown.length > 4 && (
          <button type="button" aria-expanded={menu} onClick={() => setMenu(!menu)}>
            <Ellipsis size={17} aria-hidden="true" />
            <span>{t("nav.more")}</span>
          </button>
        )}
        {menu && <div className="more">{shown.slice(4).map(link)}</div>}
      </nav>
    </div>
  );
}

/** Keeps an error in one workspace from taking the others with it. */
class Guard extends Component<{ children: ReactNode }, { error?: Error }> {
  override state: { error?: Error } = {};
  static getDerivedStateFromError(error: Error) {
    return { error };
  }
  override render() {
    if (!this.state.error) return this.props.children;
    return <Problem error={this.state.error} retry={() => this.setState({ error: undefined })} />;
  }
}
