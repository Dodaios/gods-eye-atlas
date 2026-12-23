import { useQuery } from "@tanstack/react-query";
import { Copy, KeyRound, Plus, RotateCcw, Trash2 } from "lucide-react";
import { type ReactNode, useState } from "react";
import { useStore } from "../app/store";
import { useSubPath } from "../app/work";
import { useSources } from "../data/queries";
import type { AiSettings, AiView, NewApiKey, ProviderSettings, ProviderStatus, Role, Scope } from "../data/schema";
import { access, ai, settings, useAi, useCaller, useChange, useLoad, useMay } from "../data/work";
import { useText } from "../i18n";
import { actor } from "../panels/words";
import { Ago, Button, Choice, Dialog, Facts, Field, Problem, Scroller, Switch } from "../ui";
import { usableModels } from "./Agents";
import { SecretDialog } from "./SecretDialog";

export function SettingsWorkspace() {
  const { t } = useText();
  const admin = useMay("Administer");
  const caller = useCaller().data;
  const [chosen, open] = useSubPath("settings");
  const sections = [
    { id: "general", show: true, Page: General },
    { id: "ai", show: admin, Page: Models },
    { id: "keys", show: admin, Page: Keys },
    { id: "users", show: admin && caller?.mode === "self_hosted", Page: Users },
    { id: "developer", show: true, Page: Developer },
  ].filter((s) => s.show);
  const section = sections.find((s) => s.id === chosen) ?? sections[0];
  return (
    <div className="page">
      <header className="page-head">
        <h1>{t("nav.settings")}</h1>
        <Choice
          label={t("nav.settings")}
          value={section?.id ?? "general"}
          onChange={open}
          options={sections.map((s) => ({ value: s.id, label: t(`settings.${s.id}` as "settings.ai") }))}
        />
      </header>
      <div className="stack narrow">{section && <section.Page />}</div>
    </div>
  );
}

function Setting({ title, help, children }: { title: string; help?: string; children: ReactNode }) {
  return (
    <section className="setting">
      <div>
        <h2>{title}</h2>
        {help && <p className="quiet">{help}</p>}
      </div>
      <div>{children}</div>
    </section>
  );
}

/** How far missions step back for everything else on the computer. */
function Background() {
  const { t, bytes, number } = useText();
  const load = useLoad();
  const save = useChange(settings.load, "load");
  const [memory, setMemory] = useState<string>();
  const [cpu, setCpu] = useState<string>();
  const l = load.data;
  if (!l) return null;
  return (
    <Setting title={t("settings.load")} help={t("settings.loadHelp")}>
      <form
        className="form"
        onSubmit={(e) => {
          e.preventDefault();
          save.mutate({
            min_free_memory_mb: Number(memory ?? l.limits.min_free_memory_mb),
            max_cpu_percent: Number(cpu ?? l.limits.max_cpu_percent),
          });
        }}
      >
        <Field label={t("settings.minMemory")}>
          {(id) => (
            <input
              id={id}
              type="number"
              min={0}
              step={1}
              required
              value={memory ?? l.limits.min_free_memory_mb}
              onChange={(e) => setMemory(e.target.value)}
            />
          )}
        </Field>
        <Field label={t("settings.maxCpu")}>
          {(id) => (
            <input
              id={id}
              type="number"
              min={10}
              max={100}
              required
              value={cpu ?? l.limits.max_cpu_percent}
              onChange={(e) => setCpu(e.target.value)}
            />
          )}
        </Field>
        {l.now && (
          <p className="quiet">
            {t("settings.loadNow")}:{" "}
            {t("settings.loadValue", {
              free: bytes(l.now.free_memory_mb * 1e6),
              total: bytes(l.now.total_memory_mb * 1e6),
              cpu: `${number(l.now.cpu_percent, 0)} %`,
            })}
          </p>
        )}
        {save.error && <Problem error={save.error} />}
        <footer>
          <Button type="submit" disabled={save.isPending || (memory === undefined && cpu === undefined)}>
            {t("save")}
          </Button>
        </footer>
      </form>
    </Setting>
  );
}

function General() {
  const { t, bytes, full, name, number } = useText();
  const { language, set } = useStore();
  const admin = useMay("Administer");
  const caller = useCaller().data;
  const s = useQuery({ queryKey: ["settings"], queryFn: settings.get, enabled: admin });
  const offline = useChange(settings.offline, "settings", "meta", "sources", "ai");
  const maps = useChange(settings.map, "settings", "meta");
  const research = useChange(settings.research, "settings");
  const backup = useChange(settings.backup);
  const signOut = useChange(access.signOut, "meta");
  const [base, setBase] = useState<string>();
  const storage = s.data?.storage as { bytes?: number; knowledge_since?: string; records?: Record<string, number> } | undefined;
  const total = Object.values(storage?.records ?? {}).reduce((a, b) => a + b, 0);
  const problem = s.error ?? offline.error ?? research.error ?? backup.error;
  return (
    <>
      <Setting title={t("language")}>
        <Choice
          label={t("language")}
          value={language}
          onChange={(l) => set({ language: l })}
          options={[
            { value: "en", label: "English" },
            { value: "de", label: "Deutsch" },
          ]}
        />
      </Setting>
      {caller?.mode === "self_hosted" && caller.caller && (
        <Setting title={t("settings.account")} help={t("settings.signedIn", { name: actor(caller.caller.name, name) })}>
          <Button onClick={() => signOut.mutate(undefined)}>{t("signin.out")}</Button>
        </Setting>
      )}
      {problem && <Problem error={problem} />}
      {admin && s.data && (
        <>
          <Setting
            title={t("settings.offline")}
            help={t(s.data.offline_forced ? "settings.offlineForced" : "settings.offlineHelp")}
          >
            <Switch
              on={s.data.offline}
              disabled={s.data.offline_forced || offline.isPending}
              label={t("settings.offline")}
              onChange={(on) => offline.mutate(on)}
            />
          </Setting>
          <Background />
          <Setting title={t("settings.maps")} help={t("settings.mapsHelp")}>
            <Switch
              on={s.data.map.details ?? true}
              disabled={maps.isPending}
              label={t("settings.maps")}
              onChange={(on) => maps.mutate(on)}
            />
            {maps.error && <Problem error={maps.error} />}
          </Setting>
          <Setting title={t("settings.research")} help={t("settings.researchHelp")}>
            <div className="stack">
              <Switch
                on={s.data.research.enabled ?? false}
                label={t("settings.research")}
                onChange={(enabled) => research.mutate({ ...s.data?.research, enabled })}
              />
              <form
                className="inline-form"
                onSubmit={(e) => {
                  e.preventDefault();
                  research.mutate({ ...s.data?.research, base_url: base });
                }}
              >
                <input
                  type="url"
                  aria-label={t("settings.researchAddress")}
                  value={base ?? s.data.research.base_url ?? ""}
                  onChange={(e) => setBase(e.target.value)}
                />
                <Button type="submit" disabled={!base || base === s.data.research.base_url}>
                  {t("save")}
                </Button>
              </form>
            </div>
          </Setting>
          <Setting title={t("settings.storage")} help={s.data.data_dir}>
            <div className="stack">
              <Facts
                rows={[
                  [t("settings.size"), storage?.bytes && bytes(storage.bytes)],
                  [t("settings.records"), number(total, 0)],
                  [t("settings.since"), storage?.knowledge_since && full(storage.knowledge_since)],
                ]}
              />
              <Button disabled={backup.isPending} onClick={() => backup.mutate(undefined)}>
                {t(backup.isPending ? "settings.backingUp" : "settings.backup")}
              </Button>
              {backup.data && (
                <p role="status">
                  {t("settings.backupDone")} <code>{backup.data.path}</code>
                </p>
              )}
            </div>
          </Setting>
        </>
      )}
      <Setting title={t("settings.about")} help={t("settings.aboutHelp")}>
        <div className="stack">
          <Facts rows={[[t("settings.version"), caller?.version]]} />
          <a href="./third-party-licences.txt" download="third-party-licences.txt">
            {t("about.licences")}
          </a>
        </div>
      </Setting>
    </>
  );
}

/** The part of the view that is stored, without what was found out about each provider. */
const settingsOf = (v: AiView): Required<AiSettings> => ({
  allow_external: v.allow_external,
  allow_billable: v.allow_billable,
  default_model: v.default_model ?? null,
  providers: v.providers.map(({ id, name, kind, base_url, secret, operator_controlled, free_of_charge }) => ({
    id,
    name,
    kind,
    base_url,
    secret,
    operator_controlled,
    free_of_charge,
  })),
});

function Models() {
  const { t } = useText();
  const view = useAi();
  const save = useChange(ai.set, "ai");
  const [adding, setAdding] = useState(false);
  if (view.error) return <Problem error={view.error} retry={() => view.refetch()} />;
  if (!view.data) return <p className="quiet">{t("loading")} …</p>;
  const v = view.data;
  const change = (patch: Partial<AiSettings>) => save.mutate({ ...settingsOf(v), ...patch });
  const models = usableModels(v);
  return (
    <>
      <p className="quiet">{t("ai.intro")}</p>
      {save.error && <Problem error={save.error} />}
      <Setting title={t("ai.default")} help={t("ai.defaultHelp")}>
        <select
          aria-label={t("ai.default")}
          value={v.default_model ?? ""}
          onChange={(e) => change({ default_model: e.target.value || null })}
        >
          <option value="">{t("ai.noDefault")}</option>
          {v.default_model && !models.some((m) => m.id === v.default_model) && (
            <option value={v.default_model}>{v.default_model}</option>
          )}
          {models.map((m) => (
            <option key={m.id} value={m.id}>
              {m.label}
            </option>
          ))}
        </select>
      </Setting>
      <Setting title={t("ai.external")} help={t("ai.externalHelp")}>
        <Switch
          on={v.allow_external}
          label={t("ai.external")}
          onChange={(on) => change({ allow_external: on, ...(on ? {} : { allow_billable: false }) })}
        />
      </Setting>
      <Setting title={t("ai.billable")} help={t("ai.billableHelp")}>
        <Switch
          on={v.allow_billable}
          disabled={!v.allow_external}
          label={t("ai.billable")}
          onChange={(on) => change({ allow_billable: on })}
        />
      </Setting>
      <h2>{t("ai.providers")}</h2>
      <ul className="sources">
        {v.providers.map((p) => (
          <Provider
            key={p.id}
            provider={p}
            onRemove={() => change({ providers: settingsOf(v).providers.filter((x) => x.id !== p.id) })}
          />
        ))}
      </ul>
      <div className="buttons">
        <Button icon={<Plus size={14} />} onClick={() => setAdding(true)}>
          {t("ai.add")}
        </Button>
        <Button icon={<RotateCcw size={14} />} disabled={view.isFetching} onClick={() => view.refetch()}>
          {t("ai.check")}
        </Button>
      </div>
      {adding && (
        <NewProvider
          taken={v.providers.map((p) => p.id)}
          onClose={() => setAdding(false)}
          onDone={(p) => {
            change({ providers: [...settingsOf(v).providers, p] });
            setAdding(false);
          }}
        />
      )}
    </>
  );
}

function Provider({ provider: p, onRemove }: { provider: ProviderStatus; onRemove: () => void }) {
  const { t, bytes } = useText();
  const [asking, setAsking] = useState(false);
  const credential = useChange((v: string | null) => ai.credential(p.id, v), "ai");
  return (
    <li>
      <div className="source-row integration">
        <div className="source-name">
          <span>
            <b>{p.name}</b>
            <small>{p.base_url}</small>
          </span>
        </div>
        <span className={`state ${p.available ? "good" : "idle"}`}>{t(p.available ? "ai.ready" : "ai.notReady")}</span>
        <div className="buttons">
          {p.credential_present != null && (
            <Button icon={<KeyRound size={14} />} onClick={() => setAsking(true)}>
              {t(p.credential_present ? "secret.change" : "secret.store")}
            </Button>
          )}
          <Button look="danger" icon={<Trash2 size={14} />} aria-label={t("ai.remove", { name: p.name })} onClick={onRemove} />
        </div>
      </div>
      <p className="quiet source-note">
        {t(p.processing === "external" ? "ai.isExternal" : "ai.isLocal")} · {t(p.billable ? "ai.costs" : "ai.free")}
      </p>
      {p.problem && <p className="source-note">{p.problem}</p>}
      {p.models.length > 0 && (
        <ul className="notes source-note">
          {p.models.map((m) => (
            <li key={m.name}>
              {m.name}
              <small>
                {" "}
                {[
                  m.parameter_size,
                  m.quantization,
                  m.size_bytes && bytes(m.size_bytes),
                  m.supports_tools === false && t("ai.noTools"),
                ]
                  .filter(Boolean)
                  .join(" · ")}
              </small>
            </li>
          ))}
        </ul>
      )}
      {asking && (
        <SecretDialog
          name={p.name}
          present={Boolean(p.credential_present)}
          error={credential.error}
          onClose={() => setAsking(false)}
          onDone={(v) => credential.mutate(v, { onSuccess: () => setAsking(false) })}
        />
      )}
    </li>
  );
}

function NewProvider({
  taken,
  onDone,
  onClose,
}: {
  taken: string[];
  onDone: (p: ProviderSettings) => void;
  onClose: () => void;
}) {
  const { t } = useText();
  const [kind, setKind] = useState<ProviderStatus["kind"]>("openai_compatible");
  const [name, setName] = useState("");
  const [address, setAddress] = useState("");
  const [needsKey, setNeedsKey] = useState(true);
  const [own, setOwn] = useState(false);
  const [free, setFree] = useState(false);
  const id = name
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-|-$/g, "");
  return (
    <Dialog title={t("ai.add")} onClose={onClose}>
      <form
        className="form"
        onSubmit={(e) => {
          e.preventDefault();
          onDone({
            id,
            name: name.trim(),
            kind,
            base_url: address.trim(),
            secret: needsKey ? `ai-${id}` : null,
            operator_controlled: own,
            free_of_charge: free,
          });
        }}
      >
        <Field label={t("name")}>
          {(i) => <input id={i} required maxLength={60} value={name} onChange={(e) => setName(e.target.value)} />}
        </Field>
        <Field label={t("ai.kind")}>
          {(i) => (
            <select id={i} value={kind} onChange={(e) => setKind(e.target.value as ProviderStatus["kind"])}>
              <option value="openai_compatible">{t("ai.openai")}</option>
              <option value="ollama">Ollama</option>
              <option value="anthropic">Anthropic</option>
            </select>
          )}
        </Field>
        <Field label={t("ai.address")} help={t("ai.addressHelp")}>
          {(i, help) => (
            <input
              id={i}
              aria-describedby={help}
              type="url"
              required
              placeholder="https://"
              value={address}
              onChange={(e) => setAddress(e.target.value)}
            />
          )}
        </Field>
        <label className="check">
          <input type="checkbox" checked={needsKey} onChange={(e) => setNeedsKey(e.target.checked)} />
          <span>{t("ai.needsKey")}</span>
        </label>
        <label className="check">
          <input type="checkbox" checked={own} onChange={(e) => setOwn(e.target.checked)} />
          <span>
            {t("ai.own")}
            <small>{t("ai.ownHelp")}</small>
          </span>
        </label>
        <label className="check">
          <input type="checkbox" checked={free} onChange={(e) => setFree(e.target.checked)} />
          <span>{t("ai.isFree")}</span>
        </label>
        <footer>
          <Button onClick={onClose}>{t("cancel")}</Button>
          <Button look="main" type="submit" disabled={!id || taken.includes(id)}>
            {t("save")}
          </Button>
        </footer>
      </form>
    </Dialog>
  );
}

const SCOPES: Scope[] = [
  "data:read",
  "tools:call",
  "export",
  "boards:read",
  "boards:write",
  "missions:read",
  "missions:write",
  "ai:use",
  "admin",
];

function Keys() {
  const { t, full } = useText();
  const list = useQuery({ queryKey: ["keys"], queryFn: access.keys });
  const sources = useSources().data;
  const nameOf = (id: string) => sources?.find((s) => s.id === id)?.name ?? id;
  const [creating, setCreating] = useState(false);
  const [issued, setIssued] = useState<string>();
  const [log, setLog] = useState<string>();
  const rotate = useChange(access.rotateKey, "keys");
  const revoke = useChange(access.revokeKey, "keys");
  const problem = list.error ?? rotate.error ?? revoke.error;
  return (
    <>
      <p className="quiet">{t("keys.intro")}</p>
      <div className="buttons">
        <Button look="main" icon={<Plus size={14} />} onClick={() => setCreating(true)}>
          {t("keys.new")}
        </Button>
      </div>
      {problem && <Problem error={problem} />}
      <ul className="sources">
        {list.data?.map((k) => {
          const over = k.revoked_at ?? (k.expires_at && Date.parse(k.expires_at) < Date.now() ? k.expires_at : undefined);
          return (
            <li key={k.id}>
              <div className="source-row integration">
                <div className="source-name">
                  <span>
                    <b>{k.name}</b>
                    <small>
                      <code>{k.prefix}…</code> · {k.scopes.map((x) => t(`scope.${x}`)).join(", ")}
                    </small>
                  </span>
                </div>
                <span className={`state ${over ? "idle" : "good"}`}>
                  {t(k.revoked_at ? "keys.revoked" : over ? "keys.expired" : "keys.valid")}
                </span>
                <div className="buttons">
                  <Button
                    look="quiet"
                    onClick={() => {
                      setLog(log === k.id ? undefined : k.id);
                      list.refetch();
                    }}
                  >
                    {t("keys.log")}
                  </Button>
                  {!over && (
                    <>
                      <Button
                        look="quiet"
                        icon={<RotateCcw size={14} />}
                        onClick={() => rotate.mutate(k.id, { onSuccess: (i) => setIssued(i.secret) })}
                      >
                        {t("keys.rotate")}
                      </Button>
                      <Button look="danger" onClick={() => confirm(t("keys.revokeAsk", { name: k.name })) && revoke.mutate(k.id)}>
                        {t("keys.revoke")}
                      </Button>
                    </>
                  )}
                </div>
              </div>
              <p className="quiet source-note">
                {t("keys.sources", { names: k.source_ids.map(nameOf).join(", ") || t("keys.noSources") })} ·{" "}
                {t("keys.rate", { n: k.requests_per_minute })}
                {k.expires_at && ` · ${t("keys.until", { time: full(k.expires_at) })}`} · {t("keys.used")}{" "}
                {k.last_used_at ? <Ago at={k.last_used_at} /> : t("keys.never")}
              </p>
              {log === k.id && <Requests id={k.id} />}
            </li>
          );
        })}
      </ul>
      {creating && (
        <NewKey
          onClose={() => setCreating(false)}
          onDone={(secret) => {
            setCreating(false);
            setIssued(secret);
          }}
        />
      )}
      {issued && (
        <Dialog title={t("keys.issued")} onClose={() => setIssued(undefined)}>
          <p>{t("keys.issuedHelp")}</p>
          <Copyable text={issued} />
        </Dialog>
      )}
    </>
  );
}

function Copyable({ text, lines }: { text: string; lines?: boolean }) {
  const { t } = useText();
  const [copied, setCopied] = useState(false);
  return (
    <div className="copyable">
      {lines ? <pre>{text}</pre> : <code>{text}</code>}
      <Button icon={<Copy size={14} />} onClick={() => navigator.clipboard.writeText(text).then(() => setCopied(true))}>
        {t(copied ? "point.copied" : "copy")}
      </Button>
    </div>
  );
}

function Requests({ id }: { id: string }) {
  const { t, full } = useText();
  const log = useQuery({ queryKey: ["key-requests", id], queryFn: () => access.requests(id) });
  if (!log.data?.length) return <p className="quiet source-note">{t("keys.noRequests")}</p>;
  return (
    <Scroller label={t("keys.log")} className="short">
      <table>
        <tbody>
          {log.data.map((r) => (
            <tr key={r.request_id}>
              <td>{full(r.at)}</td>
              <td>
                <code>
                  {r.method} {r.path}
                </code>
              </td>
              <td className="number">{r.status}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </Scroller>
  );
}

function NewKey({ onDone, onClose }: { onDone: (secret: string) => void; onClose: () => void }) {
  const { t } = useText();
  const sources = useSources().data ?? [];
  const [key, setKey] = useState<NewApiKey>({
    name: "",
    scopes: ["data:read"],
    source_ids: [],
    requests_per_minute: 60,
    expires_in_days: 90,
  });
  const create = useChange(access.createKey, "keys");
  const readsNothing = key.scopes.includes("data:read") && !key.source_ids?.length;
  const toggle = <T extends string>(list: T[], item: T) =>
    list.includes(item) ? list.filter((x) => x !== item) : [...list, item];
  return (
    <Dialog title={t("keys.new")} onClose={onClose}>
      <form
        className="form"
        onSubmit={(e) => {
          e.preventDefault();
          create.mutate({ ...key, name: key.name.trim() }, { onSuccess: (i) => onDone(i.secret) });
        }}
      >
        <Field label={t("name")} help={t("keys.nameHelp")}>
          {(id, help) => (
            <input
              id={id}
              aria-describedby={help}
              required
              maxLength={80}
              value={key.name}
              onChange={(e) => setKey({ ...key, name: e.target.value })}
            />
          )}
        </Field>
        <fieldset className="checks">
          <legend>{t("keys.scopes")}</legend>
          {SCOPES.map((s) => (
            <label key={s}>
              <input
                type="checkbox"
                checked={key.scopes.includes(s)}
                onChange={() => setKey({ ...key, scopes: toggle(key.scopes, s) })}
              />
              {t(`scope.${s}`)}
            </label>
          ))}
        </fieldset>
        <fieldset className="checks">
          <legend>{t("keys.mayRead")}</legend>
          {sources.map((s) => (
            <label key={s.id}>
              <input
                type="checkbox"
                checked={key.source_ids?.includes(s.id) ?? false}
                onChange={() => setKey({ ...key, source_ids: toggle(key.source_ids ?? [], s.id) })}
              />
              {s.name}
            </label>
          ))}
        </fieldset>
        <div className="two">
          <Field label={t("keys.perMinute")}>
            {(id) => (
              <input
                id={id}
                type="number"
                min={1}
                max={6000}
                value={key.requests_per_minute}
                onChange={(e) => setKey({ ...key, requests_per_minute: Number(e.target.value) })}
              />
            )}
          </Field>
          <Field label={t("keys.expires")}>
            {(id) => (
              <select
                id={id}
                value={key.expires_in_days ?? ""}
                onChange={(e) => setKey({ ...key, expires_in_days: e.target.value ? Number(e.target.value) : null })}
              >
                {[7, 30, 90, 365].map((n) => (
                  <option key={n} value={n}>
                    {t("keys.inDays", { n })}
                  </option>
                ))}
                <option value="">{t("keys.neverExpires")}</option>
              </select>
            )}
          </Field>
        </div>
        {readsNothing && <p className="quiet">{t("keys.needSource")}</p>}
        {create.error && <Problem error={create.error} />}
        <footer>
          <Button onClick={onClose}>{t("cancel")}</Button>
          <Button look="main" type="submit" disabled={!key.name.trim() || !key.scopes.length || readsNothing || create.isPending}>
            {t("keys.create")}
          </Button>
        </footer>
      </form>
    </Dialog>
  );
}

function Users() {
  const { t, full } = useText();
  const list = useQuery({ queryKey: ["users"], queryFn: access.users });
  const remove = useChange(access.removeUser, "users");
  const [asking, setAsking] = useState<"new" | { id: string; name: string }>();
  return (
    <>
      <p className="quiet">{t("users.intro")}</p>
      <div className="buttons">
        <Button look="main" icon={<Plus size={14} />} onClick={() => setAsking("new")}>
          {t("users.new")}
        </Button>
      </div>
      {(list.error ?? remove.error) && <Problem error={list.error ?? remove.error} />}
      <ul className="sources">
        {list.data?.map((u) => (
          <li key={u.id}>
            <div className="source-row integration">
              <div className="source-name">
                <span>
                  <b>{u.name}</b>
                  <small>{full(u.created_at)}</small>
                </span>
              </div>
              <span>{t(`role.${u.role}`)}</span>
              <div className="buttons">
                <Button look="quiet" onClick={() => setAsking(u)}>
                  {t("users.password")}
                </Button>
                <Button
                  look="danger"
                  icon={<Trash2 size={14} />}
                  aria-label={t("users.remove", { name: u.name })}
                  onClick={() => confirm(t("users.removeAsk", { name: u.name })) && remove.mutate(u.id)}
                />
              </div>
            </div>
          </li>
        ))}
      </ul>
      {asking && <UserDialog user={asking === "new" ? undefined : asking} onClose={() => setAsking(undefined)} />}
    </>
  );
}

function UserDialog({ user, onClose }: { user?: { id: string; name: string }; onClose: () => void }) {
  const { t } = useText();
  const [name, setName] = useState("");
  const [password, setPassword] = useState("");
  const [role, setRole] = useState<Role>("viewer");
  const save = useChange(async () => {
    if (user) await access.password(user.id, password);
    else await access.createUser({ name: name.trim(), password, role });
  }, "users");
  return (
    <Dialog title={user ? t("users.passwordFor", { name: user.name }) : t("users.new")} onClose={onClose}>
      <form
        className="form"
        onSubmit={(e) => {
          e.preventDefault();
          save.mutate(undefined, { onSuccess: onClose });
        }}
      >
        {!user && (
          <Field label={t("name")}>
            {(id) => (
              <input id={id} required maxLength={60} autoComplete="off" value={name} onChange={(e) => setName(e.target.value)} />
            )}
          </Field>
        )}
        <Field label={t("signin.password")} help={t("users.passwordHelp")}>
          {(id, help) => (
            <input
              id={id}
              aria-describedby={help}
              type="password"
              autoComplete="new-password"
              required
              minLength={12}
              value={password}
              onChange={(e) => setPassword(e.target.value)}
            />
          )}
        </Field>
        {!user && (
          <Field label={t("users.role")} help={t(`roleHelp.${role}`)}>
            {(id, help) => (
              <select id={id} aria-describedby={help} value={role} onChange={(e) => setRole(e.target.value as Role)}>
                {(["viewer", "analyst", "admin"] as Role[]).map((r) => (
                  <option key={r} value={r}>
                    {t(`role.${r}`)}
                  </option>
                ))}
              </select>
            )}
          </Field>
        )}
        {save.error && <Problem error={save.error} />}
        <footer>
          <Button onClick={onClose}>{t("cancel")}</Button>
          <Button look="main" type="submit" disabled={save.isPending}>
            {t("save")}
          </Button>
        </footer>
      </form>
    </Dialog>
  );
}

function Developer() {
  const { t } = useText();
  const origin = location.origin;
  return (
    <>
      <p className="quiet">{t("dev.intro")}</p>
      <Setting title={t("dev.api")} help={t("dev.apiHelp")}>
        <div className="stack">
          <a href="/api/v1/openapi.json" download="atlas-openapi.json">
            openapi.json
          </a>
          <Copyable
            lines
            text={`curl -H "Authorization: Bearer $ATLAS_KEY" \\\n  "${origin}/api/v1/records?kinds=earthquake&limit=5"`}
          />
        </div>
      </Setting>
      <Setting title={t("dev.mcp")} help={t("dev.mcpHelp")}>
        <Copyable lines text={JSON.stringify({ mcpServers: { "gods-eye-atlas": { command: "atlas-mcp" } } }, null, 2)} />
      </Setting>
      <Setting title={t("dev.claude")} help={t("dev.claudeHelp")}>
        <Copyable text="claude mcp add gods-eye-atlas -- atlas-mcp" />
      </Setting>
      <Setting title={t("dev.codex")}>
        <Copyable text="codex mcp add gods-eye-atlas -- atlas-mcp" />
      </Setting>
      <Setting title={t("dev.http")} help={t("dev.httpHelp")}>
        <Copyable text={`${origin}/mcp`} />
      </Setting>
    </>
  );
}
