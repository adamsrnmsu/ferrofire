import { Card, TagRows, type Row } from "./rangeCards";
import type { Source } from "./rangeApi";
import type { DecoyAlert, Moved, WriteRow } from "./rangeStore";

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
  studio: ["sent by Studio", "A person sent it from this Studio, straight to the provider. No device wrote it."],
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

const TRIED = 3;

/** Who contacted a decoy, when, how, and what it wrote. */
export function DecoyAlerts({ alerts, onPick }: { alerts: DecoyAlert[]; onPick?(host: string): void }) {
  return (
    <ul className="alerts" aria-label="Decoy alerts">
      {alerts.map((a) => (
        <li key={`${a.host}/${a.from}`}>
          <span aria-hidden="true">⚠</span> <span className="mono">{time(a.t_ms)}</span> <b className="mono">{a.from}</b>
          {a.name && ` (${a.name})`} contacted the decoy {onPick ? <button className="btn" onClick={() => onPick(a.host)}>{a.host}</button> : <b>{a.host}</b>}
          {a.count > 0 && ` by ${a.via.join(" and ")}, ${a.count === 1 ? "once" : `${a.count} times`}`}.{" "}
          {a.writes.length === 0
            ? "It wrote nothing."
            : `It wrote ${a.writes.slice(0, TRIED).map((w) => `${w.tag} = ${String(w.value)}`).join(", ")}${a.writes.length > TRIED ? ` and ${a.writes.length - TRIED} more` : ""}.`}
        </li>
      ))}
    </ul>
  );
}

/** No write yet: what makes one show here, and the shortest way to make one. */
function NoWrites({ connected = true, blind = [], onConnect, onSend }: Empty) {
  return (
    <div className="none">
      <p>No writes seen yet. A write shows here when you send a value from the Node tab, when an operator writes on the HMI, or when somebody writes to an RTU.</p>
      {!connected && (
        <p>
          Studio sees writes only while it is connected.{" "}
          <button className="btn" onClick={onConnect}>
            Connect
          </button>
        </p>
      )}
      {connected && onSend && (
        <button className="btn" onClick={onSend}>
          Send a value
        </button>
      )}
      {blind.length > 0 && <p>Studio reads the writes of a device on its control port. No control port, so no writes from: {blind.join(", ")}.</p>}
    </div>
  );
}

interface Empty {
  connected?: boolean;
  /** the devices with no control port */
  blind?: string[];
  onConnect?(): void;
  /** go to a tag that takes a value */
  onSend?(): void;
}
interface Props extends Empty {
  writes: WriteRow[];
  missed?: Record<string, number>;
  alerts?: DecoyAlert[];
  onFocus(w: WriteRow): void;
  onPick?(host: string): void;
  focused?: WriteRow;
}
const ALERTS = 4;

/** Every write seen on the field devices or sent by Studio, newest first, under the alerts of the decoys. A click on a tag focuses it. */
export function WriteFeed({ writes, missed = {}, alerts = [], onFocus, onPick, focused, ...empty }: Props) {
  return (
    <section className="wfeed" aria-label="Write feed">
      <h2>Writes</h2>
      {alerts.length > 0 && (
        <div role="alert" className="decoys">
          <DecoyAlerts alerts={alerts.slice(0, ALERTS)} onPick={onPick} />
          {alerts.length > ALERTS && <p>{alerts.length - ALERTS} more: select a decoy to see all of its contacts.</p>}
        </div>
      )}
      {writes.length === 0 && <NoWrites {...empty} />}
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
              <button className="tag btn" title={w.own && `${w.host} calls it ${w.own}`} onClick={() => onFocus(w)}>
                {w.tag}
              </button>{" "}
              = <span className="mono">{String(w.value)}</span> <span className={`state pill ${b.ok ? "ok" : ""}`}>{b.text}</span>
              {w.source === "studio" ? w.state !== "rejected" && <span className="sub"> {w.reason}</span> : w.by !== w.via && <span className="sub"> by {w.by}</span>}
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
