import { type ReactNode, useState } from "react";
import { access, useCaller, useChange } from "../data/work";
import { useText } from "../i18n";
import { Button, Field } from "../ui";

/** Nothing of the application is loaded before it is clear who is asking. */
export function Gate({ children }: { children: ReactNode }) {
  const caller = useCaller();
  if (caller.isPending) return null;
  // If the server does not answer, the workspaces say so themselves.
  return caller.data && !caller.data.caller ? <SignIn local={caller.data.mode === "local"} /> : children;
}

function SignIn({ local }: { local: boolean }) {
  const { t } = useText();
  const [name, setName] = useState("");
  const [password, setPassword] = useState("");
  const enter = useChange(() => access.signIn(name.trim(), password));
  return (
    <main className="sign-in">
      <form
        className="form"
        onSubmit={(e) => {
          e.preventDefault();
          // Everything that was refused before is asked for again.
          enter.mutate(undefined, { onSuccess: () => location.reload() });
        }}
      >
        <img src="./logo.svg" alt="" width="48" height="48" />
        <h1>God's Eye Atlas</h1>
        <p className="quiet">{t(local ? "signin.local" : "signin.help")}</p>
        {!local && (
          <>
            <Field label={t("name")}>
              {(id) => <input id={id} required autoComplete="username" value={name} onChange={(e) => setName(e.target.value)} />}
            </Field>
            <Field label={t("signin.password")}>
              {(id) => (
                <input
                  id={id}
                  type="password"
                  required
                  autoComplete="current-password"
                  value={password}
                  onChange={(e) => setPassword(e.target.value)}
                />
              )}
            </Field>
            {enter.error && (
              <p className="warning" role="alert">
                {enter.error.message}
              </p>
            )}
            <Button look="main" type="submit" disabled={enter.isPending}>
              {t("signin.in")}
            </Button>
          </>
        )}
      </form>
    </main>
  );
}
