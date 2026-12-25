// The ladder dialog's pure parts: a cell layout of a program (a view of the stored tree, nothing about what a scan
// computes), the path scheme it shares with the server (`P.pw.<path>`), and the text-to-op step.
import { errText, type Node, type Op, type Program } from "./api";

export type CellKind = "contact" | "coil" | "timer" | "counter" | "compare" | "move" | "math" | "slot" | "unknown";

export interface Cell {
  /** `r2.1` element, `r2.1.0.3` element in a leg, `r2.s1` slot (docs/ladder.md "Editor and live view") */
  path: string;
  kind: CellKind;
  x: number;
  y: number;
  w: number;
  h: number;
  /** description, tag, address (a missing field omits its line); a box adds its operands */
  lines: string[];
  /** the variable or instance name, and the variable's address, for the aria label */
  tag: string;
  addr?: string;
  nc?: boolean;
  edge?: "p" | "n";
  mode?: "set" | "reset";
  /** boxes: input pins on the left, output pins on the right, and the heading */
  pins?: string[];
  outs?: string[];
  title?: string;
  /** the element whose power-out feeds this one; absent: the rail */
  from?: string;
  /** aria-label */
  label: string;
}
export interface Wire {
  x1: number;
  y1: number;
  x2: number;
  y2: number;
  /** the element whose power-out this wire carries; absent: the rail */
  from?: string;
}
export interface RungBox {
  index: number;
  label: string;
  y: number;
  h: number;
}
export interface Layout {
  width: number;
  height: number;
  /** x of the left and right rail */
  left: number;
  right: number;
  rungs: RungBox[];
  cells: Cell[];
  wires: Wire[];
}

export const CELL_W = 110;
// room for four 12px text lines above a box's top edge
export const TEXT_H = 60;
export const PIN_H = 26;
const ROW = TEXT_H + PIN_H;
const SLOT_W = 16;
const LEFT = 90;
const TOP = 16;
const RUNG_GAP = 10;
const MIN_W = 2 * CELL_W;
const MARGIN = 24;

/** The one place the path scheme lives: rung, the steps below it, and a slot index for a gap. */
export function pathOf(rung: number, steps: number[], slot?: number): string {
  return `r${rung}` + steps.map((s) => `.${s}`).join("") + (slot === undefined ? "" : `.s${slot}`);
}
export function parsePath(path: string): { rung: number; steps: number[]; slot?: number } {
  const m = /^r(\d+)((?:\.\d+)*)(?:\.s(\d+))?$/.exec(path);
  if (!m) throw new Error(`not a ladder path: ${path}`);
  const steps = (m[2] ?? "").split(".").filter(Boolean).map(Number);
  return m[3] === undefined ? { rung: Number(m[1]), steps } : { rung: Number(m[1]), steps, slot: Number(m[3]) };
}

type Series = Node[];
type Leaf = Exclude<Node, { parallel: unknown }>;
interface Shape {
  kind: CellKind;
  tag: string;
  detail: string[];
  nc?: boolean;
  edge?: "p" | "n";
  mode?: "set" | "reset";
  title?: string;
  pins?: string[];
  outs?: string[];
  /** the variable that carries description and address */
  v?: string;
}

function shape(n: Leaf): Shape {
  if ("contact" in n) return { kind: "contact", tag: n.contact, detail: [], nc: n.nc === true, edge: n.edge, v: n.contact };
  if ("coil" in n) return { kind: "coil", tag: n.coil, detail: [], mode: n.mode === "set" || n.mode === "reset" ? n.mode : undefined, v: n.coil };
  if ("timer" in n)
    return { kind: "timer", tag: n.instance, detail: [typeof n.preset_ms === "number" ? `PT ${n.preset_ms}ms` : `PT ${n.preset_ms}`], title: n.timer, pins: ["IN", "PT"], outs: ["Q", "ET"] };
  if ("counter" in n) {
    const down = n.counter === "CTD";
    return {
      kind: "counter",
      tag: n.instance,
      detail: [`PV ${n.preset}`, ...(n.reset ? [`${down ? "LD" : "R"} ${n.reset}`] : [])],
      title: n.counter,
      pins: down ? ["CD", "LD", "PV"] : ["CU", "R", "PV"],
      outs: ["Q", "CV"],
    };
  }
  if ("compare" in n) return { kind: "compare", tag: "", detail: [`${n.a} ${n.compare} ${n.b}`], title: n.compare, pins: ["IN1", "IN2"], outs: ["OUT"] };
  if ("move" in n) return { kind: "move", tag: n.to, detail: [`${n.move} → ${n.to}`], title: "MOVE", pins: ["IN"], outs: ["OUT"], v: n.to };
  if ("math" in n) return { kind: "math", tag: n.to, detail: [`${n.a} ${n.math} ${n.b} → ${n.to}`], title: n.math, pins: ["IN1", "IN2"], outs: ["OUT"], v: n.to };
  return { kind: "unknown", tag: "?", detail: [] }; // an element from a newer server
}

/** "Rung 2, contact start, normally open, address %IX0.0" */
export function ladderLabel(c: Pick<Cell, "path" | "kind" | "tag" | "addr" | "nc" | "edge" | "mode" | "title">): string {
  const { rung, steps, slot } = parsePath(c.path);
  const at = `Rung ${rung + 1}`;
  // a slot inside a branch names the branch and leg, so slots of different legs read differently
  const legs = Array.from({ length: Math.floor(steps.length / 2) }, (_, k) => `branch ${(steps[2 * k] ?? 0) + 1} leg ${(steps[2 * k + 1] ?? 0) + 1}`);
  if (c.kind === "slot") return [at, ...legs, slot === 0 ? "start of series" : `position ${slot}`].join(", ");
  const parts = [at, c.tag ? `${c.kind} ${c.tag}` : c.kind];
  if (c.kind === "contact") parts.push(c.edge === "p" ? "rising edge" : c.edge === "n" ? "falling edge" : c.nc ? "normally closed" : "normally open");
  if (c.mode) parts.push(c.mode);
  if (c.title) parts.push(c.title);
  if (c.addr) parts.push(`address ${c.addr}`);
  return parts.join(", ");
}

const rowsOf = (s: Shape) => Math.max(1, s.pins?.length ?? 0, s.outs?.length ?? 0);
const cellW = (n: Leaf) => (shape(n).pins ? 2 * CELL_W : CELL_W);

/** natural width of a series: a cell is one cell wide, a box two, a parallel as wide as its widest leg */
function natural(series: Series): number {
  return series.reduce((w, n) => w + ("parallel" in n ? Math.max(CELL_W, ...n.parallel.map(natural)) : cellW(n)), 0);
}

class Builder {
  cells: Cell[] = [];
  wires: Wire[] = [];
  private vars: Map<string, Program["vars"][number]>;
  constructor(p: Program, readonly right: number) {
    this.vars = new Map(p.vars.map((v) => [v.name, v]));
  }

  private slot(prefix: string, i: number, x: number, y: number) {
    const path = `${prefix}.s${i}`;
    this.cells.push({ path, kind: "slot", x: x - SLOT_W / 2, y, w: SLOT_W, h: ROW, lines: [], tag: "", label: ladderLabel({ path, kind: "slot", tag: "" }) });
  }

  private wire(x1: number, x2: number, row: number, from?: string) {
    if (x2 > x1) this.wires.push({ x1, y1: row, x2, y2: row, from });
  }

  /** Lay a series out from (x, y); `edge` right-aligns a tail coil and pads to it; `inset` pulls its end slots inside a leg so they never cover a slot at the branch edge. Returns height, end x and the last power. */
  series(s: Series, prefix: string, x: number, y: number, inFrom: string | undefined, edge?: number, inset = 0): { h: number; end: number; from?: string } {
    const row = y + TEXT_H + PIN_H / 2;
    let cx = x;
    let h = ROW;
    let from = inFrom;
    this.slot(prefix, 0, cx + inset, y);
    s.forEach((n, i) => {
      const path = `${prefix}.${i}`;
      const last = i === s.length - 1;
      const tail = last && edge !== undefined ? edge : undefined;
      if ("parallel" in n) {
        const w = tail === undefined ? Math.max(CELL_W, ...n.parallel.map(natural)) : Math.max(tail - cx, 0);
        let ly = y;
        const rows: number[] = [];
        n.parallel.forEach((leg, l) => {
          rows.push(ly + TEXT_H + PIN_H / 2);
          const r = this.series(leg, `${path}.${l}`, cx, ly, from, tail === undefined ? undefined : cx + w, inset + SLOT_W);
          this.wire(r.end, cx + w, ly + TEXT_H + PIN_H / 2, r.from);
          ly += r.h;
        });
        if (n.parallel.length === 0) this.wire(cx, cx + w, row, from);
        const a = rows[0] ?? row;
        const b = rows[rows.length - 1] ?? row;
        if (b > a) {
          this.wires.push({ x1: cx, y1: a, x2: cx, y2: b, from });
          this.wires.push({ x1: cx + w, y1: a, x2: cx + w, y2: b, from: path });
        }
        h = Math.max(h, ly - y);
        cx += w;
        from = path;
      } else {
        const sh = shape(n);
        const w = cellW(n);
        const x0 = tail !== undefined && sh.kind === "coil" ? Math.max(cx, tail - w) : cx;
        this.wire(cx, x0, row, from);
        const v = sh.v === undefined ? undefined : this.vars.get(sh.v);
        const lines = [v?.desc, sh.tag || undefined, v?.address, ...sh.detail].filter((t): t is string => !!t);
        const c: Cell = {
          path,
          kind: sh.kind,
          x: x0,
          y,
          w,
          h: TEXT_H + rowsOf(sh) * PIN_H,
          lines,
          tag: sh.tag,
          addr: v?.address,
          nc: sh.nc,
          edge: sh.edge,
          mode: sh.mode,
          pins: sh.pins,
          outs: sh.outs,
          title: sh.title,
          from,
          label: "",
        };
        c.label = ladderLabel(c);
        this.cells.push(c);
        h = Math.max(h, c.h);
        cx = x0 + w;
        from = path;
      }
      this.slot(prefix, i + 1, last ? cx - inset : cx, y);
    });
    return { h, end: cx, from };
  }
}

/** The drawing of a program: rails, one box per rung, one cell per element and slot, and the wires between them. */
export function layout(p: Program): Layout {
  const right = LEFT + Math.max(MIN_W, ...p.rungs.map(natural));
  const b = new Builder(p, right);
  const rungs: RungBox[] = [];
  let y = TOP;
  p.rungs.forEach((r, i) => {
    const res = b.series(r, `r${i}`, LEFT, y, undefined, right);
    b.wires.push(...(res.end < right ? [{ x1: res.end, y1: y + TEXT_H + PIN_H / 2, x2: right, y2: y + TEXT_H + PIN_H / 2, from: res.from }] : []));
    rungs.push({ index: i, label: `Rung ${String(i + 1).padStart(3, "0")}`, y, h: res.h });
    y += res.h + RUNG_GAP;
  });
  return { width: right + MARGIN, height: Math.max(y, TOP + ROW) + TOP - (p.rungs.length > 0 ? RUNG_GAP : 0), left: LEFT, right, rungs, cells: b.cells, wires: b.wires };
}

export interface LiveView {
  /** cells whose incoming wire is lit (the power-out of `Cell.from`, or the rail) */
  wireOn: Set<string>;
  /** power sources that are lit: element paths, and "" for the rail; a `Wire` is lit iff its `from ?? ""` is here */
  fromOn: Set<string>;
  contactTrue: Set<string>;
  coilLit: Set<string>;
  /** path -> "ET 3200 ms" or "CV 4" */
  values: Record<string, string>;
}

/** What to light for one plc block `block` in a run event's `ladder` map: set lookups over the paths, no evaluation. */
export function live(l: Layout, ladder: Record<string, number> | undefined, block: string): LiveView {
  const v: LiveView = { wireOn: new Set(), fromOn: new Set(), contactTrue: new Set(), coilLit: new Set(), values: {} };
  const key = (k: string) => ladder?.[`${block}.${k}`];
  // no key of this block (no run, no plc, another block): nothing is lit, not even the rail
  if (!ladder || !Object.keys(ladder).some((k) => k.startsWith(`${block}.`))) return v;
  const on = (from: string | undefined) => from === undefined || key(`pw.${from}`) === 1;
  const lit = (from: string | undefined) => {
    if (on(from)) v.fromOn.add(from ?? "");
    return on(from);
  };
  l.wires.forEach((w) => lit(w.from));
  for (const c of l.cells) {
    if (c.kind === "slot") continue;
    const fed = lit(c.from);
    lit(c.path); // its own power-out, for the lead on its right
    if (fed) v.wireOn.add(c.path);
    // an edge contact lights only on the scan it fires: its power-out, not its variable
    if (c.kind === "contact" && key(c.edge ? `pw.${c.path}` : c.tag) === 1) v.contactTrue.add(c.path);
    if (c.kind === "coil" && fed) v.coilLit.add(c.path);
    const m = c.kind === "timer" ? key(`${c.tag}.ET`) : c.kind === "counter" ? key(`${c.tag}.CV`) : undefined;
    if (m !== undefined) v.values[c.path] = c.kind === "timer" ? `ET ${m} ms` : `CV ${m}`;
  }
  return v;
}

export function setProgramOp(name: string, program: Program): Op {
  return { op: "set_program", name, program };
}

/** The dialog's Apply step: the op for the text, or why there is none. The server checks the program itself. */
export function parseProgram(name: string, text: string): { op: Op } | { error: string } {
  let v: unknown;
  try {
    v = JSON.parse(text);
  } catch (e) {
    return { error: `not valid JSON: ${errText(e)}` };
  }
  const o = v as { vars?: unknown; rungs?: unknown } | null;
  if (typeof o !== "object" || o === null || !Array.isArray(o.vars) || !Array.isArray(o.rungs))
    return { error: "a program is an object with `vars` and `rungs` lists" };
  if (!o.rungs.every(Array.isArray)) return { error: "each rung is a list of elements" };
  return { op: setProgramOp(name, o as Program) };
}

/** Force state per forcible variable of `block`: those with a `<block>.force.<v>` tag in the run; `m` is the run's tag values. */
export function forceOf(m: Record<string, number>, tags: string[], block: string): Record<string, { on: boolean; value: number }> {
  const pre = `${block}.force.`;
  return Object.fromEntries(
    tags.filter((t) => t.startsWith(pre)).map((t) => [t.slice(pre.length), { on: m[t] === 1, value: m[`${block}.forceval.${t.slice(pre.length)}`] ?? 0 }]),
  );
}

/** The force flag tags of `values` that are on. A flag has a `.forceval.` twin, so a user's own tag with `.force.` in its name is not one. */
export const forcedTags = (values: Record<string, number>): string[] =>
  Object.keys(values).filter((t) => t.includes(".force.") && values[t] === 1 && t.replace(".force.", ".forceval.") in values);

/** A click on a contact or coil: force `v` to the opposite of what it reads now (on a forced contact this flips the forced value). */
export const forceWrites = (block: string, v: string, current: number): Record<string, number> => ({
  [`${block}.force.${v}`]: 1,
  [`${block}.forceval.${v}`]: current ? 0 : 1,
});

/** A click on the `F`: release one force. */
export const clearWrites = (block: string, v: string): Record<string, number> => ({ [`${block}.force.${v}`]: 0 });

export const clearAllWrites = (block: string, vars: string[]): Record<string, number> =>
  Object.assign({}, ...vars.map((v) => clearWrites(block, v)));

export const importError = (file: string, msg: string): string => `${file} is outside the supported ladder subset: ${msg}`;
