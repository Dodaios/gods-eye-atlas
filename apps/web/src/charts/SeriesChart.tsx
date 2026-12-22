import { type PointerEvent, useEffect, useMemo, useRef, useState } from "react";
import type { Point } from "../data/schema";
import { useText } from "../i18n";
import { Button } from "../ui";

export type Line = {
  id: string;
  name: string;
  points: Point[];
  /** One of the chart colours of app.css. */
  colour: "observed" | "official" | "local";
  dashed?: boolean;
};

const MARGIN = { top: 12, right: 14, bottom: 24, left: 46 };

function niceTicks(low: number, high: number, count: number): number[] {
  const rough = (high - low) / Math.max(1, count);
  const size = 10 ** Math.floor(Math.log10(rough));
  const step = [1, 2, 5, 10].map((m) => m * size).find((s) => s >= rough) ?? size * 10;
  const ticks: number[] = [];
  for (let v = Math.ceil(low / step) * step; v <= high + step * 1e-6; v += step) ticks.push(Number(v.toFixed(10)));
  return ticks;
}

const HOURS = [1, 3, 6, 12, 24, 48, 96, 168, 336];
function timeTicks(from: number, to: number, count: number): number[] {
  const hours = (to - from) / 3_600_000;
  const step = (HOURS.find((h) => hours / h <= count) ?? 720) * 3_600_000;
  // Ticks sit on local hours, so days begin at midnight where the reader lives.
  const shift = new Date(from).getTimezoneOffset() * 60_000;
  const ticks: number[] = [];
  for (let t = Math.ceil((from - shift) / step) * step + shift; t <= to; t += step) ticks.push(t);
  return ticks;
}

/** Measured values and forecasts of one quantity over time, with the range the forecast allows for. */
export function SeriesChart({
  lines,
  unit,
  height = 190,
  now,
  label,
}: {
  lines: Line[];
  unit: string;
  height?: number;
  now?: number;
  label: string;
}) {
  const { t, number, time, day, full } = useText();
  const box = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(0);
  const [pointer, setPointer] = useState<number>();
  const [table, setTable] = useState(false);

  useEffect(() => {
    const observer = new ResizeObserver(([e]) => setWidth(Math.floor(e?.contentRect.width ?? 0)));
    if (box.current) observer.observe(box.current);
    return () => observer.disconnect();
  }, []);

  const data = useMemo(() => {
    const parsed = lines.map((l) => ({
      ...l,
      points: l.points.map((p) => ({ ...p, t: Date.parse(p.at) })).sort((a, b) => a.t - b.t),
    }));
    const all = parsed.flatMap((l) => l.points);
    const values = all.flatMap((p) => [p.value, p.p10 ?? p.value, p.p90 ?? p.value]);
    if (!all.length) return undefined;
    let [low, high] = [Math.min(...values), Math.max(...values)];
    const space = (high - low || Math.abs(high) * 0.1 || 1) * 0.08;
    [low, high] = [low - space, high + space];
    const times = all.map((p) => p.t);
    return {
      parsed,
      low,
      high,
      from: Math.min(...times),
      to: Math.max(...times),
      moments: [...new Set(times)].sort((a, b) => a - b),
    };
  }, [lines]);

  if (!data) return <p className="quiet">{t("chart.none")}</p>;
  const inner = { w: Math.max(1, width - MARGIN.left - MARGIN.right), h: height - MARGIN.top - MARGIN.bottom };
  const x = (at: number) => MARGIN.left + ((at - data.from) / Math.max(1, data.to - data.from)) * inner.w;
  const y = (v: number) => MARGIN.top + ((data.high - v) / (data.high - data.low)) * inner.h;
  const path = (points: { t: number; value: number }[]) =>
    points.map((p, i) => `${i ? "L" : "M"}${x(p.t).toFixed(1)} ${y(p.value).toFixed(1)}`).join("");
  const band = (points: (Point & { t: number })[]) => {
    const wide = points.filter((p) => p.p10 != null && p.p90 != null);
    if (wide.length < 2) return "";
    const upper = wide.map((p) => ({ t: p.t, value: p.p90 as number }));
    const lower = wide.map((p) => ({ t: p.t, value: p.p10 as number })).reverse();
    return `${path(upper)}L${path(lower).slice(1)}Z`;
  };
  const hasBand = data.parsed.some((l) => band(l.points));

  const move = (e: PointerEvent<SVGSVGElement>) => {
    const at =
      data.from + ((e.clientX - e.currentTarget.getBoundingClientRect().left - MARGIN.left) / inner.w) * (data.to - data.from);
    setPointer(data.moments.reduce((best, m) => (Math.abs(m - at) < Math.abs(best - at) ? m : best), data.moments[0] as number));
  };
  const step = (by: number) => {
    const i = pointer === undefined ? data.moments.length - 1 : data.moments.indexOf(pointer) + by;
    setPointer(data.moments[Math.min(data.moments.length - 1, Math.max(0, i))]);
  };
  const readout =
    pointer === undefined
      ? []
      : data.parsed.flatMap((l) => l.points.filter((p) => p.t === pointer).map((p) => ({ line: l, point: p })));
  const spread = (p: Point) => (p.p10 != null && p.p90 != null ? ` (${number(p.p10)} – ${number(p.p90)})` : "");
  const several = lines.length > 1 || hasBand;

  return (
    <figure className="chart" ref={box}>
      <figcaption>
        <span className="sr">{label}</span>
        {several && (
          <ul className="legend">
            {data.parsed.map((l) => (
              <li key={l.id}>
                <i className={`key ${l.colour} ${l.dashed ? "dashed" : ""}`} />
                {l.name}
              </li>
            ))}
            {hasBand && (
              <li>
                <i className="key band" />
                {t("chart.range")}
              </li>
            )}
          </ul>
        )}
        <Button look="quiet" onClick={() => setTable(!table)} aria-pressed={table}>
          {t(table ? "chart.chart" : "chart.table")}
        </Button>
      </figcaption>
      {table ? (
        // biome-ignore lint/a11y/noNoninteractiveTabindex: a scrolling area has to be reachable with the keyboard
        <section className="table-box" style={{ maxHeight: height + 60 }} tabIndex={0} aria-label={label}>
          <table>
            <thead>
              <tr>
                <th>{t("chart.time")}</th>
                {data.parsed.map((l) => (
                  <th key={l.id} className="number">
                    {l.name} ({unit})
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {data.moments.toReversed().map((m) => (
                <tr key={m}>
                  <td>{full(m)}</td>
                  {data.parsed.map((l) => {
                    const p = l.points.find((q) => q.t === m);
                    return (
                      <td key={l.id} className="number">
                        {p ? `${number(p.value)}${spread(p)}` : ""}
                      </td>
                    );
                  })}
                </tr>
              ))}
            </tbody>
          </table>
        </section>
      ) : (
        width > 0 && (
          <div className="plot">
            <svg
              width={width}
              height={height}
              role="img"
              aria-label={label}
              // biome-ignore lint/a11y/noNoninteractiveTabindex: arrow keys read the values one by one
              tabIndex={0}
              onPointerMove={move}
              onPointerLeave={() => setPointer(undefined)}
              onBlur={() => setPointer(undefined)}
              onKeyDown={(e) => {
                if (e.key === "ArrowLeft" || e.key === "ArrowRight") {
                  e.preventDefault();
                  step(e.key === "ArrowLeft" ? -1 : 1);
                }
              }}
            >
              {niceTicks(data.low, data.high, 4).map((v) => (
                <g key={v} className="grid">
                  <line x1={MARGIN.left} x2={width - MARGIN.right} y1={y(v)} y2={y(v)} />
                  <text x={MARGIN.left - 8} y={y(v)} dy="0.32em" textAnchor="end">
                    {number(v)}
                  </text>
                </g>
              ))}
              {timeTicks(data.from, data.to, Math.max(2, inner.w / 72)).map((at) => (
                <text key={at} className="tick" x={x(at)} y={height - 7} textAnchor="middle">
                  {new Date(at).getHours() === 0 ? day(at) : time(at)}
                </text>
              ))}
              {now !== undefined && now > data.from && now < data.to && (
                <g className="now">
                  <line x1={x(now)} x2={x(now)} y1={MARGIN.top} y2={height - MARGIN.bottom} />
                  <text x={x(now) + 5} y={MARGIN.top + 8}>
                    {t("chart.now")}
                  </text>
                </g>
              )}
              {data.parsed.map((l) => (
                <path key={`${l.id}-band`} className={`band ${l.colour}`} d={band(l.points)} />
              ))}
              {data.parsed.map((l) => (
                <path key={l.id} className={`line ${l.colour} ${l.dashed ? "dashed" : ""}`} d={path(l.points)} />
              ))}
              {pointer !== undefined && (
                <line className="cross" x1={x(pointer)} x2={x(pointer)} y1={MARGIN.top} y2={height - MARGIN.bottom} />
              )}
              {readout.map(({ line, point }) => (
                <circle key={line.id} className={`dot ${line.colour}`} cx={x(point.t)} cy={y(point.value)} r="4" />
              ))}
            </svg>
            {pointer !== undefined && (
              <div className="tip" style={{ left: Math.min(Math.max(x(pointer), 80), width - 80) }}>
                {readout.map(({ line, point }) => (
                  <div key={line.id}>
                    {several && <i className={`key ${line.colour} ${line.dashed ? "dashed" : ""}`} />}
                    <strong>
                      {number(point.value)} {unit}
                    </strong>
                    <span>
                      {several ? line.name : ""}
                      {spread(point)}
                    </span>
                  </div>
                ))}
                <small>{full(pointer)}</small>
              </div>
            )}
          </div>
        )
      )}
    </figure>
  );
}
