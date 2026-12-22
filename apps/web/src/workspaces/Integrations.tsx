import { Check, CircleOff, FileUp, Library, Pencil, Plus, ScanEye, Trash2 } from "lucide-react";
import { useRef, useState } from "react";
import type { IntegrationPreview, IntegrationState, IntegrationView } from "../data/schema";
import { integrations, useChange, useIntegrations, useMay } from "../data/work";
import { useText } from "../i18n";
import { readable } from "../panels/words";
import { Button, Dialog, Empty, Facts, Field, Problem, Scroller } from "../ui";
import { CatalogDialog } from "./Catalog";
import { suggest } from "./suggest";
import { FILE_SOURCE, WEB_SOURCE } from "./templates";

type Manifest = {
  id: string;
  name: string;
  provider: string;
  format: string;
  request?: { url: string; interval_secs: number } | null;
  policy?: Record<string, unknown>;
  aggregate?: { group_by: string; min_group_size: number } | null;
  license?: { name: string; attribution: string };
};

const TONE: Record<IntegrationState, string> = { active: "good", draft: "idle", needs_review: "serious", disabled: "idle" };

export function IntegrationsWorkspace() {
  const { t } = useText();
  const list = useIntegrations();
  const admin = useMay("Administer");
  const [editing, setEditing] = useState<string>();
  const [catalog, setCatalog] = useState(false);
  if (!admin) return <Empty title={t("integrations.noRight")} />;
  return (
    <div className="page">
      <header className="page-head">
        <div>
          <h1>{t("nav.integrations")}</h1>
          <p className="quiet">{t("integrations.intro")}</p>
        </div>
        <div className="buttons">
          <Button look="main" icon={<Plus size={15} />} onClick={() => setEditing(JSON.stringify(WEB_SOURCE, null, 2))}>
            {t("integrations.web")}
          </Button>
          <Button icon={<FileUp size={15} />} onClick={() => setEditing(JSON.stringify(FILE_SOURCE, null, 2))}>
            {t("integrations.file")}
          </Button>
          <Button icon={<Library size={15} />} onClick={() => setCatalog(true)}>
            {t("integrations.catalog")}
          </Button>
        </div>
      </header>
      {list.error && <Problem error={list.error} retry={() => list.refetch()} />}
      {list.data?.length === 0 && <Empty title={t("integrations.none")}>{t("integrations.noneHelp")}</Empty>}
      <ul className="sources">
        {list.data?.map((i) => (
          <Integration key={i.id} view={i} onEdit={() => setEditing(JSON.stringify(i.manifest, null, 2))} />
        ))}
      </ul>
      {catalog && (
        <CatalogDialog
          onClose={() => setCatalog(false)}
          onChoose={(m) => {
            setCatalog(false);
            setEditing(m);
          }}
        />
      )}
      {editing !== undefined && <Editor start={editing} onClose={() => setEditing(undefined)} />}
    </div>
  );
}

/** Files that were described and wait for the approval of their description. */
const waiting = new Map<string, File>();

const FILES = ".json,.geojson,.csv,.txt";

const CHANGED = ["integrations", "sources", "layers", "layer"];

function Integration({ view: i, onEdit }: { view: IntegrationView; onEdit: () => void }) {
  const { t } = useText();
  const m = i.manifest as Manifest;
  const [review, setReview] = useState(false);
  const file = useRef<HTMLInputElement>(null);
  const disable = useChange(() => integrations.disable(i.id), ...CHANGED);
  const remove = useChange(() => integrations.remove(i.id), ...CHANGED);
  const upload = useChange((f: File) => integrations.upload(i.id, f), ...CHANGED);
  const failed = disable.error ?? remove.error ?? upload.error;
  return (
    <li>
      <div className="source-row integration">
        <div className="source-name">
          <span>
            <b>{m.name}</b>
            <small>
              {m.provider} · {m.request ? new URL(m.request.url).hostname : t("integrations.fromFile")}
            </small>
          </span>
        </div>
        <span className={`state ${TONE[i.state]}`}>{t(`integration.${i.state}`)}</span>
        <div className="buttons">
          {i.state !== "active" && !i.problem && (
            <Button look="main" icon={<ScanEye size={14} />} onClick={() => setReview(true)}>
              {t("integrations.review")}
            </Button>
          )}
          {i.state === "active" && i.accepts_files && (
            <>
              <Button icon={<FileUp size={14} />} disabled={upload.isPending} onClick={() => file.current?.click()}>
                {t("integrations.upload")}
              </Button>
              <input
                ref={file}
                type="file"
                hidden
                aria-label={t("integrations.upload")}
                accept={FILES}
                onChange={(e) => {
                  const f = e.target.files?.[0];
                  if (f) upload.mutate(f);
                  e.target.value = "";
                }}
              />
            </>
          )}
          <Button look="quiet" icon={<Pencil size={14} />} onClick={onEdit}>
            {t("integrations.edit")}
          </Button>
          {i.state === "active" && (
            <Button look="quiet" icon={<CircleOff size={14} />} onClick={() => disable.mutate()}>
              {t("integrations.disable")}
            </Button>
          )}
          <Button
            look="danger"
            icon={<Trash2 size={14} />}
            aria-label={t("integrations.delete", { name: m.name })}
            onClick={() => confirm(t("integrations.deleteAsk", { name: m.name })) && remove.mutate()}
          />
        </div>
      </div>
      {i.problem && <Problem error={t("integrations.unusable", { why: i.problem })} />}
      {upload.data && (
        <p className="quiet source-note" role="status">
          {t("integrations.imported", { n: upload.data.new + upload.data.revised, rejected: upload.data.rejected.length })}
        </p>
      )}
      {failed && <Problem error={failed} />}
      {review && (
        <Review
          view={i}
          onClose={() => setReview(false)}
          onApproved={() => {
            const f = waiting.get(i.id);
            if (f) upload.mutate(f);
            waiting.delete(i.id);
          }}
        />
      )}
    </li>
  );
}

/** What approving means, in words, before anything is fetched or stored. */
function Review({ view: i, onClose, onApproved }: { view: IntegrationView; onClose: () => void; onApproved: () => void }) {
  const { t, number } = useText();
  const m = i.manifest as Manifest;
  const approve = useChange(() => integrations.approve(i.id, i.digest), ...CHANGED);
  const p = (m.policy ?? {}) as Record<string, unknown>;
  const may = (key: string) => t(p[key] ? "yes" : "no");
  return (
    <Dialog title={t("integrations.reviewTitle", { name: m.name })} onClose={onClose}>
      <p>{t(i.state === "needs_review" ? "integrations.changedHelp" : "integrations.reviewHelp")}</p>
      <Facts
        rows={[
          [t("integrations.fetches"), m.request ? m.request.url : t("integrations.fromFile")],
          [t("sources.interval"), m.request && t("mission.minutes", { n: number(m.request.interval_secs / 60, 0) })],
          [t("record.license"), m.license && `${m.license.name} (${m.license.attribution})`],
          [
            t("integrations.aggregate"),
            m.aggregate && t("integrations.aggregateBy", { field: m.aggregate.group_by, n: m.aggregate.min_group_size }),
          ],
          [t("integrations.file"), waiting.get(i.id)?.name],
          [t("policy.export"), may("export")],
          [t("policy.aiLocal"), may("ai_local")],
          [t("policy.aiExternal"), may("ai_external")],
          [t("policy.publicWeb"), may("public_web")],
          [t("policy.keep"), p.retention_days ? t("mission.days", { n: Number(p.retention_days) }) : t("policy.forever")],
        ]}
      />
      {approve.error && <Problem error={approve.error} />}
      <div className="form">
        <footer>
          <Button onClick={onClose}>{t("cancel")}</Button>
          <Button
            look="main"
            icon={<Check size={14} />}
            disabled={approve.isPending}
            onClick={() =>
              approve.mutate(undefined, {
                onSuccess: () => {
                  onApproved();
                  onClose();
                },
              })
            }
          >
            {t("integrations.approve")}
          </Button>
        </footer>
      </div>
    </Dialog>
  );
}

function Editor({ start, onClose }: { start: string; onClose: () => void }) {
  const { t } = useText();
  const [code, setCode] = useState(start);
  const [sample, setSample] = useState("");
  const [broken, setBroken] = useState<string>();
  const [file, setFile] = useState<File>();
  const choose = useRef<HTMLInputElement>(null);
  const forFiles = !start.includes('"request"');
  const preview = useChange(({ m, from }: { m: unknown; from: string }) => integrations.preview(m, from || undefined));
  const save = useChange((m: unknown) => integrations.save(m), ...CHANGED);
  const read = (use: (m: unknown) => void) => {
    setBroken(undefined);
    try {
      use(JSON.parse(code));
    } catch (e) {
      setBroken(e instanceof Error ? e.message : String(e));
    }
  };
  const describe = async (f: File) => {
    setBroken(undefined);
    try {
      const found = suggest(f.name, await f.text());
      setFile(f);
      setCode(JSON.stringify(found.manifest, null, 2));
      setSample(found.sample);
      preview.mutate({ m: found.manifest, from: found.sample });
    } catch (e) {
      setBroken(e instanceof Error ? e.message : String(e));
    }
  };
  return (
    <Dialog wide title={t("integrations.editTitle")} onClose={onClose}>
      {forFiles && (
        <div className="buttons">
          <Button look="main" icon={<FileUp size={14} />} onClick={() => choose.current?.click()}>
            {t("integrations.choose")}
          </Button>
          <span className="quiet">{file?.name ?? t("integrations.chooseHelp")}</span>
          <input
            ref={choose}
            type="file"
            hidden
            aria-label={t("integrations.choose")}
            accept={FILES}
            onChange={(e) => {
              const f = e.target.files?.[0];
              if (f) describe(f);
              e.target.value = "";
            }}
          />
        </div>
      )}
      <p className="quiet">{t("integrations.editHelp")}</p>
      <form
        className="form"
        onSubmit={(e) => {
          e.preventDefault();
          read((m) =>
            save.mutate(m, {
              onSuccess: () => {
                if (file) waiting.set((m as Manifest).id, file);
                onClose();
              },
            }),
          );
        }}
      >
        <Field label={t("integrations.manifest")}>
          {(id) => (
            <textarea
              id={id}
              className="code"
              spellCheck={false}
              rows={forFiles ? 12 : 18}
              value={code}
              onChange={(e) => setCode(e.target.value)}
            />
          )}
        </Field>
        <details>
          <summary>{t("integrations.sample")}</summary>
          <Field label={t("integrations.sampleLabel")} help={t("integrations.sampleHelp")}>
            {(id, help) => (
              <textarea
                id={id}
                aria-describedby={help}
                className="code"
                spellCheck={false}
                rows={6}
                value={sample}
                onChange={(e) => setSample(e.target.value)}
              />
            )}
          </Field>
        </details>
        {(broken ?? preview.error ?? save.error) && <Problem error={broken ?? preview.error ?? save.error} />}
        {preview.data && <Preview data={preview.data} />}
        <footer>
          <Button onClick={onClose}>{t("cancel")}</Button>
          <Button
            icon={<ScanEye size={14} />}
            disabled={preview.isPending}
            onClick={() => read((m) => preview.mutate({ m, from: sample }))}
          >
            {t("integrations.preview")}
          </Button>
          <Button look="main" type="submit" disabled={save.isPending}>
            {t("integrations.saveDraft")}
          </Button>
        </footer>
      </form>
    </Dialog>
  );
}

function Preview({ data }: { data: IntegrationPreview }) {
  const { t, full, name } = useText();
  return (
    <section className="stack" role="status">
      <h3>{t("integrations.previewTitle", { n: data.total, rejected: data.rejected.length })}</h3>
      {data.problem && <Problem error={data.problem} />}
      {data.sample.length > 0 && (
        <Scroller label={t("integrations.preview")}>
          <table>
            <thead>
              <tr>
                <th>{t("board.title")}</th>
                <th>{t("record.time")}</th>
                <th>{t("integrations.kind")}</th>
                <th className="number">{t("record.values")}</th>
              </tr>
            </thead>
            <tbody>
              {data.sample.map((r) => (
                <tr key={r.id}>
                  <td>{r.title}</td>
                  <td>{full(r.event_time)}</td>
                  <td>{name("kind", r.kind, readable(r.kind))}</td>
                  <td className="number">{r.value != null ? `${r.value} ${r.unit ?? ""}` : "–"}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </Scroller>
      )}
      {data.rejected.length > 0 && (
        <ul className="notes">
          {data.rejected.slice(0, 5).map((r) => (
            <li key={r}>{r}</li>
          ))}
        </ul>
      )}
    </section>
  );
}
