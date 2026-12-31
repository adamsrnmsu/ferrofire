import type { ReactNode } from "react";
import type { Answer as Said } from "./answers";
import type { Hue } from "./paint";

/** The answer of an analysis, before any number: one sentence, then what it means. */
export function Answer({ a }: { a: Said }) {
  return (
    <>
      <p className="answer">{a.say}</p>
      {a.more && a.more.length > 0 && <ul className="means">{a.more.map((m) => <li key={m}>{m}</li>)}</ul>}
    </>
  );
}

/** The tables behind a picture, folded until a person wants them. */
export const Fold = ({ label = "All the numbers", open = false, children }: { label?: string; open?: boolean; children: ReactNode }) => (
  <details className="fold" open={open}>
    <summary>{label}</summary>
    {children}
  </details>
);

export interface Row {
  name: string;
  /** the value in words, right of the track */
  text: string;
  /** where the bar ends, or the dot sits; none draws the words alone */
  at: number | null;
  /** where the bar starts, 0 when absent */
  from?: number;
  /** the part of the track that is allowed */
  band?: [number, number];
  /** where it was before: a thin tick */
  was?: number;
  /** a bad state in words; it colours the row */
  bad?: string;
  hue?: Hue;
  action?: { text: string; label: string; run(): void; off: boolean };
}
/** What a picture needs to mark a device on the canvas. */
export interface Marking { blocks: Record<string, string>; marked?: string; mark(block: string): void }

const TOP = 12;

/** Ranked rows with one scale: bars from zero, or dots. A press on a row marks its block on the canvas. */
export function Rows({ title, rows, span, ends, hue = "cool", dots = false, line, legend, on }: {
  title: string; rows: Row[]; span: [number, number]; ends: [string, string]; hue?: Hue; dots?: boolean;
  /** a limit across all the rows */
  line?: { at: number; name: string };
  legend?: ReactNode;
  on?: Marking;
}) {
  const [lo, hi] = span[1] > span[0] ? span : [span[0] - 1, span[0] + 1];
  const x = (v: number) => `${Math.min(100, Math.max(0, ((v - lo) / (hi - lo)) * 100))}%`;
  const wide = (a: number, b: number) => ({ left: x(Math.min(a, b)), right: `calc(100% - ${x(Math.max(a, b))})` });
  const shown = rows.slice(0, TOP);
  const body = (r: Row) => (
    <>
      <span className="rn" title={r.name}>{r.name}</span>
      <span className="track">
        {r.band && <i className="band" style={wide(...r.band)} />}
        {line && <i className="limit" style={{ left: x(line.at) }} />}
        {r.at !== null && (dots ? <i className="dot" style={{ left: x(r.at) }} /> : <i className={r.at < (r.from ?? 0) ? "fill neg" : "fill"} style={wide(r.from ?? 0, r.at)} />)}
        {r.was !== undefined && <i className="was" style={{ left: x(r.was) }} />}
      </span>
      <span className="rt">
        {r.text}
        {r.bad && <b>{r.bad}</b>}
      </span>
    </>
  );
  return (
    <section className={shown.some((r) => r.action) ? "rows withacts" : "rows"} aria-label={title}>
      <h3>{title}</h3>
      {legend && <div className="sub key">{legend}</div>}
      {shown.map((r, i) => {
        const block = on?.blocks[r.name];
        const cls = `rk ${r.hue ?? hue}${r.bad ? " bad" : ""}`;
        return (
          <div key={i} className="rowline">
            {block === undefined ? (
              <div className={cls}>{body(r)}</div>
            ) : (
              <button type="button" className={cls} aria-pressed={on!.marked === block} title={`Show ${r.name} on the canvas`} onClick={() => on!.mark(block)}>{body(r)}</button>
            )}
            {r.action && <button type="button" className="btn" disabled={r.action.off} aria-label={r.action.label} onClick={r.action.run}>{r.action.text}</button>}
          </div>
        );
      })}
      <div className="rk ends" aria-hidden="true">
        <span />
        <span className="track">
          <span>{ends[0]}</span>
          <span>{ends[1]}</span>
          {line && <span className="limname" style={{ left: x(line.at) }}>{line.name}</span>}
        </span>
        <span />
      </div>
      {rows.length > shown.length && <p className="sub">The first {shown.length} of {rows.length}. The tables have them all.</p>}
    </section>
  );
}
