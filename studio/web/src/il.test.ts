import { describe, expect, it } from "vitest";
import type { Node, Operand, Program } from "./api";
import { checkIl, parseIl, printIl } from "./il";

const text = (rungs: Node[][]) => {
  const r = printIl(rungs);
  if ("error" in r) throw new Error(r.error);
  return r.text;
};
const tree = (t: string) => {
  const r = parseIl(t);
  if ("error" in r) throw new Error(r.error);
  return r.rungs;
};
const c = (name: string): Node => ({ contact: name });
const par = (...parallel: Node[][]): Node => ({ parallel });

// ---- the property test: random programs survive the round trip ----------------------------------------------------

function rng(seed: number) {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}
const NAMES = ["a", "motor", "v_2", "t1.Q", "c1.CV", "LD", "OR", "GT", "R", "RUNG", "R_EDGE", "%IX0.0", "nan", "Infinity"];
const NUMBERS = [0, 1, -5, 2.5, -0.001, 1e21, -1e300, 5e-324, 9007199254740993, 123456.75];

function generator(seed: number) {
  const next = rng(seed);
  const pick = <T>(xs: readonly T[]) => xs[Math.floor(next() * xs.length)]!;
  const operand = (): Operand => (next() < 0.5 ? pick(NAMES) : pick(NUMBERS));
  const leaf = (): Node => {
    const name = pick(NAMES);
    return pick<() => Node>([
      () => ({ contact: name }),
      () => ({ contact: name, nc: next() < 0.8 }),
      () => ({ contact: name, edge: pick(["p", "n"] as const) }),
      () => ({ coil: name }),
      () => ({ coil: name, mode: pick(["normal", "set", "reset"] as const) }),
      () => ({ timer: pick(["TON", "TOF", "TP"] as const), instance: pick(NAMES), preset_ms: operand() }),
      () => ({ counter: pick(["CTU", "CTD"] as const), instance: pick(NAMES), preset: operand(), ...(next() < 0.5 && { reset: name }) }),
      () => ({ compare: pick([">", ">=", "==", "!=", "<", "<="]), a: operand(), b: operand() }),
      () => ({ move: operand(), to: name }),
      () => ({ math: pick(["ADD", "SUB", "MUL", "DIV"] as const), a: operand(), b: operand(), to: name }),
    ])();
  };
  const series = (depth: number, max: number): Node[] =>
    Array.from({ length: Math.floor(next() * (max + 1)) }, () => (depth > 0 && next() < 0.3 ? parallel(depth - 1) : leaf()));
  const parallel = (depth: number): Node =>
    par(
      ...Array.from({ length: 2 + Math.floor(next() * 3) }, () =>
        // often a leg that starts with a parallel, or is only one
        depth > 0 && next() < 0.25 ? [parallel(depth - 1), ...series(depth - 1, next() < 0.5 ? 0 : 2)] : series(depth, 3),
      ),
    );
  return () => Array.from({ length: Math.floor(next() * 4) }, () => series(3, 4));
}

/** `nc: false` and `mode: normal` are not kept. */
const plain = (rungs: Node[][]): unknown => JSON.parse(JSON.stringify(rungs, (k, v: unknown) => ((k === "nc" && v === false) || (k === "mode" && v === "normal") ? undefined : v)));

describe("round trip", () => {
  it("parseIl(printIl(rungs)) is the identity on 5000 random programs", () => {
    const program = generator(20261224);
    let all = "";
    for (let i = 0; i < 5000; i++) {
      const rungs = program();
      const t = text(rungs);
      expect(tree(t), t).toEqual(plain(rungs));
      if (i < 500) all += `${t}\n`;
    }
    // the programs reach every form
    for (const form of ["LD( )", "LD(\n", "OR( )", "OR(\n", "AND(\n", "AND( ", "ORN ", "R_EDGE\n", "MOVE ", "DIV ", "CAL TP ", "R := ", "LD := ", "1e+300"])
      expect(all).toContain(form);
  });
});

const EXAMPLE = `RUNG
LD start
OR motor
ANDN stop
ST motor
RUNG
LD level
GT 2.5
CAL TON t1(PT := delay)
ST alarm`;

describe("fixed cases", () => {
  it("reads the example of the spec and prints it back", () => {
    const rungs: Node[][] = [
      [par([c("start")], [c("motor")]), { contact: "stop", nc: true }, { coil: "motor" }],
      [{ compare: ">", a: "level", b: 2.5 }, { timer: "TON", instance: "t1", preset_ms: "delay" }, { coil: "alarm" }],
    ];
    expect(tree(EXAMPLE)).toEqual(rungs);
    expect(text(rungs)).toBe(EXAMPLE);
  });

  it.each<[string, string, Node[][]]>([
    ["three legs", "LD a\nOR b\nOR c", [[par([c("a")], [c("b")], [c("c")])]]],
    ["(a AND b) OR c", "LD a\nAND b\nOR c", [[par([c("a"), c("b")], [c("c")])]]],
    ["a parallel as the whole first leg", "LD(\nLD a\nOR b\n)\nOR c", [[par([par([c("a")], [c("b")])], [c("c")])]]],
    ["an empty first leg", "LD( )\nOR b", [[par([], [c("b")])]]],
    ["no text", "", []],
    ["a lone RUNG", "RUNG", [[]]],
    ["shorthands", "LD( a\n)\nAND( b\nOR( c\n)\n)", [[c("a"), par([c("b")], [c("c")])]]],
    ["a leg after OR(", "LD a\nOR(\nLD b\nAND c\n)\nOR d", [[par([c("a")], [c("b"), c("c")], [c("d")])]]],
    ["OR after ) starts a new parallel", "LD a\nOR b\nAND( )\nOR c", [[par([par([c("a")], [c("b")])], [c("c")])]]],
    ["two outputs", "LD a\nAND(\nST x\nOR(\nST y\n)\n)", [[c("a"), par([{ coil: "x" }], [{ coil: "y" }])]]],
    ["edge on OR", "LD a f_edge\nor b R_Edge", [[par([{ contact: "a", edge: "n" }], [{ contact: "b", edge: "p" }])]]],
    ["comments, case, blank lines and CRLF", "(* one *)\r\n\r\n  ld A (* two *)\r\nst b (* three *)\r\n", [[c("A"), { coil: "b" }]]],
    ["a number on the left of a compare", "LD -5\nLE x", [[{ compare: "<=", a: -5, b: "x" }]]],
    ["time literals", "CAL TOF t(PT := T#1.1s)\ncal tp u(pt:=t#5MS)\nCAL TON v(PT := 7)", [[
      { timer: "TOF", instance: "t", preset_ms: 1100 },
      { timer: "TP", instance: "u", preset_ms: 5 },
      { timer: "TON", instance: "v", preset_ms: 7 },
    ]]],
    ["a hex time in seconds", "CAL TON t(PT := T#0x10s)", [[{ timer: "TON", instance: "t", preset_ms: 16000 }]]],
    ["counter parameters in any order", "CAL CTD c(LD := l, PV := 3)", [[{ counter: "CTD", instance: "c", preset: 3, reset: "l" }]]],
    ["a counter preset from a variable", "CAL CTU c(PV := n)", [[{ counter: "CTU", instance: "c", preset: "n" }]]],
  ])("reads %s", (_n, t, rungs) => {
    expect(tree(t)).toEqual(rungs);
  });

  it("Apply keeps each timer's and counter's description, which IL has no place for", () => {
    const stored: Program = {
      vars: [{ name: "a", type: "BOOL" }],
      rungs: [[{ parallel: [[{ timer: "TON", instance: "t1", preset_ms: 5, desc: "fill" }], [{ counter: "CTU", instance: "c1", preset: 2, desc: "batches" }]] }], [{ timer: "TOF", instance: "t2", preset_ms: 1 }]],
    };
    const r = checkIl(stored, "LD a\nCAL CTU c1(PV := 3)\nCAL TON t1(PT := 6)\nCAL TOF t2(PT := 1)");
    expect("program" in r && r.program.rungs).toEqual([[{ contact: "a" }, { counter: "CTU", instance: "c1", preset: 3, desc: "batches" }, { timer: "TON", instance: "t1", preset_ms: 6, desc: "fill" }, { timer: "TOF", instance: "t2", preset_ms: 1 }]]);
  });

  it("returns the names and the first line of each rung", () => {
    const r = parseIl("LD a\nGT 1\nST q\n\nRUNG\nMOVE b, d\nCAL CTU k(PV := 1, R := z)");
    expect(r).toMatchObject({ starts: [1, 5] });
    expect("marks" in r && r.marks.map((m) => `${m.rung} ${m.line}:${m.column} ${m.name}${m.write ? " write" : ""}`)).toEqual([
      "0 1:4 a", "0 3:4 q write", "1 6:6 b", "1 6:9 d write", "1 7:9 k", "1 7:25 z",
    ]);
  });
});

describe("errors", () => {
  it.each<[string, string]>([
    ["LD a\n  XOR b", "line 2, column 3: unknown instruction `XOR`"],
    ["LD", "line 1, column 3: missing a variable"],
    ["LD a b", "line 1, column 6: unexpected `b`"],
    ["RUNG x", "line 1, column 6: unexpected `x`"],
    ["ST 5", "line 1, column 4: a number where a variable is needed"],
    ["LDN 5", "line 1, column 5: a number where a variable is needed"],
    ["LD 5\nST q", "line 1, column 4: a number where a variable is needed"],
    ["LD 5", "line 1, column 4: a number where a variable is needed"],
    ["LD( 5\n)", "line 1, column 5: a number where a variable is needed"],
    ["LD ,", "line 1, column 4: expected a variable, not `,`"],
    ["MOVE a b", "line 1, column 8: expected `,`, not `b`"],
    ["LDN a R_EDGE", "line 1, column 7: `R_EDGE` cannot follow `LDN`: an edge contact is never NC"],
    ["LD a\nANDN b F_EDGE", "line 2, column 8: `F_EDGE` cannot follow `ANDN`: an edge contact is never NC"],
    ["LD a\nORN b R_EDGE", "line 2, column 7: `R_EDGE` cannot follow `ORN`: an edge contact is never NC"],
    ["CAL RS x()", "line 1, column 5: unknown function block `RS`"],
    ["CAL TON t(PV := 1)", "line 1, column 11: unknown or repeated parameter `PV`"],
    ["CAL CTU k(PV := 1, LD := x)", "line 1, column 20: unknown or repeated parameter `LD`"],
    ["CAL CTU k(PV := 1, PV := 2)", "line 1, column 20: unknown or repeated parameter `PV`"],
    ["CAL CTU k(R := x)", "line 1, column 17: missing `PV`"],
    ["CAL CTU k(PV := T#5ms)", "line 1, column 17: `PV` is a number or an INT variable"],
    ["CAL TON t(PT := T#5m)", "line 1, column 17: bad time literal `T#5m` (T#<n>ms or T#<n>s)"],
    ["CAL TON t(PT := T#1e306s)", "line 1, column 17: bad time literal `T#1e306s` (T#<n>ms or T#<n>s)"],
    ["CAL TON t(PT := 1", "line 1, column 18: missing `)`"],
    ["CAL TON t(PT := 1 2)", "line 1, column 19: expected `,` or `)`, not `2`"],
    ["LD a (* b", "line 1, column 6: a comment must close on its line"],
    ["LD a\n AND( b\nRUNG", "line 2, column 2: `(` is never closed"],
    ["LD(\nLD a", "line 1, column 1: `(` is never closed"],
    ["LD a\n)", "line 2, column 1: `)` without an open `(`"],
    ["OR a", "line 1, column 1: `OR` cannot be first in a rung or group"],
    ["RUNG\nAND( a\n)", "line 2, column 1: `AND` cannot be first in a rung or group"],
    ["LD a\nLD b", "line 2, column 1: `LD` can only start a rung or a group: add a line `RUNG` for a new rung"],
    ["LDN a\nGT 1", "line 2, column 1: `GT` needs `LD a` on the line directly before it"],
    ["LD a R_EDGE\nGT 1", "line 2, column 1: `GT` needs `LD a` on the line directly before it"],
    ["GT 1", "line 1, column 1: `GT` needs `LD a` on the line directly before it"],
    ["LD a\nAND b\nEQ 1", "line 3, column 1: `EQ` needs `LD a` on the line directly before it"],
    ["LD( a\n)\nGT 1", "line 3, column 1: `GT` needs `LD a` on the line directly before it"],
  ])("refuses %j", (t, error) => {
    expect(parseIl(t)).toEqual({ error });
  });

  it.each<[Node, string]>([
    [par([c("a")]), "a parallel needs two legs or more"],
    [par(), "a parallel needs two legs or more"],
    [{ contact: "a", nc: true, edge: "p" }, "`a` is both NC and an edge contact"],
    [c(""), 'the name "" would not read back'],
    [c("a b"), 'the name "a b" would not read back'],
    [{ coil: "a,b" }, 'the name "a,b" would not read back'],
    [{ coil: "a(" }, 'the name "a(" would not read back'],
    [{ coil: "a:=b" }, 'the name "a:=b" would not read back'],
    [{ move: "7", to: "x" }, 'the name "7" would not read back'],
    [{ timer: "TON", instance: "t", preset_ms: "T#1s" }, 'the name "T#1s" would not read back'],
    [{ counter: "CTU", instance: "k", preset: 1, reset: "" }, 'the name "" would not read back'],
    [{ move: null as never, to: "x" }, "the name null would not read back"],
    [{ move: Infinity, to: "x" }, "Infinity is not a finite number"],
    [{ compare: "<>", a: 1, b: 2 }, "compare `<>` is not known"],
    [{ math: "POW" as "ADD", a: 1, b: 2, to: "x" }, "math `POW` is not known"],
  ])("does not print %j", (node, error) => {
    expect(printIl([[c("ok")], [node]])).toEqual({ error: `rung 2: ${error}` });
  });
});

describe("checkIl", () => {
  const vars: Program["vars"] = [
    { name: "start", address: "%IX0.0", type: "BOOL" },
    { name: "motor", address: "%QX0.0", type: "BOOL" },
  ];
  const stored: Program = { vars, rungs: [[{ contact: "start" }, { coil: "motor" }]] };

  it("gives the program with the stored variables", () => {
    expect(checkIl(stored, "LDN start\nST motor")).toEqual({ program: { vars, rungs: [[{ contact: "start", nc: true }, { coil: "motor" }]] } });
  });

  it.each([
    // the mark in the rung of the complaint, not the one of the same name above it
    ["LD start\nST motor\nRUNG\nLD start\nAND nope\nST motor", "line 5, column 5: `nope` is not a variable of this program"],
    // the write of `start`, not its contact
    ["LD start\n  ST start", "line 2, column 6: `start` is an input (%I) and cannot be written"],
    ["LD start\nST motor\nRUNG\nST motor\nAND start", "line 3, column 1: nothing can follow a coil (a coil ends its rung or branch)"],
    ["LD start\nGT", "line 2, column 3: missing an operand"],
  ])("places the complaint of %j", (t, error) => {
    expect(checkIl(stored, t)).toEqual({ error });
  });

  it("places a new complaint in the edited rung, not on an old one below it", () => {
    const old: Program = { vars, rungs: [stored.rungs[0]!, [{ coil: "motor" }, { contact: "start" }]] };
    expect(checkIl(old, "RUNG\nLD start\nST motor\nAND start\nRUNG\nST motor\nAND start")).toEqual({
      error: "line 1, column 1: nothing can follow a coil (a coil ends its rung or branch)",
    });
  });

  it("passes a rung added above a rung with an old complaint", () => {
    const old: Program = { vars, rungs: [[{ coil: "motor" }, { contact: "start" }]] };
    const r = checkIl(old, "RUNG\nRUNG\nST motor\nAND start");
    expect(r).toEqual({ program: { vars, rungs: [[], ...old.rungs] } });
  });
});
