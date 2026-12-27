import { describe, expect, it } from "vitest";
import type { Node, Program } from "./api";
import {
  addLeg, addRung, addVar, blank, branch, insertAfter, insertAt, mirrorCheck, moveRung, proposeAddress, remove, removeRung, setOperand, setPreset, suggest,
  type Edited,
} from "./ladderEdit";

const ok = (e: Edited): Program => {
  if ("error" in e) throw new Error(e.error);
  return e;
};
const bad = (e: Edited): string => ("error" in e ? e.error : "(accepted)");

const vars: Program["vars"] = [
  { name: "start", address: "%IX0.0", type: "BOOL", desc: "Start button" },
  { name: "stop", address: "%IX0.1", type: "BOOL" },
  { name: "motor", address: "%QX0.0", type: "BOOL" },
  { name: "level", address: "%MW0", type: "INT" },
  { name: "mem", type: "BOOL" },
];
const seal: Program = {
  vars,
  rungs: [[{ parallel: [[{ contact: "start" }], [{ contact: "motor" }]] }, { contact: "stop", nc: true }, { coil: "motor" }]],
};
const empty: Program = { vars, rungs: [[]] };

describe("edit functions", () => {
  it("insertAt puts the element in the slot", () => {
    expect(ok(insertAt(empty, "r0.s0", { contact: "start" }))).toEqual({ vars, rungs: [[{ contact: "start" }]] });
    expect(ok(insertAt(seal, "r0.0.1.s1", { contact: "stop" })).rungs[0]![0]).toEqual({
      parallel: [[{ contact: "start" }], [{ contact: "motor" }, { contact: "stop" }]],
    });
  });
  it("insertAfter puts the element after the selected one", () => {
    const p = ok(insertAfter(seal, "r0.1", { contact: "mem" }));
    expect(p.rungs[0]!.map((n) => ("contact" in n ? n.contact : "coil" in n ? "coil" : "par"))).toEqual(["par", "stop", "mem", "coil"]);
  });
  it("coil_only_at_tail", () => {
    expect(bad(insertAt(seal, "r0.s1", { coil: "mem" }))).toMatch(/coil/);
    expect(bad(insertAt(seal, "r0.0.0.s1", { coil: "mem" }))).toMatch(/coil/); // a leg of a parallel that is not last
    expect(ok(insertAt(empty, "r0.s0", { coil: "mem" })).rungs[0]).toEqual([{ coil: "mem" }]);
  });
  it("nothing_after_a_coil", () => {
    expect(bad(insertAt(seal, "r0.s3", { contact: "start" }))).toMatch(/follow a coil/);
    expect(bad(insertAfter(seal, "r0.2", { contact: "start" }))).toMatch(/follow a coil/);
    // before the coil is fine
    expect(ok(insertAt(seal, "r0.s2", { contact: "start" })).rungs[0]).toHaveLength(4);
  });
  it("a rung may end in a parallel of coils", () => {
    const two: Program = { vars, rungs: [[{ contact: "start" }, { parallel: [[{ coil: "motor" }], [{ coil: "mem" }]] }]] };
    expect(mirrorCheck(two)).toEqual([]);
    expect(ok(insertAt(two, "r0.1.1.s0", { contact: "stop" })).rungs[0]).toHaveLength(2);
  });
  it("coil_dest_not_an_input", () => {
    expect(bad(insertAt(empty, "r0.s0", { coil: "start" }))).toMatch(/input/);
    expect(bad(insertAt(empty, "r0.s0", { coil: "nope" }))).toMatch(/not a variable/);
    expect(bad(insertAt(empty, "r0.s0", { move: 1, to: "stop" }))).toMatch(/input/);
    expect(bad(insertAt(empty, "r0.s0", { contact: "nope" }))).toMatch(/not a variable/);
  });
  it("an instance name is checked", () => {
    const t = ok(insertAt(empty, "r0.s0", { timer: "TON", instance: "t1", preset_ms: 1000 }));
    expect(bad(insertAfter(t, "r0.0", { timer: "TON", instance: "t1", preset_ms: 5 }))).toMatch(/instance/);
    expect(ok(insertAfter(t, "r0.0", { contact: "t1.Q" })).rungs[0]).toHaveLength(2);
    expect(bad(insertAfter(t, "r0.0", { contact: "t1.CV" }))).toMatch(/t1\.CV/);
  });
  it("branch_wraps_contiguous_selection", () => {
    const p = ok(branch(seal, "r0.0.0.0", "r0.0.0.0"));
    expect(p.rungs[0]![0]).toEqual({ parallel: [[{ parallel: [[{ contact: "start" }], []] }], [{ contact: "motor" }]] });
    const q = ok(insertAt(ok(insertAt(empty, "r0.s0", { contact: "start" })), "r0.s1", { contact: "stop" }));
    expect(ok(branch(q, "r0.1", "r0.0")).rungs[0]).toEqual([{ parallel: [[{ contact: "start" }, { contact: "stop" }], []] }]);
    expect(bad(branch(seal, "r0.1", "r0.0.0.0"))).toMatch(/same/);
    expect(bad(branch(seal, "r0.s1", "r0.s1"))).toMatch(/element/);
  });
  it("addLeg appends an empty leg to the enclosing parallel", () => {
    const p = ok(addLeg(seal, "r0.0.1.0"));
    expect(p.rungs[0]![0]).toEqual({ parallel: [[{ contact: "start" }], [{ contact: "motor" }], []] });
    expect(ok(addLeg(seal, "r0.0.0.s0")).rungs[0]![0]).toEqual(p.rungs[0]![0]);
    expect(ok(addLeg(seal, "r0.0")).rungs[0]![0]).toEqual(p.rungs[0]![0]);
    expect(bad(addLeg(seal, "r0.1"))).toMatch(/branch/);
  });
  it("remove_flattens_one_leg_parallel", () => {
    const p = ok(remove(seal, "r0.0.1.0")); // motor leg gone, one leg left: flattened into the series
    expect(p.rungs[0]).toEqual([{ contact: "start" }, { contact: "stop", nc: true }, { coil: "motor" }]);
  });
  it("remove_last_leg_element_removes_leg", () => {
    const three = ok(addLeg(seal, "r0.0.0.0"));
    expect(ok(remove(three, "r0.0.0.0")).rungs[0]![0]).toEqual({ parallel: [[{ contact: "motor" }], []] });
    // an empty leg goes with Delete on its slot
    expect(ok(remove(three, "r0.0.2.s0")).rungs[0]![0]).toEqual(seal.rungs[0]![0]);
    expect(bad(remove(seal, "r0.s1"))).toMatch(/nothing/);
    expect(ok(remove(seal, "r0.1")).rungs[0]).toHaveLength(2);
  });
  it("removing a nested leg cascades", () => {
    const n: Program = { vars, rungs: [[{ parallel: [[{ parallel: [[{ contact: "start" }], [{ contact: "stop" }]] }], [{ contact: "motor" }]] }]] };
    const p = ok(remove(n, "r0.0.0.0.0.0"));
    expect(p.rungs[0]).toEqual([{ parallel: [[{ contact: "stop" }], [{ contact: "motor" }]] }]);
  });
  it("remove refuses to orphan an instance that is still read", () => {
    const t: Program = { vars, rungs: [[{ timer: "TON", instance: "t1", preset_ms: 5 }, { contact: "t1.Q" }]] };
    expect(bad(remove(t, "r0.0"))).toMatch(/t1/);
    expect(ok(remove(t, "r0.1")).rungs[0]).toHaveLength(1);
  });
  it("remove_last_rung_leaves_placeholder", () => {
    expect(ok(removeRung(seal, 0)).rungs).toEqual([[]]);
    expect(ok(removeRung({ vars, rungs: [[], [{ contact: "start" }]] }, 0)).rungs).toEqual([[{ contact: "start" }]]);
    // a complaint that only moves up a rung is not a new one
    const old: Node[] = [{ coil: "motor" }, { contact: "start" }];
    expect(ok(removeRung({ vars, rungs: [[], old] }, 0)).rungs).toEqual([old]);
    expect(ok(remove({ vars, rungs: [[{ contact: "start" }]] }, "r0.0")).rungs).toEqual([[]]);
  });
  it("addRung and moveRung", () => {
    const p: Program = { vars, rungs: [[{ contact: "start" }], [{ contact: "stop" }]] };
    expect(addRung(p, 0).rungs).toEqual([[{ contact: "start" }], [], [{ contact: "stop" }]]);
    expect(addRung(p, -1).rungs[0]).toEqual([]);
    expect(addRung(p, 1).rungs).toHaveLength(3);
  });
  it("moveRung_swaps_neighbours", () => {
    const p: Program = { vars, rungs: [[{ contact: "start" }], [{ contact: "stop" }], []] };
    expect(moveRung(p, 0, 1).rungs).toEqual([[{ contact: "stop" }], [{ contact: "start" }], []]);
    expect(moveRung(p, 1, -1).rungs).toEqual([[{ contact: "stop" }], [{ contact: "start" }], []]);
    expect(moveRung(p, 0, -1)).toBe(p);
    expect(moveRung(p, 2, 1)).toBe(p);
  });
  it("setPreset and setOperand", () => {
    const p: Program = {
      vars,
      rungs: [[{ timer: "TON", instance: "t1", preset_ms: 5 }, { counter: "CTU", instance: "c1", preset: 3 }, { compare: ">", a: "level", b: 2 }, { math: "ADD", a: 1, b: 2, to: "level" }, { contact: "start" }]],
    };
    expect(ok(setPreset(p, "r0.0", 250)).rungs[0]![0]).toEqual({ timer: "TON", instance: "t1", preset_ms: 250 });
    expect(ok(setPreset(p, "r0.1", 7)).rungs[0]![1]).toEqual({ counter: "CTU", instance: "c1", preset: 7 });
    expect(bad(setPreset(p, "r0.1", -1))).toMatch(/preset/);
    expect(bad(setPreset(p, "r0.1", 1.5))).toMatch(/preset/);
    expect(bad(setPreset(p, "r0.4", 1))).toMatch(/preset/);
    expect(ok(setPreset(p, "r0.1", "7")).rungs[0]![1]).toEqual({ counter: "CTU", instance: "c1", preset: 7 });
    expect(ok(setPreset(p, "r0.1", "level")).rungs[0]![1]).toEqual({ counter: "CTU", instance: "c1", preset: "level" });
    expect(bad(setPreset(p, "r0.1", "start"))).toMatch(/preset `start` must be an INT variable/);
    expect(bad(setPreset(p, "r0.1", " "))).toMatch(/number or an INT variable/);
    expect(bad(setPreset(p, "r0.1", Number.NaN))).toMatch(/NaN is not a finite number/);
    expect(bad(setPreset(p, "r0.0", " "))).toMatch(/number or a TIME variable/);
    expect(ok(setPreset(p, "r0.0", "250")).rungs[0]![0]).toEqual({ timer: "TON", instance: "t1", preset_ms: 250 });
    expect(bad(setPreset(p, "r0.0", "level"))).toMatch(/TIME variable/);
    const timed = { ...p, vars: [...p.vars, { name: "delay", type: "TIME" as const }] };
    expect(ok(setPreset(timed, "r0.0", "delay")).rungs[0]![0]).toEqual({ timer: "TON", instance: "t1", preset_ms: "delay" });
    expect(ok(setOperand(p, "r0.2", "b", "7")).rungs[0]![2]).toEqual({ compare: ">", a: "level", b: 7 });
    expect(ok(setOperand(p, "r0.2", "a", "mem")).rungs[0]![2]).toEqual({ compare: ">", a: "mem", b: 2 });
    expect(ok(setOperand(p, "r0.2", "compare", "<=")).rungs[0]![2]).toEqual({ compare: "<=", a: "level", b: 2 });
    expect(bad(setOperand(p, "r0.2", "compare", "=>"))).toMatch(/compare/);
    expect(ok(setOperand(p, "r0.4", "edge", "p")).rungs[0]![4]).toEqual({ contact: "start", edge: "p" });
    const nc: Program = { vars, rungs: [[{ contact: "start", nc: true }]] };
    expect(ok(setOperand(nc, "r0.0", "edge", "n")).rungs[0]![0]).toEqual({ contact: "start", edge: "n" });
    const pc: Program = { vars, rungs: [[{ contact: "start", edge: "p" }]] };
    expect(ok(setOperand(pc, "r0.0", "edge", "none")).rungs[0]![0]).toEqual({ contact: "start" });
    expect(ok(setOperand(nc, "r0.0", "edge", "none")).rungs[0]![0]).toEqual({ contact: "start", nc: true });
    expect(ok(setOperand(p, "r0.3", "to", "mem")).rungs[0]![3]).toEqual({ math: "ADD", a: 1, b: 2, to: "mem" });
    expect(bad(setOperand(p, "r0.3", "to", "start"))).toMatch(/input/);
    expect(ok(setOperand(p, "r0.4", "contact", "stop")).rungs[0]![4]).toEqual({ contact: "stop" });
    expect(bad(setOperand(p, "r0.4", "contact", "ghost"))).toMatch(/not a variable/);
    expect(bad(setOperand(p, "r0.4", "nonsense", "x"))).toMatch(/no field/);
    expect(ok(setOperand(p, "r0.1", "reset", "stop")).rungs[0]![1]).toEqual({ counter: "CTU", instance: "c1", preset: 3, reset: "stop" });
    const r = ok(setOperand(ok(setOperand(p, "r0.1", "reset", "stop")), "r0.1", "reset", ""));
    expect(r.rungs[0]![1]).toEqual({ counter: "CTU", instance: "c1", preset: 3 });
    expect(bad(setOperand(p, "r0.2", "b", ""))).toMatch(/operand/);
  });
  it("addVar checks the variable", () => {
    expect(ok(addVar(empty, { name: "lamp", address: "%QX0.1", type: "BOOL", desc: "Lamp" })).vars).toHaveLength(vars.length + 1);
    expect(bad(addVar(empty, { name: "start", type: "BOOL" }))).toMatch(/twice/);
    expect(bad(addVar(empty, { name: "Bad", type: "BOOL" }))).toMatch(/name/);
    expect(bad(addVar(empty, { name: "pw", type: "BOOL" }))).toMatch(/pw/);
    expect(bad(addVar(empty, { name: "x", address: "%QW0", type: "BOOL" }))).toMatch(/fit/);
    expect(bad(addVar(empty, { name: "x", address: "%IX200.0", type: "BOOL" }))).toMatch(/address/);
  });
});

describe("proposals", () => {
  it("proposeAddress_skips_used", () => {
    expect(proposeAddress(seal, "BOOL", "in")).toBe("%IX0.2");
    expect(proposeAddress(seal, "BOOL", "out")).toBe("%QX0.1");
    expect(proposeAddress(seal, "INT", "in")).toBe("%IW0");
    expect(proposeAddress(seal, "INT", "out")).toBe("%QW0");
    expect(proposeAddress(seal, "REAL", "in")).toBe("%ID0");
    expect(proposeAddress({ vars: [{ name: "x", address: "%QD0", type: "REAL" }], rungs: [] }, "TIME", "out")).toBe("%QD1");
    const full: Program = { vars: Array.from({ length: 8 }, (_, i) => ({ name: `i${i}`, address: `%IX0.${i}`, type: "BOOL" as const })), rungs: [] };
    expect(proposeAddress(full, "BOOL", "in")).toBe("%IX1.0");
  });
  it("suggest_matches_name_address_description_and_timer_members", () => {
    const p: Program = {
      vars,
      rungs: [[{ timer: "TON", instance: "t1", preset_ms: 5 }, { counter: "CTU", instance: "c1", preset: 3 }]],
    };
    const names = (role: "contact" | "coil" | "dest", q: string) => suggest(p, role, q).map((s) => s.name);
    expect(names("contact", "star")).toEqual(["start"]);
    expect(names("contact", "%IX0.1")).toEqual(["stop"]);
    expect(names("contact", "button")).toEqual(["start"]); // description
    expect(names("contact", "t1")).toEqual(["t1.Q", "t1.ET"]);
    expect(names("contact", "c1")).toEqual(["c1.Q", "c1.CV"]);
    expect(names("contact", "").length).toBe(vars.length + 4);
    // a coil writes: outputs and internals only, never an input or a member
    expect(names("coil", "")).toEqual(["motor", "level", "mem"]);
    expect(names("dest", "t1")).toEqual([]);
    expect(names("contact", "zzz")).toEqual([]);
  });
  it("blank builds a toolbar element with a fresh instance name", () => {
    const p: Program = { vars, rungs: [[{ timer: "TON", instance: "t1", preset_ms: 5 }]] };
    expect(blank(p, "TOF")).toEqual({ timer: "TOF", instance: "t2", preset_ms: 1000 });
    expect(blank(p, "CTD")).toEqual({ counter: "CTD", instance: "c1", preset: 10 });
    expect(blank(p, "no", "start")).toEqual({ contact: "start" });
    expect(blank(p, "nc", "start")).toEqual({ contact: "start", nc: true });
    expect(blank(p, "set", "motor")).toEqual({ coil: "motor", mode: "set" });
    expect(blank(p, "reset", "motor")).toEqual({ coil: "motor", mode: "reset" });
    expect(blank(p, "coil", "motor")).toEqual({ coil: "motor" });
    expect(blank(p, "compare", "level")).toEqual({ compare: ">", a: "level", b: 0 });
    expect(blank(p, "move", "level")).toEqual({ move: 0, to: "level" });
    expect(blank(p, "math", "level")).toEqual({ math: "ADD", a: 0, b: 0, to: "level" });
    expect(blank({ vars: [{ name: "t1", type: "BOOL" }], rungs: [] }, "TON")).toMatchObject({ instance: "t2" });
  });
});

const c = (rungs: Node[][], v = vars) => mirrorCheck({ vars: v, rungs });

describe("mirrorCheck", () => {
  it("accepts REAL and TIME variables and a variable preset", () => {
    const v: Program["vars"] = [
      { name: "a", address: "%ID0", type: "REAL", init: 2.5 },
      { name: "b", address: "%QD1023", type: "TIME", init: -0.5 },
      { name: "m", address: "%MD7", type: "REAL", init: 40000 },
      { name: "d", type: "TIME", init: 3000 },
    ];
    expect(c([[{ timer: "TON", instance: "t", preset_ms: "d" }]], v)).toEqual([]);
  });
  it("accepts the shapes the editor offers", () => {
    expect(mirrorCheck(seal)).toEqual([]);
    expect(mirrorCheck(empty)).toEqual([]);
    expect(c([], [{ name: "a", type: "INT", init: -32768 }, { name: "b", type: "BOOL", init: 1 }])).toEqual([]);
    expect(c([], [{ name: "a", address: "%IW1023", type: "INT" }, { name: "b", address: "%MX127.7", type: "BOOL" }, { name: "c", address: "%QW0", type: "INT" }])).toEqual([]);
  });
  it.each<[string, () => string[], RegExp]>([
    ["[[{ coil: \"motor\" }, { contact: \"start\" }]]", () => c([[{ coil: "motor" }, { contact: "start" }]]), /follow a coil/],
    ["[[{ parallel: [[{ coil: \"motor\" }], []] }, { contact: \"start\" }]]", () => c([[{ parallel: [[{ coil: "motor" }], []] }, { contact: "start" }]]), /follow a coil/],
    ["[[{ coil: \"start\" }]]", () => c([[{ coil: "start" }]]), /input/],
    ["[[{ contact: \"zz\" }]]", () => c([[{ contact: "zz" }]]), /not a variable/],
    ["[[{ counter: \"CTU\", instance: \"c1\", preset: -1 }]]", () => c([[{ counter: "CTU", instance: "c1", preset: -1 }]]), /preset/],
    ["[[{ counter: \"CTU\", instance: \"c1\", preset: 40000 }]]", () => c([[{ counter: "CTU", instance: "c1", preset: 40000 }]]), /preset/],
    ["[[{ counter: \"CTU\", instance: \"c1\", preset: 1, reset: \"zz\" }]]", () => c([[{ counter: "CTU", instance: "c1", preset: 1, reset: "zz" }]]), /not a variable/],
    ["[[{ timer: \"TON\", instance: \"pw\", preset_ms: 5 }]]", () => c([[{ timer: "TON", instance: "pw", preset_ms: 5 }]]), /pw/],
    ["[[{ timer: \"TON\", instance: \"start\", preset_ms: 5 }]]", () => c([[{ timer: "TON", instance: "start", preset_ms: 5 }]]), /instance/],
    ["[[{ timer: \"TON\", instance: \"Bad\", preset_ms: 5 }]]", () => c([[{ timer: "TON", instance: "Bad", preset_ms: 5 }]]), /instance/],
    ["[[{ timer: \"TON\", instance: \"t\", preset_ms: Infinity }]]", () => c([[{ timer: "TON", instance: "t", preset_ms: Infinity }]]), /finite/],
    ["[[{ compare: \"=>\", a: 1, b: 2 }]]", () => c([[{ compare: "=>", a: 1, b: 2 }]]), /compare/],
    ["[[{ compare: \">\", a: \"zz\", b: 2 }]]", () => c([[{ compare: ">", a: "zz", b: 2 }]]), /not a variable/],
    ["[[{ move: \"zz\", to: \"mem\" }]]", () => c([[{ move: "zz", to: "mem" }]]), /not a variable/],
    ["[[{ move: 1, to: \"zz\" }]]", () => c([[{ move: 1, to: "zz" }]]), /not a variable/],
    ["[[{ math: \"ADD\", a: 1, b: \"zz\", to: \"mem\" }]]", () => c([[{ math: "ADD", a: 1, b: "zz", to: "mem" }]]), /not a variable/],
    ["[[{ math: \"ADD\", a: Number.NaN, b: 1, to: \"mem\" }]]", () => c([[{ math: "ADD", a: Number.NaN, b: 1, to: "mem" }]]), /finite/],
    ["[], [{ name: \"a\", type: \"BOOL\", init: 2 }]", () => c([], [{ name: "a", type: "BOOL", init: 2 }]), /init/],
    ["[], [{ name: \"a\", type: \"INT\", init: 1.5 }]", () => c([], [{ name: "a", type: "INT", init: 1.5 }]), /init/],
    ["[], [{ name: \"a\", type: \"INT\", init: 40000 }]", () => c([], [{ name: "a", type: "INT", init: 40000 }]), /init/],
    ["[], [{ name: \"a\", address: \"%ML0\", type: \"REAL\" }]", () => c([], [{ name: "a", address: "%ML0", type: "REAL" }]), /not supported .*%ID, %QD.*%MD/],
    ["[], [{ name: \"a\", address: \"%ID1024\", type: \"REAL\" }]", () => c([], [{ name: "a", address: "%ID1024", type: "REAL" }]), /address/],
    ["[], [{ name: \"a\", address: \"%MD0\", type: \"BOOL\" }]", () => c([], [{ name: "a", address: "%MD0", type: "BOOL" }]), /fit type Bool \(X is BOOL, W is INT, D is REAL or TIME\)/],
    ["[], [{ name: \"a\", address: \"%IW1\", type: \"REAL\" }]", () => c([], [{ name: "a", address: "%IW1", type: "REAL" }]), /fit type Real/],
    ["[], [{ name: \"a\", type: \"REAL\", init: Infinity }]", () => c([], [{ name: "a", type: "REAL", init: Infinity }]), /init Infinity is not a valid Real/],
    ["counter preset naming no variable", () => c([[{ counter: "CTU", instance: "k", preset: "zz" }]]), /`zz` is not a variable/],
    ["counter preset naming a BOOL", () => c([[{ counter: "CTU", instance: "k", preset: "start" }]]), /preset `start` must be an INT variable/],
    ["timer preset naming no variable", () => c([[{ timer: "TON", instance: "t", preset_ms: "zz" }]]), /`zz` is not a variable/],
    ["timer preset naming an INT", () => c([[{ timer: "TON", instance: "t", preset_ms: "level" }]]), /preset `level` must be a TIME variable/],
    ["timer preset naming ET", () => c([[{ timer: "TON", instance: "t", preset_ms: "t.ET" }]]), /`t.ET` is not a variable/],
    ["[], [{ name: \"a\", address: \"%IX128.0\", type: \"BOOL\" }]", () => c([], [{ name: "a", address: "%IX128.0", type: "BOOL" }]), /address/],
    ["[], [{ name: \"a\", address: \"%IX0.8\", type: \"BOOL\" }]", () => c([], [{ name: "a", address: "%IX0.8", type: "BOOL" }]), /address/],
    ["[], [{ name: \"a\", address: \"%IW1024\", type: \"INT\" }]", () => c([], [{ name: "a", address: "%IW1024", type: "INT" }]), /address/],
    ["[], [{ name: \"a\", address: \"%IW1\", type: \"BOOL\" }]", () => c([], [{ name: "a", address: "%IW1", type: "BOOL" }]), /fit/],
    ["[], [{ name: \"a\", address: \"%IX1.0\", type: \"INT\" }]", () => c([], [{ name: "a", address: "%IX1.0", type: "INT" }]), /fit/],
    ["[], [{ name: \"a\", type: \"BOOL\" }, { name: \"a\", type: \"BOOL\" }]", () => c([], [{ name: "a", type: "BOOL" }, { name: "a", type: "BOOL" }]), /twice/],
  ])("mirrorCheck refuses %s", (name, run, re) => {
    expect(run()[0], name).toMatch(re);
  });
});

// every gesture at every legal place on a corpus of programs leaves a program the mirrored checker accepts
describe("every_edit_leaves_a_checked_program", () => {
  const timer: Program = { vars, rungs: [[{ contact: "start" }, { timer: "TON", instance: "t1", preset_ms: 3000 }, { coil: "motor" }], [{ contact: "t1.Q" }, { coil: "mem" }]] };
  const counter: Program = { vars, rungs: [[{ contact: "start" }, { counter: "CTU", instance: "c1", preset: 4, reset: "stop" }], [{ compare: ">=", a: "c1.CV", b: 3 }, { move: 5, to: "level" }, { math: "ADD", a: "level", b: 1, to: "level" }]] };
  const nested: Program = {
    vars,
    rungs: [[{ parallel: [[{ parallel: [[{ contact: "start" }], [{ contact: "stop" }]] }, { contact: "mem" }], [{ contact: "motor" }]] }, { parallel: [[{ coil: "motor" }], [{ coil: "mem" }]] }]],
  };
  const corpus: [string, Program][] = [["empty", empty], ["no rungs", { vars, rungs: [] }], ["seal", seal], ["timer", timer], ["counter", counter], ["nested", nested]];
  const slots = (p: Program) => {
    const out: string[] = [];
    const series = (s: Node[], prefix: string) => {
      for (let i = 0; i <= s.length; i++) out.push(`${prefix}.s${i}`);
      s.forEach((n, i) => "parallel" in n && n.parallel.forEach((leg, l) => series(leg, `${prefix}.${i}.${l}`)));
    };
    p.rungs.forEach((r, i) => series(r, `r${i}`));
    return out;
  };
  const elements = (p: Program) => {
    const out: string[] = [];
    const series = (s: Node[], prefix: string) =>
      s.forEach((n, i) => ("parallel" in n ? n.parallel.forEach((leg, l) => series(leg, `${prefix}.${i}.${l}`)) : out.push(`${prefix}.${i}`)));
    p.rungs.forEach((r, i) => series(r, `r${i}`));
    return out;
  };
  const news: Node[] = [
    { contact: "start" }, { contact: "t1.Q" }, { coil: "motor" }, { coil: "start" }, { coil: "mem", mode: "set" }, { timer: "TON", instance: "t9", preset_ms: 10 },
    { counter: "CTD", instance: "c9", preset: 3 }, { compare: ">", a: "level", b: 0 }, { move: 0, to: "level" }, { math: "ADD", a: 0, b: 0, to: "level" },
  ];

  it("starts from accepted programs", () => {
    for (const [name, p] of corpus) expect(mirrorCheck(p), name).toEqual([]);
  });

  it("holds for every gesture", () => {
    let accepted = 0;
    let refused = 0;
    const check = (what: string, e: Edited | Program) => {
      if ("error" in e) return void refused++;
      accepted++;
      expect(mirrorCheck(e), what).toEqual([]);
    };
    for (const [name, p] of corpus) {
      const shown = p.rungs.length === 0 ? { ...p, rungs: [[]] } : p;
      for (const s of slots(shown)) for (const n of news) check(`${name} insertAt ${s} ${JSON.stringify(n)}`, insertAt(shown, s, n));
      for (const e of elements(shown)) {
        for (const n of news) check(`${name} insertAfter ${e}`, insertAfter(shown, e, n));
        check(`${name} remove ${e}`, remove(shown, e));
        check(`${name} addLeg ${e}`, addLeg(shown, e));
        for (const f of elements(shown)) check(`${name} branch ${e} ${f}`, branch(shown, e, f));
        check(`${name} setPreset ${e}`, setPreset(shown, e, 7));
        for (const [field, v] of [["a", "level"], ["b", 3], ["to", "mem"], ["to", "start"], ["contact", "stop"], ["coil", "mem"], ["reset", "mem"], ["move", "level"]] as const)
          check(`${name} setOperand ${e} ${field}`, setOperand(shown, e, field, v));
      }
      for (const s of slots(shown)) check(`${name} remove ${s}`, remove(shown, s));
      shown.rungs.forEach((_, i) => {
        check(`${name} removeRung`, removeRung(shown, i));
        check(`${name} addRung`, addRung(shown, i));
        for (const d of [-1, 1] as const) check(`${name} moveRung`, moveRung(shown, i, d));
      });
      check(`${name} addVar`, addVar(shown, { name: "extra", address: proposeAddress(shown, "BOOL", "out"), type: "BOOL" }));
    }
    // the corpus exercises both outcomes, so neither a vacuous accept nor a vacuous refuse
    expect(accepted).toBeGreaterThan(200);
    expect(refused).toBeGreaterThan(50);
  });
});
