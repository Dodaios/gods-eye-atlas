import { useState } from "react";
import type { BoardEdge, EvidenceStatus, NodeView, Relation } from "../../data/schema";
import { useText } from "../../i18n";
import { readable } from "../../panels/words";
import { Button, Dialog, Field } from "../../ui";
import { comparable, RELATIONS } from "./model";

/** What a person can say about a connection. "Verified" and "computed" are given by the program only. */
const CLAIMS: EvidenceStatus[] = ["unconfirmed", "contradictory", "outdated"];

export function ConnectDialog({
  from,
  to,
  thread,
  onDone,
  onClose,
}: {
  from: NodeView;
  to: NodeView;
  thread?: BoardEdge;
  onDone: (e: Pick<BoardEdge, "relation" | "status" | "justification" | "uncertainty">) => void;
  onClose: () => void;
}) {
  const { t, name } = useText();
  const [relation, setRelation] = useState<Relation>(thread?.relation ?? "supports");
  const [status, setStatus] = useState<EvidenceStatus>(thread?.status ?? "unconfirmed");
  const [justification, setJustification] = useState(thread?.justification ?? "");
  const [uncertainty, setUncertainty] = useState(thread?.uncertainty ?? "");
  const given = thread?.status && !CLAIMS.includes(thread.status) ? [thread.status] : [];
  return (
    <Dialog title={t(thread ? "board.editThread" : "board.connect")} onClose={onClose}>
      <form
        className="form"
        onSubmit={(e) => {
          e.preventDefault();
          onDone({ relation, status, justification: justification.trim(), uncertainty: uncertainty.trim() || null });
        }}
      >
        <p className="thread-ends">
          <b>{from.title}</b>
          <span aria-hidden="true">→</span>
          <b>{to.title}</b>
        </p>
        <Field label={t("board.relation")} help={t("board.relationHelp")}>
          {(id, help) => (
            <select id={id} aria-describedby={help} value={relation} onChange={(e) => setRelation(e.target.value as Relation)}>
              {[...new Set([...RELATIONS, relation])].map((r) => (
                <option key={r} value={r}>
                  {name("relation", r, readable(r))}
                </option>
              ))}
            </select>
          )}
        </Field>
        <Field label={t("board.reason")} help={t("board.reasonHelp")}>
          {(id, help) => (
            <textarea
              id={id}
              aria-describedby={help}
              rows={3}
              required
              maxLength={2000}
              value={justification}
              onChange={(e) => setJustification(e.target.value)}
            />
          )}
        </Field>
        <Field label={t("board.status")} help={t("board.statusHelp")}>
          {(id, help) => (
            <select id={id} aria-describedby={help} value={status} onChange={(e) => setStatus(e.target.value as EvidenceStatus)}>
              {[...given, ...CLAIMS].map((s) => (
                <option key={s} value={s}>
                  {name("status", s, readable(s))}
                </option>
              ))}
            </select>
          )}
        </Field>
        <Field label={t("board.uncertainty")}>
          {(id) => <input id={id} maxLength={500} value={uncertainty} onChange={(e) => setUncertainty(e.target.value)} />}
        </Field>
        <footer>
          <Button onClick={onClose}>{t("cancel")}</Button>
          <Button look="main" type="submit" disabled={!justification.trim()}>
            {t(thread ? "save" : "board.connect")}
          </Button>
        </footer>
      </form>
    </Dialog>
  );
}

export function CompareDialog({
  left,
  right,
  onDone,
  onClose,
}: {
  left: NodeView;
  right: NodeView;
  onDone: (field: string) => void;
  onClose: () => void;
}) {
  const { t, name, number } = useText();
  const fields = comparable(left, right);
  const [field, setField] = useState(fields.includes("depth_km") ? "depth_km" : (fields[0] ?? ""));
  const label = (f: string) =>
    f === "value" ? name("metricOf", left.record?.kind ?? "", t("board.mainValue")) : name("attribute", f, readable(f));
  const value = (n: NodeView) => (field === "value" ? n.record?.value : n.record?.attributes?.[field]);
  return (
    <Dialog title={t("board.compare")} onClose={onClose}>
      <form
        className="form"
        onSubmit={(e) => {
          e.preventDefault();
          onDone(field);
        }}
      >
        <Field label={t("board.compareBy")} help={t("board.compareHelp")}>
          {(id, help) => (
            <select id={id} aria-describedby={help} value={field} onChange={(e) => setField(e.target.value)}>
              {fields.map((f) => (
                <option key={f} value={f}>
                  {label(f)}
                </option>
              ))}
            </select>
          )}
        </Field>
        <table>
          <tbody>
            {[left, right].map((n) => (
              <tr key={n.id}>
                <td>{n.title}</td>
                <td className="number">{number(Number(value(n)), 3)}</td>
              </tr>
            ))}
          </tbody>
        </table>
        <footer>
          <Button onClick={onClose}>{t("cancel")}</Button>
          <Button look="main" type="submit">
            {t("board.calculate")}
          </Button>
        </footer>
      </form>
    </Dialog>
  );
}

/** Asks for a title and an optional text. */
export function TextDialog({
  title,
  button,
  first = "",
  second,
  secondLabel,
  onDone,
  onClose,
}: {
  title: string;
  button: string;
  first?: string;
  second?: string;
  secondLabel?: string;
  onDone: (title: string, text: string) => void;
  onClose: () => void;
}) {
  const { t } = useText();
  const [name, setName] = useState(first);
  const [text, setText] = useState(second ?? "");
  return (
    <Dialog title={title} onClose={onClose}>
      <form
        className="form"
        onSubmit={(e) => {
          e.preventDefault();
          onDone(name.trim(), text.trim());
        }}
      >
        <Field label={t("board.title")}>
          {(id) => <input id={id} required maxLength={160} value={name} onChange={(e) => setName(e.target.value)} />}
        </Field>
        {secondLabel && (
          <Field label={secondLabel}>
            {(id) => <textarea id={id} rows={4} maxLength={4000} value={text} onChange={(e) => setText(e.target.value)} />}
          </Field>
        )}
        <footer>
          <Button onClick={onClose}>{t("cancel")}</Button>
          <Button look="main" type="submit" disabled={!name.trim()}>
            {button}
          </Button>
        </footer>
      </form>
    </Dialog>
  );
}
