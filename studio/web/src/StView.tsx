import { useEffect, useRef } from "react";

/** The line height of `.st-edit`, for the gutter and for scrolling to a line. */
const LINE = 18;

interface Props {
  text: string;
  dirty: boolean;
  busy: boolean;
  /** why Apply was refused; `line L, column C` in it marks the line */
  error?: string;
  /** the run's readings of the block, by variable or instance member; absent without them */
  values?: [string, number][];
  onChange(text: string): void;
  onApply(): void;
  onRevert(): void;
}

/** A Structured Text program as text with line numbers. It saves nothing until Apply. */
export function StView({ text, dirty, busy, error, values, onChange, onApply, onRevert }: Props) {
  const ref = useRef<HTMLTextAreaElement>(null);
  const gutter = useRef<HTMLDivElement>(null);
  const at = /line (\d+), column (\d+)/.exec(error ?? "");
  const bad = at ? Number(at[1]) : undefined;
  useEffect(() => {
    const el = ref.current;
    if (!el || !at) return;
    const lines = el.value.split("\n");
    const before = lines.slice(0, Number(at[1]) - 1).reduce((n, l) => n + l.length + 1, 0);
    // the server counts columns in characters, a textarea in UTF-16 units
    const column = Array.from(lines[Number(at[1]) - 1] ?? "").slice(0, Number(at[2]) - 1).join("").length;
    el.focus();
    el.setSelectionRange(before + column, before + column);
    el.scrollTop = Math.max(0, (Number(at[1]) - 3) * LINE);
  }, [error]);
  return (
    <>
      <div className="st-edit">
        <div className="st-gutter" ref={gutter} aria-hidden="true">
          {text.split("\n").map((_, i) => (
            <div key={i} className={i + 1 === bad ? "bad" : undefined}>
              {i + 1}
            </div>
          ))}
        </div>
        <textarea
          ref={ref}
          aria-label="Structured Text"
          aria-invalid={error !== undefined}
          aria-describedby={error === undefined ? undefined : "st-error"}
          spellCheck={false}
          wrap="off"
          readOnly={busy}
          value={text}
          onChange={(e) => onChange(e.target.value)}
          onScroll={(e) => gutter.current && (gutter.current.scrollTop = e.currentTarget.scrollTop)}
        />
      </div>
      {error !== undefined && <div id="st-error" className="err" role="alert">{error}</div>}
      <div className="acts">
        <button className="btn pri" disabled={busy || !dirty} onClick={onApply}>
          Apply
        </button>
        <button className="btn" disabled={busy || !dirty} onClick={onRevert}>
          Revert
        </button>
      </div>
      {values && (
        <table className="st-values" aria-label="Program values">
          <thead>
            <tr>
              <th scope="col">Name</th>
              <th scope="col">Value</th>
            </tr>
          </thead>
          <tbody>
            {values.map(([name, value]) => (
              <tr key={name}>
                <th scope="row">{name}</th>
                <td>{value}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </>
  );
}
