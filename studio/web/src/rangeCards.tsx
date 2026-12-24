import { Fragment, useState, type ReactNode } from "react";
import { byElement, helpFor, plural } from "./rangeHelp";

/** A tag name that breaks only after a dot, never inside `bus-alert`. */
export function Tag({ name }: { name: string }) {
  return (
    <code className="tagn">
      {name.split(".").map((p, i) => (
        <Fragment key={i}>
          {i > 0 && (
            <>
              .<wbr />
            </>
          )}
          <span>{p}</span>
        </Fragment>
      ))}
    </code>
  );
}

export type Mark = "pass" | "fail" | "notrun" | "error" | "warn" | "info";
const MARKS: Record<Mark, [string, string]> = { pass: ["✔", "Pass"], fail: ["✖", "Fail"], notrun: ["–", "Not run"], error: ["✖", "Error"], warn: ["!", "Warning"], info: ["ℹ", "Info"] };

/** A status as an icon and a word, so colour is never the only sign. */
export function StatusMark({ mark }: { mark: Mark }) {
  const [icon, word] = MARKS[mark];
  return (
    <span className={`mark ${mark}`}>
      <span aria-hidden="true">{icon}</span> {word}
    </span>
  );
}

/** What this means and what to check, the same words on the Sync and Test tabs. */
export function HelpText({ kind }: { kind: string }) {
  const h = helpFor(kind);
  return (
    <dl className="help">
      <dt>What this means</dt>
      <dd>{h.means}</dd>
      <dt>What to check</dt>
      <dd>{h.check}</dd>
    </dl>
  );
}

export interface Row { tag: string; note?: string }

/** Rows grouped by element (not when `flat`), one line for each tag: the first `shown` (20), then Show all. */
export function TagRows({ rows, shown = 20, flat }: { rows: Row[]; shown?: number; flat?: boolean }) {
  const [all, setAll] = useState(false);
  const list = all ? rows : rows.slice(0, shown);
  return (
    <>
      <ul className="elems">
        {(flat ? [["", list] as const] : byElement(list)).map(([el, rs]) => (
          <li key={el}>
            {el && (
              <span className="elem">
                <code>{el}</code> · {plural(rs.length, "field")}
              </span>
            )}
            <ul>
              {rs.map((r, i) => (
                <li key={i}>
                  {r.tag && <Tag name={r.tag} />}
                  {r.note && <span className="note"> {r.note}</span>}
                </li>
              ))}
            </ul>
          </li>
        ))}
      </ul>
      {rows.length > shown && !all && (
        <button className="btn" onClick={() => setAll(true)}>
          Show all ({rows.length})
        </button>
      )}
    </>
  );
}

export function Card({ label, children }: { label: string; children: ReactNode }) {
  return (
    <section className="card" aria-label={label}>
      {children}
    </section>
  );
}

/** Copies a plain-text report. The status line says it was done. */
export function CopyButton({ text }: { text: string }) {
  const [done, setDone] = useState(false);
  return (
    <>
      <button
        className="btn"
        onClick={() =>
          void navigator.clipboard.writeText(text).then(
            () => setDone(true),
            () => setDone(false),
          )
        }
      >
        Copy report
      </button>
      <span role="status" className="sub">
        {done ? " Copied" : ""}
      </span>
    </>
  );
}
