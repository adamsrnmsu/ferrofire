import { useEffect, useState } from "react";
import { errText } from "./api";
import { rangeApi, type History } from "./rangeApi";
import { loadSource, saveSource, topMoved, traceTags, WINDOW_MS, type ImpactSource, type Pt, type Trace } from "./plotTrace";
import type { WriteRow } from "./rangeStore";
import { num } from "./WriteFeed";

const W = 300;
const H = 36;
const SOURCES: [ImpactSource, string][] = [["page", "Since page open"], ["server", "Server history"]];

/** Steps of the value over the window, scaled to its own range. Before its first point the line starts at that point. */
function steps(pts: Pt[], t0: number, x: (t: number) => number): string {
  if (pts.length === 0) return "";
  const vs = pts.map((p) => p[1]);
  const lo = Math.min(...vs);
  const span = Math.max(...vs) - lo || 1;
  const y = (v: number) => H - 4 - ((v - lo) / span) * (H - 8);
  const first = pts[0]!;
  let d = `M${x(Math.max(first[0], t0))},${y(first[1])}`;
  for (const [t, v] of pts.slice(1)) d += ` H${x(t)} V${y(v)}`;
  return d + ` H${x(t0 + WINDOW_MS)}`;
}

/** The trace with each time moved by `ms`. */
const shift = (tr: Trace, ms: number): Trace =>
  Object.fromEntries(Object.entries(tr).map(([k, pts]) => [k, pts.map(([t, v]): Pt => [t + ms, v])]));

/** The tag of a write and the first 3 tags that moved after it: 120 s of values with a marker at each write. */
export function ImpactPlot({ row, writes, trace }: { row: WriteRow | undefined; writes: WriteRow[]; trace: Trace }) {
  const [source, setSource] = useState<ImpactSource>(loadSource);
  const [hist, setHist] = useState<History>();
  const [err, setErr] = useState<string>();
  // server clock minus browser clock: the page draws the browser time of a change on the server time of the writes
  const [skew, setSkew] = useState(0);
  const [now, setNow] = useState(Date.now);
  // the window slides while nothing changes
  useEffect(() => {
    const t = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(t);
  }, []);
  useEffect(() => {
    let live = true;
    const ask = () =>
      rangeApi.history().then(
        (h) => live && (setSkew(h.now_ms - Date.now()), source === "server" && (setHist(h), setErr(undefined))),
        (e: unknown) => live && source === "server" && setErr(errText(e)),
      );
    void ask();
    if (source !== "server") return () => void (live = false);
    const t = setInterval(() => void ask(), 2000);
    return () => (live = false, clearInterval(t));
  }, [source]);
  if (!row) return <p className="sub">Click a tag in the feed to see what moved after its write.</p>;
  const pick = (s: ImpactSource) => (saveSource(s), setSource(s));
  const top = topMoved(row);
  const tags = traceTags(row);
  const series: Trace = source === "server" ? (hist?.series ?? {}) : shift(trace, skew);
  const end = now + skew;
  const t0 = end - WINDOW_MS;
  const x = (t: number) => 10 + ((t - t0) / WINDOW_MS) * (W - 20);
  const marks = writes.filter((w) => tags.includes(w.tag) && w.t_ms >= t0 && w.t_ms <= end);
  const hh = H * tags.length;
  return (
    <section className="impact" aria-label="Impact of the write">
      <div role="radiogroup" aria-label="Impact plot source" className="sub">
        {SOURCES.map(([k, label]) => (
          <label key={k}>
            <input type="radio" name="impact-source" checked={source === k} onChange={() => pick(k)} /> {label}{" "}
          </label>
        ))}
      </div>
      {err && <p className="sub" role="alert">History failed: {err}</p>}
      <svg role="img" aria-label={`Last 120 s of ${tags.join(", ")} with a marker at each write`} width={W} height={hh} viewBox={`0 0 ${W} ${hh}`}>
        {tags.map((t, i) => (
          <g key={t} transform={`translate(0,${H * i})`}>
            <text x={10} y={10} fontSize={10} fill="currentColor">{t}</text>
            <path className="trace" d={steps(series[t] ?? [], t0, x)} fill="none" stroke="currentColor" />
            {marks.filter((w) => w.tag === t).map((w) => (
              <line key={`${w.host}/${w.seq}`} className="mark" x1={x(w.t_ms)} x2={x(w.t_ms)} y1={0} y2={H} stroke="currentColor" strokeDasharray="3 2" />
            ))}
          </g>
        ))}
      </svg>
      <ul className="sub">
        {top.length === 0 && <li>Nothing moved after {row.tag} was written.</li>}
        {top.map((m) => (
          <li key={m.tag}>
            {m.tag}: {num(m.before)} to {num(m.after)}, +{(m.dt_ms / 1000).toFixed(1)} s
          </li>
        ))}
      </ul>
    </section>
  );
}
