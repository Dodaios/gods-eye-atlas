import { useQuery } from "@tanstack/react-query";
import { Search as SearchIcon } from "lucide-react";
import { useEffect, useId, useState } from "react";
import { reader } from "#reader";
import type { Place } from "../data/schema";
import { useText } from "../i18n";
import { useStore } from "./store";

/** Finds a place in the list that comes with the program. Nothing typed here leaves the computer. */
export function Search({ onChosen }: { onChosen: () => void }) {
  const { t } = useText();
  const { select, flyTo } = useStore();
  const id = useId();
  const [typed, setTyped] = useState("");
  const [query, setQuery] = useState("");
  const [open, setOpen] = useState(false);
  const [active, setActive] = useState(0);
  useEffect(() => {
    const timer = setTimeout(() => setQuery(typed.trim()), 120);
    return () => clearTimeout(timer);
  }, [typed]);
  const places = useQuery({
    queryKey: ["places", query],
    queryFn: () => reader.places(query),
    enabled: query.length > 1,
    staleTime: Number.POSITIVE_INFINITY,
  });
  const found = query.length > 1 ? (places.data ?? []) : [];

  const choose = (p?: Place) => {
    if (!p) return;
    const zoom = p.kind === "country" ? 4 : p.population > 5_000_000 ? 8 : 9;
    flyTo({ lon: p.lon, lat: p.lat, zoom });
    select({ type: "point", lon: p.lon, lat: p.lat, name: p.name });
    setTyped("");
    setOpen(false);
    onChosen();
  };
  return (
    <search className="search">
      <SearchIcon size={15} aria-hidden="true" />
      <input
        type="search"
        role="combobox"
        aria-expanded={open && found.length > 0}
        aria-controls={id}
        aria-activedescendant={open && found[active] ? `${id}-${active}` : undefined}
        aria-label={t("search")}
        placeholder={t("search")}
        value={typed}
        autoComplete="off"
        spellCheck={false}
        onChange={(e) => {
          setTyped(e.target.value);
          setActive(0);
          setOpen(true);
        }}
        onFocus={() => setOpen(true)}
        onBlur={() => setOpen(false)}
        onKeyDown={(e) => {
          if (e.key === "ArrowDown" || e.key === "ArrowUp") {
            e.preventDefault();
            setActive((a) => Math.min(found.length - 1, Math.max(0, a + (e.key === "ArrowDown" ? 1 : -1))));
          } else if (e.key === "Enter") choose(found[active]);
          else if (e.key === "Escape") setOpen(false);
        }}
      />
      {open && query.length > 1 && !places.isPending && (
        <div className="search-list" id={id} role="listbox" aria-label={t("search")}>
          {found.length === 0 && <p className="quiet">{t("searchNone")}</p>}
          {found.map((p, i) => (
            <div
              key={`${p.name}-${p.lon}-${p.lat}`}
              id={`${id}-${i}`}
              role="option"
              tabIndex={-1}
              aria-selected={i === active}
              onPointerDown={(e) => {
                e.preventDefault();
                choose(p);
              }}
              onPointerEnter={() => setActive(i)}
            >
              {p.name}
              <small>{[p.region !== p.name && p.region, p.kind !== "country" && p.country].filter(Boolean).join(", ")}</small>
            </div>
          ))}
        </div>
      )}
    </search>
  );
}
