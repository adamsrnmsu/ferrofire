import { Card, TagRows, type Row } from "./rangeCards";
import type { Source } from "./rangeApi";
import type { Moved, WriteRow } from "./rangeStore";

export const num = (v: number) => String(+v.toFixed(4));
const time = (t: number) => new Date(t).toLocaleTimeString([], { hour12: false });

/** "moved" is an observed change after the write. It is a hint, so the badge says "applied" only when one exists. */
export function badge(w: WriteRow): { text: string; ok: boolean } {
  if (w.state === "acked") return w.moved.length > 0 ? { text: "✓ applied", ok: true } : { text: "acked", ok: false };
  if (w.state === "no_reply") return { text: "no reply", ok: false };
  if (w.state === "rejected") return { text: w.reason ? `rejected: ${w.reason}` : "rejected", ok: false };
  return { text: w.state, ok: false };
}

/** The words of each source, and what they mean. */
const SOURCE: Record<Source, [string, string]> = {
  hmi: ["from the HMI", "The gateway has the matching OPC UA write."],
  control: ["control port", "Written on a control port, not through SCADA."],
  unknown: ["source unknown", "Studio cannot say, or not yet: it needs the ledger of the gateway that writes this point."],
  changed: ["changed on the way", "The gateway wrote this point at this place in the order, with another value."],
  no_source: ["no source", "The gateway has no such write: it came from somewhere else."],
};

/** One row for each tag: the first value before to the last value after, and the delay of the last move. */
export function movedRows(m: Moved[]): Row[] {
  const by = new Map<string, Moved[]>();
  for (const x of m) by.set(x.tag, [...(by.get(x.tag) ?? []), x]);
  return [...by].map(([tag, xs]) => ({ tag, note: `${num(xs[0]!.before)} -> ${num(xs[xs.length - 1]!.after)} · +${(xs[xs.length - 1]!.dt_ms / 1000).toFixed(1)} s` }));
}

/** Every write seen on the field devices, newest first. A click on a tag focuses it. */
export function WriteFeed({ writes, missed = {}, onFocus, focused }: { writes: WriteRow[]; missed?: Record<string, number>; onFocus(w: WriteRow): void; focused?: WriteRow }) {
  return (
    <section className="wfeed" aria-label="Write feed">
      <h2>Writes</h2>
      {writes.length === 0 && <p className="sub">No writes seen yet.</p>}
      {Object.entries(missed).map(([host, n]) => (
        <p className="warn" role="status" key={host}>
          {host}: {n} writes came too fast for Studio and are not in this list.
        </p>
      ))}
      <ul aria-live="polite" aria-relevant="additions">
        {writes.map((w) => {
          const b = badge(w);
          const label = w.moved.some((m) => m.by_time) ? "Moved after the write (by time only)" : "Moved after the write";
          return (
            <li key={`${w.host}/${w.seq}`} className={focused && focused.host === w.host && focused.seq === w.seq ? "picked" : ""}>
              <span className="mono">{time(w.t_ms)}</span>{" "}
              <span className={`src pill ${w.source}`} title={SOURCE[w.source][1]}>{SOURCE[w.source][0]}</span> <b>{w.host}</b> <span className="rolepill">{w.via}</span>{" "}
              <button className="tag btn" onClick={() => onFocus(w)}>
                {w.tag}
              </button>{" "}
              = <span className="mono">{String(w.value)}</span> <span className={`state pill ${b.ok ? "ok" : ""}`}>{b.text}</span>
              {w.count !== undefined && <span className="sub"> repeat {w.count}</span>}
              {w.moved.length > 0 && (
                <div className="moved" title="observed change, not proof of cause">
                  <Card label={label}>
                    <p className="sub">{label}</p>
                    <TagRows rows={movedRows(w.moved)} shown={10} />
                  </Card>
                </div>
              )}
            </li>
          );
        })}
      </ul>
    </section>
  );
}
