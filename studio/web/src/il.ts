// The ladder's rungs as Instruction List text: the printer and the parser (docs/ladder.md, Instruction List). The
// parser only builds the tree; what the server would refuse in it is `mirrorCheck`'s job, run by `checkIl`.
import type { Node, Operand, Program } from "./api";
import { gesture } from "./ladderEdit";

type Contact = Extract<Node, { contact: string }>;
type Box = Exclude<Node, Contact | { compare: string } | { parallel: Node[][] }>;
/** A variable or instance name in the text: where it stands, for a check complaint that quotes it. */
export interface Mark { rung: number; line: number; column: number; name: string; write: boolean }

const COMPARE: Record<string, string> = { GT: ">", GE: ">=", EQ: "==", NE: "!=", LT: "<", LE: "<=" };
const MATH = ["ADD", "SUB", "MUL", "DIV"];
const isNumber = (t: string) => Number.isFinite(Number(t));
/** Whether `t` reads back as a name: one token that is neither a number nor a `T#` literal. */
const isName = (t: string) => typeof t === "string" && /^[^\s(),]+$/.test(t) && !t.includes(":=") && !isNumber(t) && !/^T#/i.test(t);

class Bad extends Error {}
const bad = (m: string): never => {
  throw new Bad(m);
};
function attempt<T>(f: () => T): T | { error: string } {
  try {
    return f();
  } catch (e) {
    if (e instanceof Bad) return { error: e.message };
    throw e;
  }
}

// ---- printer --------------------------------------------------------------------------------------------------------

const name = (n: string) => (isName(n) ? n : bad(`the name ${JSON.stringify(n)} would not read back`));
const operand = (o: Operand) => (typeof o !== "number" ? name(o) : Number.isFinite(o) ? String(o) : bad(`${o} is not a finite number`));
const contact = (n: Contact, op: "LD" | "AND" | "OR") => {
  if (n.nc && n.edge) bad(`\`${n.contact}\` is both NC and an edge contact`);
  return `${op}${n.nc ? "N" : ""} ${name(n.contact)}${n.edge ? (n.edge === "p" ? " R_EDGE" : " F_EDGE") : ""}`;
};

function box(n: Box): string {
  if ("coil" in n) return `${n.mode === "set" ? "S" : n.mode === "reset" ? "R" : "ST"} ${name(n.coil)}`;
  if ("move" in n) return `MOVE ${operand(n.move)}, ${name(n.to)}`;
  if ("math" in n) return `${MATH.includes(n.math) ? n.math : bad(`math \`${n.math}\` is not known`)} ${operand(n.a)}, ${operand(n.b)}, ${name(n.to)}`;
  if ("timer" in n) {
    const pt = typeof n.preset_ms === "number" ? `T#${operand(n.preset_ms)}ms` : name(n.preset_ms);
    return `CAL ${n.timer} ${name(n.instance)}(PT := ${pt})`;
  }
  const reset = n.reset === undefined ? "" : `, ${n.counter === "CTU" ? "R" : "LD"} := ${name(n.reset)}`;
  return `CAL ${n.counter} ${name(n.instance)}(PV := ${operand(n.preset)}${reset})`;
}

/** The inside of a rung or of a pair of parentheses. */
function printGroup(s: Node[], out: string[]) {
  s.forEach((n, i) => {
    const first = i === 0;
    if ("parallel" in n) {
      if (!first) out.push("AND(");
      printParallel(n.parallel, out);
      if (!first) out.push(")");
    } else if ("contact" in n) out.push(contact(n, first ? "LD" : "AND"));
    else if ("compare" in n) {
      const op = Object.keys(COMPARE).find((k) => COMPARE[k] === n.compare) ?? bad(`compare \`${n.compare}\` is not known`);
      out.push(`${first ? "LD" : "AND("} ${operand(n.a)}`, `${op} ${operand(n.b)}`);
      if (!first) out.push(")");
    } else out.push(box(n));
  });
}

/** A parallel at the start of its group. */
function printParallel(legs: Node[][], out: string[]) {
  const [head, ...rest] = legs;
  if (head === undefined || rest.length === 0) bad("a parallel needs two legs or more");
  else if (head.length === 0) out.push("LD( )");
  else if (head.length === 1 && "parallel" in head[0]!) {
    // inline, the OR lines of the two parallels would make one parallel
    out.push("LD(");
    printGroup(head, out);
    out.push(")");
  } else printGroup(head, out);
  for (const leg of rest) {
    const [n] = leg;
    if (n === undefined) out.push("OR( )");
    else if (leg.length === 1 && "contact" in n) out.push(contact(n, "OR"));
    else {
      out.push("OR(");
      printGroup(leg, out);
      out.push(")");
    }
  }
}

export function printIl(rungs: Node[][]): { text: string } | { error: string } {
  const out: string[] = [];
  let i = 0;
  const r = attempt(() => {
    for (; i < rungs.length; i++) {
      out.push("RUNG");
      printGroup(rungs[i]!, out);
    }
    return { text: out.join("\n") };
  });
  return "error" in r ? { error: `rung ${i + 1}: ${r.error}` } : r;
}

// ---- parser ---------------------------------------------------------------------------------------------------------

interface Tok { t: string; line: number; column: number }
interface Group {
  series: Node[];
  /** an instruction was read */
  started: boolean;
  /** the series is one parallel that an `OR` of this group made, and nothing came after it: the next `OR` adds a leg */
  or: boolean;
  /** the operand of a plain `LD` that is the last instruction: the left side of a compare */
  ld?: Tok | undefined;
  opener?: Tok & { kind: string };
}
const group = (opener?: Group["opener"]): Group => ({ series: [], started: false, or: false, ...(opener && { opener }) });
const failAt = (at: Tok, m: string): never => bad(`line ${at.line}, column ${at.column}: ${m}`);

function addLeg(g: Group, leg: Node[]) {
  if (g.or) (g.series[0] as { parallel: Node[][] }).parallel.push(leg);
  else g.series = [{ parallel: [g.series, leg] }];
  g.or = true;
}
/** No compare follows: a number after `LD` was not a left side. */
function settle(g: Group) {
  if (g.ld && isNumber(g.ld.t)) failAt(g.ld, "a number where a variable is needed");
  g.ld = undefined;
}

export function parseIl(text: string): { rungs: Node[][]; marks: Mark[]; starts: number[] } | { error: string } {
  const rungs: Node[][] = [];
  const marks: Mark[] = [];
  /** the first line of each rung */
  const starts: number[] = [];
  let stack = [group()];
  const top = () => stack[stack.length - 1]!;

  let toks: Tok[] = [];
  let at = 0;
  let end: Tok = { t: "", line: 1, column: 1 };
  const peek = () => toks[at]?.t.toUpperCase();
  const next = (what: string) => toks[at++] ?? failAt(end, `missing ${what}`);
  const expect = (t: string) => {
    const got = next(`\`${t}\``);
    if (got.t !== t) failAt(got, `expected \`${t}\`, not \`${got.t}\``);
  };
  const variable = (write: boolean, v = next("a variable")) => {
    if (!isName(v.t)) failAt(v, isNumber(v.t) || /^T#/i.test(v.t) ? "a number where a variable is needed" : `expected a variable, not \`${v.t}\``);
    marks.push({ rung: rungs.length - 1, line: v.line, column: v.column, name: v.t, write });
    return v.t;
  };
  const value = (v = next("an operand")): Operand => (isNumber(v.t) ? Number(v.t) : variable(false, v));

  const endRung = () => {
    const open = top().opener;
    if (open) failAt(open, "`(` is never closed");
    settle(top());
    if (rungs.length > 0) rungs[rungs.length - 1] = top().series;
    stack = [group()];
  };
  const newRung = (line: number) => {
    endRung();
    rungs.push([]);
    starts.push(line);
  };
  const close = (kw: Tok) => {
    const g = top();
    if (!g.opener) failAt(kw, "`)` without an open `(`");
    settle(g);
    stack.pop();
    if (g.opener!.kind === "OR") addLeg(top(), g.series);
    else {
      top().series.push(...g.series);
      top().or = false;
    }
  };
  /** `LD`, `LDN`, `LD(` start a group; `AND` and `OR` cannot. */
  const place = (kw: Tok, op: string) => {
    const g = top();
    if (op === "LD" && g.started) failAt(kw, `\`${kw.t}\` can only start a rung or a group: add a line \`RUNG\` for a new rung`);
    if (op !== "LD" && !g.started) failAt(kw, `\`${kw.t}\` cannot be first in a rung or group`);
    settle(g);
    g.started = true;
  };

  const readContact = (kw: Tok, op: string, nc: boolean) => {
    place(kw, op);
    const g = top();
    const v = next("a variable");
    const e = peek() === "R_EDGE" ? "p" : peek() === "F_EDGE" ? "n" : undefined;
    if (e) {
      if (nc) failAt(toks[at]!, `\`${toks[at]!.t}\` cannot follow \`${kw.t}\`: an edge contact is never NC`);
      at++;
    }
    const left = op === "LD" && !nc && !e;
    if (!(left && isNumber(v.t))) variable(false, v);
    const n: Node = { contact: v.t, ...(nc && { nc }), ...(e && { edge: e }) };
    if (op === "OR") addLeg(g, [n]);
    else {
      g.series.push(n);
      g.or = false;
    }
    if (left) g.ld = v;
  };

  const readCall = (): Node => {
    const k = next("a function block");
    const kind = k.t.toUpperCase();
    const timer = kind === "TON" || kind === "TOF" || kind === "TP";
    if (!timer && kind !== "CTU" && kind !== "CTD") failAt(k, `unknown function block \`${k.t}\``);
    const instance = variable(false);
    expect("(");
    const main = timer ? "PT" : "PV";
    const allowed = timer ? [main] : [main, kind === "CTU" ? "R" : "LD"];
    const got: Record<string, Operand> = {};
    let sep: Tok;
    do {
      const p = next(`\`${main}\``);
      const key = p.t.toUpperCase();
      if (!allowed.includes(key) || key in got) failAt(p, `unknown or repeated parameter \`${p.t}\``);
      expect(":=");
      if (key === "PT") got[key] = readTime();
      else if (key === "PV") got[key] = readCount();
      else got[key] = variable(false);
      sep = next("`)`");
      if (sep.t !== "," && sep.t !== ")") failAt(sep, `expected \`,\` or \`)\`, not \`${sep.t}\``);
    } while (sep.t === ",");
    const x = got[main] ?? failAt(sep, `missing \`${main}\``);
    if (timer) return { timer: kind, instance, preset_ms: x };
    const reset = got[kind === "CTU" ? "R" : "LD"] as string | undefined;
    return { counter: kind as "CTU" | "CTD", instance, preset: x, ...(reset !== undefined && { reset }) };
  };
  /** A number or a variable. */
  const readCount = (): Operand => {
    const v = next("a count");
    if (/^T#/i.test(v.t)) failAt(v, "`PV` is a number or an INT variable");
    return value(v);
  };
  /** `T#<n>ms`, `T#<n>s`, a number of ms, or a variable. */
  const readTime = (): Operand => {
    const v = next("a time");
    if (!/^T#/i.test(v.t)) return value(v);
    const [, n = "", unit = ""] = /^T#(.+?)(ms|s)$/i.exec(v.t) ?? [];
    if (!unit || !isNumber(n)) failAt(v, `bad time literal \`${v.t}\` (T#<n>ms or T#<n>s)`);
    if (unit.toLowerCase() === "ms") return Number(n);
    // "1.1e3" reads as 1100, 1.1 * 1000 does not; only a plain decimal takes the suffix ("0x10e3" is hex)
    const ms = /^[+-]?(\d+\.?\d*|\.\d+)$/.test(n) ? Number(`${n}e3`) : Number(n) * 1000;
    return Number.isFinite(ms) ? ms : failAt(v, `bad time literal \`${v.t}\` (T#<n>ms or T#<n>s)`);
  };

  const readBox = (kw: Tok, word: string): Node => {
    if (word === "ST" || word === "S" || word === "R") return { coil: variable(true), ...(word !== "ST" && { mode: word === "S" ? "set" : "reset" }) };
    if (word === "CAL") return readCall();
    if (word === "MOVE") {
      const move = value();
      expect(",");
      return { move, to: variable(true) };
    }
    if (!MATH.includes(word)) failAt(kw, `unknown instruction \`${kw.t}\``);
    const a = value();
    expect(",");
    const b = value();
    expect(",");
    return { math: word as "ADD", a, b, to: variable(true) };
  };

  const readLine = () => {
    let kw = toks[at++]!;
    let word = kw.t.toUpperCase();
    if (word === "RUNG") return newRung(kw.line);
    if (rungs.length === 0) newRung(kw.line);
    if (word === ")") return close(kw);
    if ((word === "LD" || word === "AND" || word === "OR") && peek() === "(") {
      at++;
      place(kw, word);
      if (word === "AND") top().or = false;
      stack.push(group({ ...kw, kind: word }));
      // `LD( )` is empty; `AND( a` is `AND(` and a line `LD a`
      if (at >= toks.length) return;
      if (peek() === ")") return close(toks[at++]!);
      kw = { ...toks[at]!, t: "LD" };
      word = "LD";
    }
    const c = /^(LD|AND|OR)(N?)$/.exec(word);
    if (c) return readContact(kw, c[1]!, c[2] === "N");
    const g = top();
    const compare = COMPARE[word];
    if (compare !== undefined) {
      const left = g.ld ?? failAt(kw, `\`${kw.t}\` needs \`LD a\` on the line directly before it`);
      g.ld = undefined;
      g.series[g.series.length - 1] = { compare, a: isNumber(left.t) ? Number(left.t) : left.t, b: value() };
      return;
    }
    const n = readBox(kw, word);
    settle(g);
    g.series.push(n);
    g.started = true;
    g.or = false;
  };

  return attempt(() => {
    text.split("\n").forEach((raw, i) => {
      const line = i + 1;
      const code = raw.replace(/\(\*.*?\*\)/g, (m) => " ".repeat(m.length));
      const open = code.indexOf("(*");
      if (open >= 0) failAt({ t: "(*", line, column: open + 1 }, "a comment must close on its line");
      toks = [...code.matchAll(/:=|[(),]|(?:(?!:=)[^\s(),])+/g)].map((m) => ({ t: m[0], line, column: m.index + 1 }));
      at = 0;
      end = { t: "", line, column: code.trimEnd().length + 1 };
      if (toks.length === 0) return;
      readLine();
      const extra = toks[at];
      if (extra) failAt(extra, `unexpected \`${extra.t}\``);
    });
    endRung();
    return { rungs, marks, starts };
  });
}

// ---- check ----------------------------------------------------------------------------------------------------------

/** IL has no place for a timer's or counter's description: each instance takes its stored one, by name. */
function keepDesc(stored: Node[][], rungs: Node[][]): Node[][] {
  const desc = new Map<string, string>();
  const collect = (n: Node): void => {
    if ("parallel" in n) n.parallel.forEach((leg) => leg.forEach(collect));
    else if (("timer" in n || "counter" in n) && n.desc) desc.set(n.instance, n.desc);
  };
  stored.forEach((r) => r.forEach(collect));
  const give = (n: Node): Node => {
    if ("parallel" in n) return { parallel: n.parallel.map((leg) => leg.map(give)) };
    const d = "timer" in n || "counter" in n ? desc.get(n.instance) : undefined;
    return d === undefined ? n : ({ ...n, desc: d } as Node);
  };
  return rungs.map((r) => r.map(give));
}

/** The text as a program with the stored variables, refused like a drawing gesture, with the place of the complaint. */
export function checkIl(stored: Program, text: string): { program: Program } | { error: string } {
  const r = parseIl(text);
  if ("error" in r) return r;
  const program = { ...stored, rungs: keepDesc(stored.rungs, r.rungs) };
  const e = gesture(stored, () => program);
  if (!("error" in e)) return { program };
  // only a rung's complaint can be new: the variables are the stored ones
  const [, n = "1", message = e.error] = /^Rung (\d+): (.*)$/.exec(e.error) ?? [];
  const rung = Number(n) - 1;
  const quoted = /`([^`]*)`/.exec(message)?.[1];
  const write = message.includes("cannot be written");
  const at = r.marks.find((m) => m.rung === rung && m.name === quoted && (m.write || !write)) ?? { line: r.starts[rung]!, column: 1 };
  return { error: `line ${at.line}, column ${at.column}: ${message}` };
}
