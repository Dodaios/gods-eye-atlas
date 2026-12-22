import { useState } from "react";
import { useText } from "../i18n";
import { Button, Dialog, Field, Problem } from "../ui";

/** Takes a credential. It goes to the server once and can never be read back. */
export function SecretDialog({
  name,
  present,
  error,
  onDone,
  onClose,
}: {
  name: string;
  present: boolean;
  error?: Error | null;
  onDone: (value: string | null) => void;
  onClose: () => void;
}) {
  const { t } = useText();
  const [value, setValue] = useState("");
  return (
    <Dialog title={t("secret.title", { name })} onClose={onClose}>
      <form
        className="form"
        onSubmit={(e) => {
          e.preventDefault();
          onDone(value.trim());
        }}
      >
        <Field label={t("secret.value")} help={t("secret.help")}>
          {(id, help) => (
            <input
              id={id}
              aria-describedby={help}
              type="password"
              autoComplete="off"
              required
              value={value}
              onChange={(e) => setValue(e.target.value)}
            />
          )}
        </Field>
        {error && <Problem error={error} />}
        <footer>
          {present && (
            <Button look="danger" onClick={() => onDone(null)}>
              {t("secret.remove")}
            </Button>
          )}
          <Button onClick={onClose}>{t("cancel")}</Button>
          <Button look="main" type="submit" disabled={!value.trim()}>
            {t("save")}
          </Button>
        </footer>
      </form>
    </Dialog>
  );
}
