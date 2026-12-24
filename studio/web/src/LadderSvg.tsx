import type { KeyboardEvent } from "react";
import type { Program } from "./api";
import { type Cell, layout, type LiveView, PIN_H, TEXT_H } from "./ladder";

const LINE = 12;
/** about what fits one cell at this font */
const MAX_CHARS = 16;
const cut = (t: string) => (t.length > MAX_CHARS ? `${t.slice(0, MAX_CHARS - 1)}…` : t);

/** Forcing a contact or coil while a run goes: which tags may be forced, which are, and the two gestures. */
export interface Force {
  forced: Record<string, { on: boolean; value: number }>;
  can: Set<string>;
  onClick(tag: string): void;
  onClear(tag: string): void;
}

const cls = (base: string, on: boolean | undefined) => (on ? `${base} on` : base);

function Symbol({ c, view, forced }: { c: Cell; view?: LiveView; forced?: boolean }) {
  const inOn = view?.wireOn.has(c.path);
  const outOn = view?.fromOn.has(c.path);
  const cx = c.x + c.w / 2;
  const cy = c.y + TEXT_H + PIN_H / 2;
  const lead = (a: number, b: number, on: boolean | undefined) => <line x1={a} y1={cy} x2={b} y2={cy} className={cls("lw", on)} />;
  const t = view?.contactTrue.has(c.path);
  const sym = (on: boolean | undefined) => (forced ? "sym forced" : cls("sym", on));
  if (c.kind === "contact")
    return (
      <g>
        {lead(c.x, cx - 8, inOn)}
        {lead(cx + 8, c.x + c.w, outOn)}
        <line x1={cx - 8} y1={cy - 11} x2={cx - 8} y2={cy + 11} className={sym(t)} />
        <line x1={cx + 8} y1={cy - 11} x2={cx + 8} y2={cy + 11} className={sym(t)} />
        {c.nc && <line x1={cx - 12} y1={cy + 12} x2={cx + 12} y2={cy - 12} className={sym(t)} />}
        {c.edge && (
          <text x={cx} y={cy + 4} textAnchor="middle" className="pin b">
            {c.edge.toUpperCase()}
          </text>
        )}
      </g>
    );
  if (c.kind === "coil")
    return (
      <g>
        <ellipse cx={cx} cy={cy} rx={9} ry={11} className={cls("coilbody", view?.coilLit.has(c.path))} />
        {lead(c.x, cx - 14, inOn)}
        {lead(cx + 14, c.x + c.w, outOn)}
        <path d={`M ${cx - 8} ${cy - 11} Q ${cx - 18} ${cy} ${cx - 8} ${cy + 11}`} className={sym(false)} fill="none" />
        <path d={`M ${cx + 8} ${cy - 11} Q ${cx + 18} ${cy} ${cx + 8} ${cy + 11}`} className={sym(false)} fill="none" />
        {c.mode && (
          <text x={cx} y={cy + 4} textAnchor="middle" className="pin">
            {c.mode === "set" ? "S" : "R"}
          </text>
        )}
      </g>
    );
  // boxes: pins on the left edge, outputs on the right, the heading on top
  const ins = c.pins ?? [];
  const outs = c.outs ?? [];
  const x0 = c.x + 14;
  const x1 = c.x + c.w - 14;
  const y0 = c.y + TEXT_H + 2;
  const row = (i: number) => c.y + TEXT_H + i * PIN_H + PIN_H / 2;
  return (
    <g>
      <rect x={x0} y={y0} width={x1 - x0} height={c.h - TEXT_H - 4} className="box" />
      {c.title && (
        <text x={(x0 + x1) / 2} y={row(0) + 4} textAnchor="middle" className="pin b">
          {c.title}
        </text>
      )}
      {lead(c.x, x0, inOn)}
      {lead(x1, c.x + c.w, outOn)}
      {ins.map((p, i) => (
        <text key={`i${p}`} x={x0 + 4} y={row(i) + 4} className="pin">
          {p}
        </text>
      ))}
      {outs.map((p, i) => (
        <text key={`o${p}`} x={x1 - 4} y={row(i) + 4} textAnchor="end" className="pin">
          {p}
        </text>
      ))}
    </g>
  );
}

/** A program drawn as a ladder diagram: both rails, numbered rungs, element symbols, vertical connectors for parallels. */
export function LadderSvg({ program, view, selected, slots, onSelect, force }: { program: Program; view?: LiveView; force?: Force; selected?: Set<string>; slots?: Set<string>; onSelect?(path: string): void }) {
  const l = layout(program);
  const bottom = l.height - 8;
  const isInput = (tag: string) => !!program.vars.find((v) => v.name === tag)?.address?.startsWith("%I");
  return (
    <svg className="rungs" role={force ? "group" : "img"} aria-label="Ladder diagram" width={l.width} height={l.height} viewBox={`0 0 ${l.width} ${l.height}`}>
      <line x1={l.left} y1={8} x2={l.left} y2={bottom} className="rail" />
      <line x1={l.right} y1={8} x2={l.right} y2={bottom} className="rail" />
      {l.rungs.map((r) => (
        <text key={r.index} x={4} y={r.y + TEXT_H + PIN_H / 2 + 4} className="rungno">
          {r.label}
        </text>
      ))}
      {l.wires.map((w, k) => (
        <line key={k} x1={w.x1} y1={w.y1} x2={w.x2} y2={w.y2} className={cls("lw", view?.fromOn.has(w.from ?? ""))} />
      ))}
      {l.cells
        .filter((c) => c.kind !== "slot")
        .map((c) => (
          <g key={c.path} id={`ld-${c.path}`} role={force ? "group" : "img"} aria-label={c.label} data-path={c.path} aria-selected={selected?.has(c.path) || undefined} onClick={onSelect && (() => onSelect(c.path))}>
            {onSelect && <rect x={c.x} y={c.y} width={c.w} height={c.h} className="hit" />}
            {selected?.has(c.path) && <rect x={c.x + 4} y={c.y + 2} width={c.w - 8} height={c.h - 4} className="selbox" />}
            {c.lines.map((t, i) => (
              <text key={i} x={Math.min(c.x + c.w / 2, l.right - 6 - cut(t).length * 3)} y={c.y + 12 + i * LINE} textAnchor="middle" className={i === 0 && c.lines.length > 2 ? "desc" : "tx"}>
                {t.length > MAX_CHARS && <title>{t}</title>}
                {cut(t)}
              </text>
            ))}
            {view?.values[c.path] && (
              <text x={c.x + c.w / 2} y={c.y + 12 + c.lines.length * LINE} textAnchor="middle" className="tx live">
                {view.values[c.path]}
              </text>
            )}
            <Symbol c={c} view={view} forced={forcible(c) && force?.forced[c.tag]?.on} />
            {forcible(c) && force?.can.has(c.tag) && <ForceMark c={c} force={force} keeps={!isInput(c.tag)} />}
          </g>
        ))}
      {onSelect &&
        l.cells
          .filter((c) => c.kind === "slot" && slots?.has(c.path))
          .map((c) => (
            <g key={c.path} id={`ld-${c.path}`} role="img" aria-label={c.label} data-path={c.path} aria-selected={selected?.has(c.path) || undefined} onClick={() => onSelect(c.path)}>
              <rect x={c.x} y={c.y + TEXT_H + 2} width={c.w} height={PIN_H - 4} className={selected?.has(c.path) ? "slotbox selbox" : "slotbox"} />
            </g>
          ))}
    </svg>
  );
}

const forcible = (c: Cell) => c.kind === "contact" || c.kind === "coil";

/** Enter and Space do what a click does, and do not reach the ladder editor's own keys. */
const press = (act: (from: SVGElement) => void) => (e: KeyboardEvent<SVGElement>) => {
  if ((e.key !== "Enter" && e.key !== " ") || e.ctrlKey || e.metaKey || e.altKey) return;
  e.preventDefault();
  e.stopPropagation();
  if (!e.repeat) act(e.currentTarget);
};

/** The click target over a contact or coil during a run: toggles a force, and the `F` that releases it. `keeps`: not an input, so a release may leave the forced value. */
function ForceMark({ c, force, keeps }: { c: Cell; force: Force; keeps: boolean }) {
  const tag = c.tag;
  const f = force.forced[tag];
  const cy = c.y + TEXT_H + PIN_H / 2;
  return (
    <>
      <rect x={c.x} y={c.y + TEXT_H} width={c.w} height={PIN_H} className="hit forcehit" role="button" tabIndex={0} aria-label={`Force ${tag}: ${f?.on ? `forced to ${f.value}` : "not forced"}`} onClick={(e) => (e.stopPropagation(), force.onClick(tag))} onKeyDown={press(() => force.onClick(tag))}>
        <title>{f?.on ? `Forced to ${f.value}: click to flip it` : `Click to force ${tag}`}</title>
      </rect>
      {/* the F goes away with the force, so the keyboard focus moves back to the contact or coil first */}
      {f?.on && (
        <g className="fmark" role="button" tabIndex={0} aria-label={`Release force on ${tag}`} onClick={(e) => (e.stopPropagation(), force.onClear(tag))} onKeyDown={press((el) => ((el.previousElementSibling as SVGElement).focus(), force.onClear(tag)))}>
          <title>{keeps ? "Release the force. A set or reset bit, or a bit that no rung writes, keeps this value." : "Release the force"}</title>
          <rect x={c.x + c.w / 2 + 10} y={cy - 24} width={14} height={16} rx={2} className="fbox" />
          <text x={c.x + c.w / 2 + 17} y={cy - 12} textAnchor="middle">
            F
          </text>
        </g>
      )}
    </>
  );
}
