import { Search } from "lucide-react";
import { useState } from "react";
import type { CatalogDataset, CatalogFile } from "../data/schema";
import { integrations, useChange } from "../data/work";
import { useText } from "../i18n";
import { Button, Dialog, Empty, Field, Outside, Problem } from "../ui";
import { suggest } from "./suggest";
import { WEB_SOURCE } from "./templates";

/** A day: catalogues hold files that somebody renews now and then, not live data. */
const INTERVAL_SECS = 86_400;

/** The description of a file from a catalogue, with everything the catalogue says about it. */
export function describe(d: CatalogDataset, f: CatalogFile, text: string) {
  const found = suggest(d.title, text);
  const publisher = d.publisher ?? new URL(f.url).hostname;
  return {
    ...found.manifest,
    id: String(found.manifest.id).replace(/^file-/, "catalog-"),
    name: d.title,
    provider: publisher,
    license: { name: d.license ?? "", attribution: publisher, ...(d.license_url && { url: d.license_url }) },
    request: { url: f.url, interval_secs: INTERVAL_SECS },
    // Nobody but administrators sees it until somebody decides otherwise.
    policy: WEB_SOURCE.policy,
  };
}

/** Finds a dataset in an open-data catalogue and hands its description to the editor. */
export function CatalogDialog({ onClose, onChoose }: { onClose: () => void; onChoose: (manifest: string) => void }) {
  const { t, number } = useText();
  const [address, setAddress] = useState("");
  const [words, setWords] = useState("");
  const search = useChange(integrations.search);
  const open = useChange(async ({ d, f }: { d: CatalogDataset; f: CatalogFile }) =>
    onChoose(JSON.stringify(describe(d, f, (await integrations.fileText(address, f.url)).text), null, 2)),
  );
  const page = search.data;
  return (
    <Dialog wide title={t("catalog.title")} onClose={onClose}>
      <p className="quiet">{t("catalog.help")}</p>
      <form
        className="form"
        onSubmit={(e) => {
          e.preventDefault();
          search.mutate({ address, words });
        }}
      >
        <Field label={t("catalog.address")}>
          {(id) => (
            <input
              id={id}
              type="url"
              required
              placeholder="https://data.example.org"
              value={address}
              onChange={(e) => setAddress(e.target.value)}
            />
          )}
        </Field>
        <Field label={t("catalog.words")}>
          {(id) => <input id={id} required value={words} onChange={(e) => setWords(e.target.value)} />}
        </Field>
        <footer>
          <Button onClick={onClose}>{t("cancel")}</Button>
          <Button look="main" type="submit" icon={<Search size={14} />} disabled={search.isPending}>
            {t("catalog.search")}
          </Button>
        </footer>
      </form>
      {(search.error ?? open.error) && <Problem error={search.error ?? open.error} />}
      {page?.datasets.length === 0 && <Empty title={t("catalog.nothing")} />}
      {page && page.datasets.length > 0 && (
        <section className="stack" role="status">
          <h3>{t("catalog.found", { n: number(page.total, 0), shown: page.datasets.length })}</h3>
          <ul className="datasets">
            {page.datasets.map((d) => (
              <li key={d.id}>
                <b>{d.title}</b>
                {d.publisher && <small>{d.publisher}</small>}
                {d.description && <p className="quiet">{d.description}</p>}
                {d.license ? (
                  <small>
                    <Outside href={d.license_url ?? undefined}>{d.license}</Outside>
                  </small>
                ) : (
                  <p className="warning">{t("catalog.noLicence")}</p>
                )}
                {d.files.length === 0 && <small>{t("catalog.noFiles")}</small>}
                <div className="buttons">
                  {d.files.slice(0, 6).map((f) => (
                    <Button key={f.url} disabled={open.isPending} onClick={() => open.mutate({ d, f })}>
                      {t("catalog.use", { name: f.name, format: f.format.toUpperCase() })}
                    </Button>
                  ))}
                </div>
              </li>
            ))}
          </ul>
        </section>
      )}
    </Dialog>
  );
}
