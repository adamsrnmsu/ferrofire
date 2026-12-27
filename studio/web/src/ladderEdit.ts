// The ladder editor's pure parts: every gesture is `Program -> Program` (or `{error}` when refused), keyed by the path
// scheme of ladder.ts. `mirrorCheck` copies the server's rules (src/model/diagram/ladder.rs) so the editor never
// writes a program the server would refuse on purpose; the server stays the authority.
import type { LadderVar, Node, Operand, Program } from "./api";
import { parsePath, pathOf } from "./ladder";

export type Edited = Program | { error: string };
type Par = { parallel: Node[][] };
type Series = Node[];
const isPar = (n: Node): n is Par => "parallel" in n;
const hasCoil = (n: Node): boolean => (isPar(n) ? n.parallel.some((l) => l.some(hasCoil)) : "coil" in n);

class Refused extends Error {}
const fail = (m: string): never => {
  throw new Refused(m);
};

// ---- the courtesy checker -----------------------------------------------------------------------------------------

const ID = /^[a-z][a-z0-9_]*$/;
export const OPS = ["<", "<=", ">", ">=", "==", "!="];
const MATH = ["ADD", "SUB", "MUL", "DIV"];

/** `%IX0.0`-`%IX127.7`, `%IW0`-`%IW1023`, `%ID` likewise, and the same for Q and M: the letter I, Q or M, or undefined when unsupported. */
function placeOf(a: string): "I" | "Q" | "M" | undefined {
  const m = /^%([IQM])([XWD])(.*)$/.exec(a);
  if (!m) return undefined;
  const num = (s: string, max: number) => /^\d+$/.test(s) && Number(s) <= max;
  const [, k, size, tail] = m as unknown as [string, "I" | "Q" | "M", string, string];
  const [byte, bit] = tail.split(".");
  return (size === "X" ? tail.includes(".") && num(byte ?? "", 127) && num(bit ?? "", 7) : num(tail, 1023)) ? k : undefined;
}
type VarType = LadderVar["type"];
const sizeLetter = (t: VarType) => (t === "BOOL" ? "X" : t === "INT" ? "W" : "D");
/** The type as the server's messages spell it (`Real`). */
const typeName = (t: VarType) => `${t[0]}${t.slice(1).toLowerCase()}`;
const initFits = (t: VarType, x: number) =>
  t === "BOOL" ? x === 0 || x === 1 : t === "INT" ? Number.isInteger(x) && x >= -32768 && x <= 32767 : Number.isFinite(x);
const flat = (s: Series): Node[] => s.flatMap((n) => (isPar(n) ? n.parallel.flatMap(flat) : [n]));

/** What the server's check would refuse in `p`, plus the shape rules of the textbook editor. Empty: nothing found. */
export function mirrorCheck(p: Program): string[] {
  const out: string[] = [];
  const names = new Set<string>();
  for (const v of p.vars) {
    const e = (m: string) => out.push(`variable \`${v.name}\`: ${m}`);
    if (!ID.test(v.name)) e("name must match [a-z][a-z0-9_]*");
    else if (names.has(v.name)) e("declared twice");
    else if (v.name === "pw") e("`pw` is reserved for the live power keys");
    names.add(v.name);
    if (v.address !== undefined) {
      if (placeOf(v.address) === undefined) e(`address \`${v.address}\` is not supported (use %IX, %QX, %IW, %QW, %ID, %QD, %MX, %MW or %MD in range)`);
      else if (v.address[2] !== sizeLetter(v.type)) e(`address \`${v.address}\` does not fit type ${typeName(v.type)} (X is BOOL, W is INT, D is REAL or TIME)`);
    }
    if (v.init !== undefined && !initFits(v.type, v.init))
      e(`init ${v.init} is not a valid ${typeName(v.type)} (BOOL 0 or 1, INT a whole number in -32768..32767, REAL and TIME finite)`);
  }
  const inputs = new Set(p.vars.filter((v) => v.address !== undefined && placeOf(v.address) === "I").map((v) => v.name));
  const inst = new Map<string, boolean>();
  p.rungs.forEach((r, i) =>
    flat(r).forEach((n) => {
      const name = "timer" in n ? n.instance : "counter" in n ? n.instance : undefined;
      if (name === undefined) return;
      if (name === "pw") out.push(`Rung ${i + 1}: instance name \`pw\` is reserved for the live power keys`);
      else if (!ID.test(name) || names.has(name) || inst.has(name)) out.push(`Rung ${i + 1}: instance name \`${name}\` is invalid or already used`);
      inst.set(name, "timer" in n);
    }),
  );
  const read = (n: string): string | undefined => {
    const [i, m] = n.split(".", 2);
    const member = m !== undefined && inst.has(i ?? "") && (inst.get(i ?? "") ? ["Q", "ET"] : ["Q", "CV"]).includes(m);
    return names.has(n) || member ? undefined : `\`${n}\` is not a variable of this program`;
  };
  const write = (n: string) => (inputs.has(n) ? `\`${n}\` is an input (%I) and cannot be written` : names.has(n) ? undefined : read(n) && `\`${n}\` is not a variable of this program`);
  const finite = (x: number) => (Number.isFinite(x) ? undefined : `${x} is not a finite number`);
  const operand = (o: Operand) => (typeof o === "number" ? finite(o) : read(o));
  const typed = (type: VarType) => new Set(p.vars.filter((v) => v.type === type).map((v) => v.name));
  const times = typed("TIME");
  const ints = typed("INT");
  /** a number, or a variable of `of`, which `want` names in the complaint */
  const preset = (o: Operand, of: Set<string>, want: string) => {
    if (typeof o === "number") return finite(o);
    if (!names.has(o)) return `\`${o}\` is not a variable of this program`;
    return of.has(o) ? undefined : `preset \`${o}\` must be ${want} variable`;
  };
  const node = (n: Node): (string | undefined)[] => {
    if ("contact" in n) return [read(n.contact)];
    if ("coil" in n) return [write(n.coil)];
    if ("timer" in n) return [preset(n.preset_ms, times, "a TIME")];
    if ("counter" in n) {
      const x = n.preset;
      const range = typeof x === "number" && Number.isFinite(x) && !(Number.isInteger(x) && x >= 0 && x <= 32767);
      return [preset(x, ints, "an INT"), range ? `counter preset ${x} must be a whole number in 0..32767` : undefined, n.reset === undefined ? undefined : read(n.reset)];
    }
    if ("compare" in n) return [OPS.includes(n.compare) ? undefined : `compare \`${n.compare}\` is not one of ${OPS.join(" ")}`, operand(n.a), operand(n.b)];
    if ("move" in n) return [operand(n.move), write(n.to)];
    if ("math" in n) return [MATH.includes(n.math) ? undefined : `math \`${n.math}\` is not one of ${MATH.join(" ")}`, operand(n.a), operand(n.b), write(n.to)];
    return [];
  };
  const series = (s: Series, at: string) =>
    s.forEach((n, i) => {
      if (isPar(n)) n.parallel.forEach((leg) => series(leg, at));
      else node(n).forEach((m) => m && out.push(`${at}: ${m}`));
      if (i < s.length - 1 && hasCoil(n)) out.push(`${at}: nothing can follow a coil (a coil ends its rung or branch)`);
    });
  p.rungs.forEach((r, i) => series(r, `Rung ${i + 1}`));
  return out;
}

/** Run a gesture; a program that gains a complaint `p` did not have is refused with that complaint. Complaints equal in
 * full are matched first; the rest without the rung number, so a rung added or removed above an old one is not new. */
export function gesture(p: Program, f: () => Program): Edited {
  try {
    const q = f();
    const bare = (c: string) => c.replace(/^Rung \d+: /, "");
    /** The complaints of `from` that no complaint of `old` accounts for, one for one. */
    const unmatched = (from: string[], old: string[], key: (c: string) => string) => {
      const left = old.map(key);
      const rest = from.filter((c) => {
        const i = left.indexOf(key(c));
        if (i >= 0) left.splice(i, 1);
        return i < 0;
      });
      return { rest, left };
    };
    const full = unmatched(mirrorCheck(q), mirrorCheck(p), (c) => c);
    const added = unmatched(full.rest, full.left.map(bare), bare).rest;
    return added[0] === undefined ? q : { error: added[0] };
  } catch (e) {
    if (e instanceof Refused) return { error: e.message };
    throw e;
  }
}

// ---- tree plumbing --------------------------------------------------------------------------------------------------

function parse(path: string) {
  try {
    return parsePath(path);
  } catch {
    return fail(`not a ladder path: ${path}`);
  }
}
/** An element path: the series that holds it (as leg steps) and its index. */
function elementAt(path: string) {
  const q = parse(path);
  if (q.slot !== undefined || q.steps.length % 2 === 0) fail("select an element");
  return { rung: q.rung, pairs: q.steps.slice(0, -1), i: q.steps[q.steps.length - 1] ?? 0 };
}
/** A slot path: the series and the gap index. */
function slotAt(path: string) {
  const q = parse(path);
  if (q.slot === undefined) fail("select a gap between elements");
  return { rung: q.rung, pairs: q.steps, i: q.slot ?? 0 };
}

function down(s: Series, pairs: number[], f: (s: Series) => Series): Series {
  if (pairs.length === 0) return f(s);
  const [e = 0, l = 0, ...rest] = pairs;
  const n = s[e];
  if (n === undefined || !isPar(n) || n.parallel[l] === undefined) return fail("no such place in the program");
  return s.map((x, i) => (i === e ? { parallel: n.parallel.map((leg, j) => (j === l ? down(leg, rest, f) : leg)) } : x));
}
function inSeries(p: Program, rung: number, pairs: number[], f: (s: Series) => Series): Program {
  if (p.rungs[rung] === undefined) fail(`there is no rung ${rung + 1}`);
  return { ...p, rungs: p.rungs.map((r, i) => (i === rung ? down(r, pairs, f) : r)) };
}
function seriesOf(p: Program, rung: number, pairs: number[]): Series {
  let got: Series = [];
  inSeries(p, rung, pairs, (s) => ((got = s), s));
  return got;
}
/** The series element a path names; `undefined` when there is none. */
function leafAt(p: Program, path: string): Node | undefined {
  const w = elementAt(path);
  return seriesOf(p, w.rung, w.pairs)[w.i];
}

/** Whether a slot may be offered: nothing is inserted after a coil. */
export function slotOffered(p: Program, slot: string): boolean {
  try {
    const w = slotAt(slot);
    const before = seriesOf(p, w.rung, w.pairs)[w.i - 1];
    return before === undefined || !hasCoil(before);
  } catch {
    return false;
  }
}

// ---- gestures -----------------------------------------------------------------------------------------------------

export function insertAt(p: Program, slot: string, el: Node): Edited {
  return gesture(p, () => {
    const w = slotAt(slot);
    return inSeries(p, w.rung, w.pairs, (s) => (w.i > s.length ? fail("no such gap") : [...s.slice(0, w.i), el, ...s.slice(w.i)]));
  });
}

export function insertAfter(p: Program, path: string, el: Node): Edited {
  const q = parse(path);
  if (q.slot !== undefined) return insertAt(p, path, el);
  return gesture(p, () => {
    const w = elementAt(path);
    return inSeries(p, w.rung, w.pairs, (s) => [...s.slice(0, w.i + 1), el, ...s.slice(w.i + 1)]);
  });
}

/** Wrap the contiguous elements from `from` to `to` (one series, either order) in a parallel with an empty second leg. */
export function branch(p: Program, from: string, to: string): Edited {
  return gesture(p, () => {
    const a = elementAt(from);
    const b = elementAt(to);
    if (a.rung !== b.rung || a.pairs.join() !== b.pairs.join()) fail("select elements of the same series");
    const [lo, hi] = [Math.min(a.i, b.i), Math.max(a.i, b.i)];
    return inSeries(p, a.rung, a.pairs, (s) => (s[hi] === undefined ? fail("no such element") : [...s.slice(0, lo), { parallel: [s.slice(lo, hi + 1), []] }, ...s.slice(hi + 1)]));
  });
}

/** The path of the innermost parallel around a selection (an element or slot inside a leg), or of the parallel itself. */
export function parallelOf(path: string): string | undefined {
  const q = parse(path);
  const pairs = q.slot !== undefined ? q.steps : q.steps.slice(0, -1);
  return pairs.length >= 2 ? pathOf(q.rung, pairs.slice(0, -1)) : undefined;
}

export function addLeg(p: Program, path: string): Edited {
  return gesture(p, () => {
    const q = parse(path);
    const host = parallelOf(path) ?? (q.slot === undefined && q.steps.length === 1 ? path : fail("select an element inside a branch"));
    const h = parse(host);
    const e = h.steps[h.steps.length - 1] ?? 0;
    return inSeries(p, h.rung, h.steps.slice(0, -1), (s) => {
      const n = s[e];
      return n !== undefined && isPar(n) ? s.map((x, i) => (i === e ? { parallel: [...n.parallel, []] } : x)) : fail("select an element inside a branch");
    });
  });
}

/** Remove the element, or the empty leg a slot belongs to; a leg left empty goes, and a parallel with one leg left flattens. */
function removeIn(s: Series, steps: number[]): Series {
  const [e = 0, l = 0, ...rest] = steps;
  const n = s[e];
  if (n === undefined) return fail("nothing to delete here");
  if (steps.length === 1) return s.filter((_, i) => i !== e);
  if (!isPar(n) || n.parallel[l] === undefined) return fail("nothing to delete here");
  const leg = steps.length === 2 ? [] : removeIn(n.parallel[l], rest);
  if (leg.length > 0) return s.map((x, i) => (i === e ? { parallel: n.parallel.map((g, j) => (j === l ? leg : g)) } : x));
  const legs = n.parallel.filter((_, j) => j !== l);
  return legs.length > 1 ? s.map((x, i) => (i === e ? { parallel: legs } : x)) : [...s.slice(0, e), ...(legs[0] ?? []), ...s.slice(e + 1)];
}

export function remove(p: Program, path: string): Edited {
  return gesture(p, () => {
    const q = parse(path);
    const steps = q.steps;
    if (q.slot !== undefined && (steps.length < 2 || seriesOf(p, q.rung, steps).length > 0)) fail("nothing to delete here");
    if (q.slot === undefined && steps.length % 2 === 0) fail("select an element");
    if (p.rungs[q.rung] === undefined) fail(`there is no rung ${q.rung + 1}`);
    return { ...p, rungs: p.rungs.map((r, i) => (i === q.rung ? removeIn(r, steps) : r)) };
  });
}

/** A rung after `after` (-1: first). */
export function addRung(p: Program, after: number): Program {
  const at = Math.min(Math.max(after + 1, 0), p.rungs.length);
  return { ...p, rungs: [...p.rungs.slice(0, at), [], ...p.rungs.slice(at)] };
}

/** Delete a rung; the last one is replaced by an empty placeholder so a program is never undrawable. */
export function removeRung(p: Program, i: number): Edited {
  return gesture(p, () => {
    const rungs = p.rungs.filter((_, j) => j !== i);
    return { ...p, rungs: rungs.length === 0 ? [[]] : rungs };
  });
}

export function moveRung(p: Program, i: number, dir: -1 | 1): Program {
  const j = i + dir;
  if (p.rungs[i] === undefined || p.rungs[j] === undefined) return p;
  const rungs = [...p.rungs];
  [rungs[i], rungs[j]] = [rungs[j] as Node[], rungs[i] as Node[]];
  return { ...p, rungs };
}

function updateLeaf(p: Program, path: string, f: (n: Node) => Node): Program {
  const w = elementAt(path);
  return inSeries(p, w.rung, w.pairs, (s) => (s[w.i] === undefined ? fail("no such element") : s.map((n, i) => (i === w.i ? f(n) : n))));
}

/** A timer or counter takes a number or a variable name (a numeric string is a number). */
export function setPreset(p: Program, path: string, v: number | string): Edited {
  return gesture(p, () =>
    updateLeaf(p, path, (n) => {
      if (!("timer" in n || "counter" in n)) return fail("this element has no preset");
      if (typeof v === "string" && v.trim() === "") fail("timer" in n ? "a timer preset is a number or a TIME variable name" : "a counter preset is a number or an INT variable name");
      const x = Number.isFinite(Number(v)) ? Number(v) : v;
      return "timer" in n ? { ...n, preset_ms: x } : { ...n, preset: x };
    }),
  );
}

const FIELDS: Record<string, string[]> = {
  contact: ["contact", "edge"],
  coil: ["coil"],
  counter: ["reset"],
  compare: ["compare", "a", "b"],
  move: ["move", "to"],
  math: ["math", "a", "b", "to"],
};
const OPERANDS = ["a", "b", "move"];

/** Set one field of a compare, move, math, counter (`reset`), contact or coil; a numeric string in an operand slot is a number. */
export function setOperand(p: Program, path: string, field: string, v: string | number): Edited {
  return gesture(p, () =>
    updateLeaf(p, path, (n) => {
      const kind = Object.keys(n).find((k) => k in FIELDS);
      if (kind === undefined || !(FIELDS[kind] ?? []).includes(field)) return fail(`this element has no field \`${field}\``);
      if (OPERANDS.includes(field)) {
        if (typeof v === "string" && v.trim() === "") fail("an operand is a variable name or a number");
        v = typeof v === "string" && Number.isFinite(Number(v)) ? Number(v) : v;
      }
      if (field === "reset" && v === "") {
        const { reset: _gone, ...rest } = n as Extract<Node, { counter: string }>;
        return rest;
      }
      if (field === "edge") {
        const { edge: _e, ...rest } = n as Extract<Node, { contact: string }>;
        const { nc: _nc, ...plain } = rest; // an edge contact is never nc
        return (v === "p" || v === "n" ? { ...plain, edge: v } : rest) as Node;
      }
      return { ...n, [field]: v } as Node;
    }),
  );
}

export function addVar(p: Program, v: LadderVar): Edited {
  return gesture(p, () => ({ ...p, vars: [...p.vars, v] }));
}

// ---- proposals ----------------------------------------------------------------------------------------------------

/** The next free `%IX`/`%QX` (BOOL, byte.bit), `%IW`/`%QW` (INT) or `%ID`/`%QD` (REAL, TIME) address; empty when full. */
export function proposeAddress(p: Program, ty: VarType, dir: "in" | "out"): string {
  const used = new Set(p.vars.map((v) => v.address));
  const prefix = `%${dir === "in" ? "I" : "Q"}${sizeLetter(ty)}`;
  for (let n = 0; n <= 1023; n++) {
    const a = ty === "BOOL" ? `${prefix}${n >> 3}.${n & 7}` : `${prefix}${n}`;
    if (!used.has(a)) return a;
  }
  return "";
}

export interface Suggestion {
  /** what goes into the element */
  name: string;
  /** what the list shows */
  label: string;
}

/** Variables (and, for reads, timer and counter members) whose name, address or description contains `q`. */
export function suggest(p: Program, role: "contact" | "coil" | "dest", q: string): Suggestion[] {
  const needle = q.toLowerCase();
  const hit = (...t: (string | undefined)[]) => t.some((x) => x?.toLowerCase().includes(needle));
  const out: Suggestion[] = p.vars
    .filter((v) => (role === "contact" || (v.address ?? "").slice(0, 2) !== "%I") && hit(v.name, v.address, v.desc))
    .map((v) => ({ name: v.name, label: [v.name, v.address, v.desc].filter(Boolean).join("  ") }));
  if (role === "contact")
    for (const n of p.rungs.flatMap(flat))
      if ("timer" in n || "counter" in n)
        for (const m of "timer" in n ? ["Q", "ET"] : ["Q", "CV"]) if (hit(`${n.instance}.${m}`)) out.push({ name: `${n.instance}.${m}`, label: `${n.instance}.${m}` });
  return out;
}

export type Tool = "no" | "nc" | "coil" | "set" | "reset" | "TON" | "TOF" | "TP" | "CTU" | "CTD" | "compare" | "move" | "math";
/** The tools that name a variable (the others build from defaults). */
export const needsTag = (t: Tool) => !["TON", "TOF", "TP", "CTU", "CTD"].includes(t);
export const roleOf = (t: Tool): "contact" | "coil" | "dest" => (t === "no" || t === "nc" || t === "compare" ? "contact" : t === "move" || t === "math" ? "dest" : "coil");

function fresh(p: Program, prefix: string): string {
  const used = new Set([...p.vars.map((v) => v.name), ...p.rungs.flatMap(flat).flatMap((n) => ("timer" in n || "counter" in n ? [n.instance] : []))]);
  let i = 1;
  while (used.has(`${prefix}${i}`)) i++;
  return `${prefix}${i}`;
}

/** The element a toolbar button inserts; `tag` is the variable the picker chose. */
export function blank(p: Program, tool: Tool, tag = ""): Node {
  switch (tool) {
    case "no": return { contact: tag };
    case "nc": return { contact: tag, nc: true };
    case "coil": return { coil: tag };
    case "set": return { coil: tag, mode: "set" };
    case "reset": return { coil: tag, mode: "reset" };
    case "TON": case "TOF": case "TP": return { timer: tool, instance: fresh(p, "t"), preset_ms: 1000 };
    case "CTU": case "CTD": return { counter: tool, instance: fresh(p, "c"), preset: 10 };
    case "compare": return { compare: ">", a: tag, b: 0 };
    case "move": return { move: 0, to: tag };
    case "math": return { math: "ADD", a: 0, b: 0, to: tag };
  }
}

export { leafAt };
