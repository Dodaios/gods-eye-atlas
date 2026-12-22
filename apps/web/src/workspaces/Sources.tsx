import { ChevronRight, KeyRound, RefreshCw } from "lucide-react";
import { useState } from "react";
import { useSources } from "../data/queries";
import type { SourceView } from "../data/schema";
import { sources, useCaller, useChange, useMay } from "../data/work";
import { useText } from "../i18n";
import { readable } from "../panels/words";
import { Ago, Button, Facts, Outside, Problem, State, Switch } from "../ui";
import { ReviewDialog } from "./Review";
import { SecretDialog } from "./SecretDialog";

export function SourcesWorkspace() {
  const { t } = useText();
  const list = useSources();
  const offline = useCaller().data?.offline;
  const [open, setOpen] = useState<string>();
  const all = (list.data ?? []) as SourceView[];
  return (
    <div className="page">
      <header className="page-head">
        <div>
          <h1>{t("nav.sources")}</h1>
          <p className="quiet">{t("sources.intro")}</p>
        </div>
        <a className="button" href="#/integrations">
          {t("sources.add")}
        </a>
      </header>
      {offline && <p className="notice">{t("offlineHelp")}</p>}
      {list.error && <Problem error={list.error} retry={() => list.refetch()} />}
      <ul className="sources">
        {all.map((s) => (
          <Source key={s.id} source={s} open={open === s.id} onOpen={() => setOpen(open === s.id ? undefined : s.id)} />
        ))}
      </ul>
    </div>
  );
}

function Source({ source: s, open, onOpen }: { source: SourceView; open: boolean; onOpen: () => void }) {
  const text = useText();
  const { t, name, full, number } = text;
  const admin = useMay("Administer");
  const [asking, setAsking] = useState(false);
  const [reviewing, setReviewing] = useState(false);
  const turn = useChange((on: boolean) => sources.switch(s.id, on), "sources", "layers", "layer");
  const refresh = useChange(() => sources.refresh(s.id), "sources", "layers", "layer", "grids", "series");
  const credential = useChange((v: string | null) => sources.credential(s.id, v), "sources");
  const st = s.status;
  const every = (seconds: number) =>
    seconds < 3600 ? t("mission.minutes", { n: number(seconds / 60, 0) }) : t("mission.hours", { n: number(seconds / 3600, 1) });
  const p = s.policy;
  return (
    <li className={open ? "open" : ""}>
      <div className="source-row">
        <button type="button" className="source-name" aria-expanded={open} onClick={onOpen}>
          <ChevronRight size={15} className="chevron" aria-hidden="true" />
          <span>
            <b>{s.name}</b>
            <small>{s.provider}</small>
          </span>
        </button>
        <State state={st.state} />
        <small className="source-age">
          {st.data_timestamp ? (
            <>
              {t("sources.dataFrom")} <Ago at={st.data_timestamp} />
            </>
          ) : (
            t("sources.noData")
          )}
        </small>
        <small className="number">{st.record_count > 0 && t("note.count", { n: number(st.record_count, 0) })}</small>
        {admin && (
          <Button
            look="quiet"
            icon={<RefreshCw size={15} className={refresh.isPending ? "spin" : ""} />}
            aria-label={t("sources.refresh", { name: s.name })}
            title={t("sources.refreshNow")}
            // Such a source is asked about the place somebody looks at, and not as a whole.
            disabled={!st.enabled || refresh.isPending || Boolean(s.on_demand)}
            onClick={() => refresh.mutate()}
          />
        )}
        <Switch
          on={st.enabled}
          disabled={!admin || turn.isPending}
          label={s.name}
          onChange={(on) => (on && s.lifecycle === "REQUIRES_REVIEW" ? setReviewing(true) : turn.mutate(on))}
        />
        {reviewing && <ReviewDialog source={s} onClose={() => setReviewing(false)} />}
      </div>
      {(refresh.error ?? turn.error) && <Problem error={refresh.error ?? turn.error} />}
      {refresh.data && (
        <p className="quiet source-note" role="status">
          {refresh.data.not_modified
            ? t("sources.unchanged")
            : t("sources.result", {
                fresh: refresh.data.new,
                revised: refresh.data.revised,
                unchanged: refresh.data.unchanged,
                kb: number(refresh.data.bytes / 1000, 0),
                ms: number(refresh.data.duration_ms, 0),
              })}
        </p>
      )}
      {st.last_error && st.enabled && <p className="warning source-note">{st.last_error}</p>}
      {open && (
        <div className="source-more">
          <p>{s.description}</p>
          <div className="columns">
            <Facts
              rows={[
                [t("sources.lifecycle"), t(`lifecycle.${s.lifecycle}`)],
                [t("sources.coverage"), s.coverage.description],
                [t("sources.interval"), every(s.update_interval_secs)],
                [t("sources.current"), t("sources.upTo", { time: every(s.freshness.current_within_secs) })],
                [t("sources.lastSuccess"), st.last_success && full(st.last_success)],
                [t("sources.nextRefresh"), st.enabled && st.next_refresh && full(st.next_refresh)],
                [t("sources.suspended"), st.suspended_until && full(st.suspended_until)],
                [t("sources.failures"), st.consecutive_failures > 0 && String(st.consecutive_failures)],
                [t("sources.hosts"), s.hosts.join(", ")],
                [
                  t("sources.provider"),
                  <Outside key="p" href={s.provider_url}>
                    {s.provider}
                  </Outside>,
                ],
                [
                  t("sources.documentation"),
                  s.documentation_url && (
                    <Outside key="d" href={s.documentation_url}>
                      {t("sources.read")}
                    </Outside>
                  ),
                ],
              ]}
            />
            <Facts
              rows={[
                [
                  t("record.license"),
                  <Outside key="l" href={s.license.url}>
                    {s.license.name}
                  </Outside>,
                ],
                [
                  t("sources.attribution"),
                  <Outside key="a" href={s.license.attribution_url}>
                    {s.license.attribution}
                  </Outside>,
                ],
                [t("policy.class"), t(`policy.${p.classification}`)],
                [t("policy.keep"), p.retention_days ? t("mission.days", { n: p.retention_days }) : t("policy.forever")],
                [t("policy.uses"), <Uses key="u" source={s} />],
                [t("policy.fields"), p.approved_fields?.join(", ")],
              ]}
            />
          </div>
          {s.known_limitations && s.known_limitations.length > 0 && (
            <>
              <h3>{t("sources.limits")}</h3>
              <ul className="notes">
                {s.known_limitations.map((l) => (
                  <li key={l}>{l}</li>
                ))}
              </ul>
            </>
          )}
          {s.credential_present != null && admin && (
            <div className="buttons">
              <Button icon={<KeyRound size={14} />} onClick={() => setAsking(true)}>
                {t(s.credential_present ? "secret.change" : "secret.store")}
              </Button>
              <small>{t(s.credential_present ? "secret.present" : "secret.missing")}</small>
            </div>
          )}
          <p className="quiet">{s.kinds.map((k) => name("kind", k, readable(k))).join(", ")}</p>
        </div>
      )}
      {asking && (
        <SecretDialog
          name={s.name}
          present={Boolean(s.credential_present)}
          error={credential.error}
          onClose={() => setAsking(false)}
          onDone={(v) => credential.mutate(v, { onSuccess: () => setAsking(false) })}
        />
      )}
    </li>
  );
}

/** Where the data may go, as the source's policy has it. */
function Uses({ source: { policy: p } }: { source: Pick<SourceView, "policy"> }) {
  const { t } = useText();
  const uses = [
    [p.export, "policy.export"],
    [p.ai_local, "policy.aiLocal"],
    [p.ai_external, "policy.aiExternal"],
    [p.public_web, "policy.publicWeb"],
  ] as const;
  return (
    <ul className="uses">
      {uses.map(([yes, key]) => (
        <li key={key} className={yes ? "" : "no"}>
          {yes ? "✓" : "✕"} {t(key)}
        </li>
      ))}
    </ul>
  );
}
