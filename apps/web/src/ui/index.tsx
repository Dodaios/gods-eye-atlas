import { X } from "lucide-react";
import { type ButtonHTMLAttributes, type ReactNode, useEffect, useId, useRef, useState } from "react";
import type { LayerStyle, SourceState } from "../data/schema";
import { useText } from "../i18n";
import { markPath } from "../map/marks";

type ButtonProps = ButtonHTMLAttributes<HTMLButtonElement> & { icon?: ReactNode; look?: "plain" | "main" | "quiet" | "danger" };

export function Button({ icon, look = "plain", children, className = "", ...rest }: ButtonProps) {
  return (
    <button type="button" className={`button ${look} ${children ? "" : "icon-only"} ${className}`} {...rest}>
      {icon}
      {children && <span>{children}</span>}
    </button>
  );
}

export function Switch({
  on,
  onChange,
  label,
  disabled,
}: {
  on: boolean;
  onChange: (on: boolean) => void;
  label: string;
  disabled?: boolean;
}) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={on}
      aria-label={label}
      className="switch"
      disabled={disabled}
      onClick={() => onChange(!on)}
    >
      <i />
    </button>
  );
}

export function Choice<T extends string | number>({
  value,
  options,
  onChange,
  label,
}: {
  value: T;
  options: { value: T; label: string }[];
  onChange: (value: T) => void;
  label: string;
}) {
  const name = useId();
  return (
    <fieldset className="choice">
      <legend className="sr">{label}</legend>
      {options.map((o) => (
        <label key={o.value}>
          <input type="radio" name={name} checked={o.value === value} onChange={() => onChange(o.value)} />
          <span>{o.label}</span>
        </label>
      ))}
    </fieldset>
  );
}

const TONE: Record<SourceState, string> = {
  LIVE: "good",
  CURRENT: "good",
  DELAYED: "warn",
  STALE: "serious",
  UNAVAILABLE: "bad",
  OFFLINE: "idle",
  PENDING: "idle",
  NO_COVERAGE: "idle",
  DISABLED: "idle",
  SIMULATED: "note",
};

/** The state of a source: always a word, the colour only repeats it. */
export function State({ state }: { state: SourceState }) {
  const { t } = useText();
  return (
    <span className={`state ${TONE[state]}`} title={t(`stateHelp.${state}`)}>
      {t(`state.${state}`)}
    </span>
  );
}

export function Mark({ style, colour, size = 16 }: { style: LayerStyle; colour?: string; size?: number }) {
  const ink = colour ?? style.color;
  const ring = style.shape === "ring";
  return (
    <svg className="mark" width={size} height={size} viewBox="-10 -10 20 20" aria-hidden="true">
      {ring ? (
        <circle r="6.5" fill={ink} fillOpacity="0.25" stroke={ink} strokeWidth="2" />
      ) : (
        <path d={markPath(style.shape)} fill={ink} />
      )}
    </svg>
  );
}

export function Empty({ title, children }: { title: string; children?: ReactNode }) {
  return (
    <div className="empty">
      <h3>{title}</h3>
      {children && <div>{children}</div>}
    </div>
  );
}

export function Problem({ error, retry }: { error: unknown; retry?: () => void }) {
  const { t } = useText();
  return (
    <div className="problem" role="alert">
      <p>{error instanceof Error ? error.message : String(error)}</p>
      {retry && <Button onClick={retry}>{t("again")}</Button>}
    </div>
  );
}

export function Dialog({
  title,
  onClose,
  children,
  wide,
}: {
  title: string;
  onClose: () => void;
  children: ReactNode;
  wide?: boolean;
}) {
  const { t } = useText();
  const dialog = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const d = dialog.current;
    d?.showModal();
    return () => d?.close();
  }, []);
  return (
    <dialog ref={dialog} className={wide ? "wide" : ""} onCancel={onClose} aria-label={title}>
      <header>
        <h2>{title}</h2>
        <Button look="quiet" icon={<X size={18} />} aria-label={t("close")} onClick={onClose} />
      </header>
      <div className="dialog-body">{children}</div>
    </dialog>
  );
}

/** A button that opens a list of actions below itself. */
export function Menu({
  label,
  icon,
  children,
  disabled,
  align = "left",
}: {
  label: string;
  icon?: ReactNode;
  children: ReactNode;
  disabled?: boolean;
  align?: "left" | "right";
}) {
  const [open, setOpen] = useState(false);
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
    const outside = (e: PointerEvent) => !box.current?.contains(e.target as globalThis.Node) && setOpen(false);
    const byKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      setOpen(false);
      box.current?.querySelector("button")?.focus();
    };
    addEventListener("pointerdown", outside);
    addEventListener("keydown", byKey);
    return () => {
      removeEventListener("pointerdown", outside);
      removeEventListener("keydown", byKey);
    };
  }, [open]);
  return (
    <div className="menu" ref={box}>
      <Button icon={icon} aria-expanded={open} disabled={disabled} onClick={() => setOpen(!open)}>
        {label}
      </Button>
      {open && (
        // Choosing something closes the list; the buttons inside do the work.
        // biome-ignore lint/a11y/noStaticElementInteractions: only listens to the buttons inside
        // biome-ignore lint/a11y/useKeyWithClickEvents: a key press on a button arrives as a click
        <div className={`menu-list ${align}`} onClick={(e) => (e.target as Element).closest("button, a") && setOpen(false)}>
          {children}
        </div>
      )}
    </div>
  );
}

export function Field({
  label,
  help,
  children,
}: {
  label: string;
  help?: string;
  children: (id: string, helpId?: string) => ReactNode;
}) {
  const id = useId();
  return (
    <div className="field">
      <label htmlFor={id}>{label}</label>
      {children(id, help ? `${id}-help` : undefined)}
      {help && <small id={`${id}-help`}>{help}</small>}
    </div>
  );
}

/** Pairs of a name and a value. Empty values are left out. */
export function Facts({ rows }: { rows: [string, ReactNode][] }) {
  return (
    <dl className="facts">
      {rows
        .filter(([, value]) => value !== undefined && value !== null && value !== "")
        .map(([name, value]) => (
          <div key={name}>
            <dt>{name}</dt>
            <dd>{value}</dd>
          </div>
        ))}
    </dl>
  );
}

/** A link to a page outside. Anything but a web address is shown as text. */
export function Outside({ href, children }: { href?: string | null; children: ReactNode }) {
  if (!href || !/^https?:\/\//.test(href)) return <>{children}</>;
  return (
    <a href={href} target="_blank" rel="noreferrer noopener">
      {children}
    </a>
  );
}

/** The time, renewed often enough for texts such as "3 min. ago". */
export function useNow(every = 30_000) {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), every);
    return () => clearInterval(timer);
  }, [every]);
  return now;
}

export function Ago({ at }: { at: string | number }) {
  const { ago, full } = useText();
  const now = useNow();
  return (
    <time dateTime={new Date(at).toISOString()} title={full(at)}>
      {ago(at, now)}
    </time>
  );
}

/** An area that scrolls by itself has to be reachable with the keyboard. */
export function Scroller({
  label,
  className = "",
  height,
  children,
}: {
  label: string;
  className?: string;
  height?: number;
  children: ReactNode;
}) {
  return (
    // biome-ignore lint/a11y/noNoninteractiveTabindex: see above
    <section className={`table-box ${className}`} style={{ maxHeight: height }} tabIndex={0} aria-label={label}>
      {children}
    </section>
  );
}
