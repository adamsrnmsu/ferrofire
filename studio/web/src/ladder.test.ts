import { describe, expect, it } from "vitest";
import type { Program } from "./api";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { LadderSvg } from "./LadderSvg";
import { CELL_W, clearAllWrites, forcedTags, forceOf, forceWrites, importError, layout, live, type Layout, parsePath, parseProgram, pathOf, PIN_H, setProgramOp, TEXT_H } from "./ladder";

const prog = (rungs: Program["rungs"]): Program => ({ vars: [], rungs });

const seal: Program = {
  vars: [
    { name: "start", address: "%IX0.0", type: "BOOL", desc: "Start button" },
    { name: "stop", address: "%IX0.1", type: "BOOL" },
    { name: "motor", address: "%QX0.0", type: "BOOL" },
  ],
  rungs: [[{ parallel: [[{ contact: "start" }], [{ contact: "motor" }]] }, { contact: "stop", nc: true }, { coil: "motor" }]],
};
const el = (l: Layout, path: string) => l.cells.find((c) => c.path === path)!;
const real = (l: Layout) => l.cells.filter((c) => c.kind !== "slot");

describe("paths", () => {
  it("paths_follow_the_scheme", () => {
    expect(real(layout(seal)).map((c) => c.path)).toEqual(["r0.0.0.0", "r0.0.1.0", "r0.1", "r0.2"]);
  });

  it("slots_follow_the_scheme", () => {
    const l = layout({ vars: [], rungs: [seal.rungs[0]!, []] });
    const slots = l.cells.filter((c) => c.kind === "slot").map((c) => c.path);
    expect(slots).toEqual(
      expect.arrayContaining(["r0.s0", "r0.s1", "r0.s2", "r0.s3", "r0.0.0.s0", "r0.0.0.s1", "r0.0.1.s1", "r1.s0"]),
    );
    expect(slots).toHaveLength(new Set(slots).size);
  });

  it("slots_never_overlap", () => {
    const nested = { parallel: [[{ parallel: [[{ contact: "a" }], [{ contact: "b" }]] }], []] };
    const l = layout({ vars: [], rungs: [seal.rungs[0]!, [nested, { parallel: [[{ contact: "c" }], []] }, { coil: "m" }]] });
    const slots = l.cells.filter((c) => c.kind === "slot");
    for (const a of slots)
      for (const b of slots)
        if (a !== b && a.y === b.y) expect(a.x + a.w <= b.x || b.x + b.w <= a.x, `${a.path} ${b.path}`).toBe(true);
  });

  it("parsePath_roundtrips", () => {
    for (const [p, v] of [
      ["r2", { rung: 2, steps: [] }],
      ["r2.1", { rung: 2, steps: [1] }],
      ["r2.1.0.3", { rung: 2, steps: [1, 0, 3] }],
      ["r2.s1", { rung: 2, steps: [], slot: 1 }],
      ["r2.1.0.s2", { rung: 2, steps: [1, 0], slot: 2 }],
      ["r12.s0", { rung: 12, steps: [], slot: 0 }],
    ] as const) {
      expect(parsePath(p)).toEqual(v);
      expect(pathOf(v.rung, [...v.steps], "slot" in v ? v.slot : undefined)).toBe(p);
    }
    for (const bad of ["", "x1", "r", "r1.", "r1.s", "r1.s1.2", "r1..2"]) expect(() => parsePath(bad)).toThrow(/not a ladder path/);
  });
});

describe("layout", () => {
  it("cell_width_fixed_box_two_cells_parallel_widest_leg", () => {
    const l = layout({
      vars: [],
      rungs: [
        [{ contact: "a" }, { timer: "TON", instance: "t1", preset_ms: 100 }],
        [{ parallel: [[{ contact: "a" }], [{ contact: "b" }, { contact: "c" }]] }, { coil: "m" }],
      ],
    });
    const a = el(l, "r0.0");
    const t = el(l, "r0.1");
    expect(a.w).toBe(CELL_W);
    expect(t.w).toBe(2 * CELL_W);
    expect(t.x).toBe(a.x + a.w);
    // the parallel is two cells wide (its widest leg); the short leg is padded with wire to there
    const b = el(l, "r1.0.1.0");
    const m = el(l, "r1.1");
    expect(el(l, "r1.0.0.0").x).toBe(b.x);
    expect(l.wires).toContainEqual(expect.objectContaining({ x1: b.x + CELL_W, x2: b.x + 2 * CELL_W, y1: el(l, "r1.0.0.0").y + TEXT_H + PIN_H / 2 }));
    // the coil is right-aligned to the right rail
    expect(m.x + m.w).toBe(l.right);
    // rung height is the sum of the leg heights
    expect(l.rungs[1]!.h).toBe(el(l, "r1.0.0.0").h + el(l, "r1.0.1.0").h);
    expect(b.y).toBe(el(l, "r1.0.0.0").y + el(l, "r1.0.0.0").h);
  });

  it("coil_at_tail_aligns_to_right_rail", () => {
    const l = layout(seal);
    const c = el(l, "r0.2");
    expect(c.x + c.w).toBe(l.right);
    // a wire fills any gap between the last element and the rail when the rung does not end in a coil
    const l2 = layout({ vars: [], rungs: [[{ contact: "a" }, { contact: "b" }, { coil: "m" }], [{ contact: "x" }]] });
    const x = el(l2, "r1.0");
    expect(l2.wires).toContainEqual(expect.objectContaining({ x1: x.x + x.w, x2: l2.right }));
    // coils in the legs of a final parallel align too
    const l3 = layout({ vars: [], rungs: [[{ contact: "a" }, { parallel: [[{ coil: "p" }], [{ contact: "q" }, { coil: "r" }]] }]] });
    expect(el(l3, "r0.1.0.0").x + CELL_W).toBe(l3.right);
    expect(el(l3, "r0.1.1.1").x + CELL_W).toBe(l3.right);
  });

  it("odd_shapes_drawn_in_place", () => {
    const l = layout({
      vars: [],
      rungs: [
        [{ coil: "m" }, { contact: "a" }],
        [{ parallel: [[], [{ contact: "b" }]] }, { coil: "n" }],
        [{ parallel: [[{ parallel: [[{ contact: "c" }], [{ contact: "d" }]] }], [{ contact: "e" }]] }],
        [],
        [{ parallel: [] }, { coil: "z" }],
        [{ future: 1 } as never],
      ],
    });
    const p = real(l).map((c) => c.path);
    // the mid-rung coil keeps its place; nothing is reshaped
    expect(p).toEqual(["r0.0", "r0.1", "r1.0.1.0", "r1.1", "r2.0.0.0.0.0", "r2.0.0.0.1.0", "r2.0.1.0", "r4.1", "r5.0"]);
    expect(el(l, "r0.0").x).toBeLessThan(el(l, "r0.1").x);
    expect(el(l, "r0.0").kind).toBe("coil");
    expect(el(l, "r5.0").kind).toBe("unknown");
    // nested parallel: the second leg of the inner one is a row down
    expect(el(l, "r2.0.0.0.1.0").y).toBe(el(l, "r2.0.0.0.0.0").y + el(l, "r2.0.0.0.0.0").h);
    expect(el(l, "r2.0.1.0").y).toBe(el(l, "r2.0.0.0.1.0").y + el(l, "r2.0.0.0.1.0").h);
    // an empty rung is a full-width wire with one slot
    expect(l.wires).toContainEqual(expect.objectContaining({ x1: l.left, x2: l.right, y1: l.rungs[3]!.y + TEXT_H + PIN_H / 2 }));
    expect(l.cells.filter((c) => c.path.startsWith("r3."))).toHaveLength(1);
  });

  it("no_desc_draws_two_lines", () => {
    const l = layout(seal);
    expect(el(l, "r0.0.0.0").lines).toEqual(["Start button", "start", "%IX0.0"]);
    expect(el(l, "r0.1").lines).toEqual(["stop", "%IX0.1"]);
    expect(layout({ vars: [{ name: "a", type: "BOOL" }], rungs: [[{ contact: "a" }, { contact: "ghost" }]] }).cells.map((c) => c.lines).filter((x) => x.length)).toEqual([["a"], ["ghost"]]);
  });

  it("four_text_lines_clear_the_box_top", () => {
    const l = layout({ vars: [{ name: "x", type: "INT", desc: "d", address: "%MW0" }], rungs: [[{ move: 7, to: "x" }]] });
    const c = el(l, "r0.0");
    expect(c.lines).toHaveLength(4);
    // last baseline (12px lines, first at +12) sits above the box top (y + TEXT_H + 2)
    expect(c.y + 12 + 3 * 12).toBeLessThan(c.y + TEXT_H + 2);
  });

  it("long_text_is_cut_to_the_cell_and_keeps_a_tooltip", () => {
    const long = "A very long description indeed";
    const h = renderToStaticMarkup(createElement(LadderSvg, { program: { vars: [{ name: "a", type: "BOOL", desc: long }], rungs: [[{ contact: "a" }]] } }));
    expect(h).toContain(`<title>${long}</title>`);
    expect(h).toContain("A very long des…");
    expect(h).not.toMatch(new RegExp(`>${long}</text>`));
  });

  it("rung_numbers_start_at_001", () => {
    const l = layout({ vars: [], rungs: Array.from({ length: 12 }, () => []) });
    expect(l.rungs.map((r) => r.label).slice(0, 2)).toEqual(["Rung 001", "Rung 002"]);
    expect(l.rungs[11]!.label).toBe("Rung 012");
    expect(l.rungs[1]!.y).toBeGreaterThan(l.rungs[0]!.y + l.rungs[0]!.h - 1);
    expect(l.height).toBeGreaterThan(l.rungs[11]!.y + l.rungs[11]!.h);
  });

  it("empty_program_has_size", () => {
    const l = layout({ vars: [], rungs: [] });
    expect(l.cells).toEqual([]);
    expect(l.width).toBeGreaterThan(l.right);
    expect(l.height).toBeGreaterThan(0);
  });

  it("boxes_have_pins_and_labels", () => {
    const l = layout({
      vars: [{ name: "m", address: "%QX0.0", type: "BOOL" }],
      rungs: [
        [
          { timer: "TON", instance: "t1", preset_ms: 3000 },
          { counter: "CTU", instance: "c1", preset: 5, reset: "r" },
          { counter: "CTD", instance: "c2", preset: 5 },
          { compare: ">", a: "x", b: 3 },
          { move: 7, to: "y" },
          { math: "ADD", a: "x", b: "y", to: "z" },
          { coil: "m", mode: "set" },
        ],
      ],
    });
    const c = (i: number) => el(l, `r0.${i}`);
    expect([c(0).pins, c(0).outs, c(0).title, c(0).lines]).toEqual([["IN", "PT"], ["Q", "ET"], "TON", ["t1", "PT 3000ms"]]);
    expect([c(1).pins, c(1).outs, c(1).lines]).toEqual([["CU", "R", "PV"], ["Q", "CV"], ["c1", "PV 5", "R r"]]);
    expect(c(2).pins).toEqual(["CD", "LD", "PV"]);
    expect(c(2).h).toBe(TEXT_H + 3 * PIN_H);
    expect(c(0).h).toBe(TEXT_H + 2 * PIN_H);
    expect([c(3).kind, c(3).lines, c(3).title]).toEqual(["compare", ["x > 3"], ">"]);
    expect([c(4).lines, c(5).lines]).toEqual([["y", "7 → y"], ["z", "x ADD y → z"]]);
    expect(c(6)).toMatchObject({ mode: "set", kind: "coil", addr: "%QX0.0" });
    expect(layout({ vars: [], rungs: [[{ coil: "a", mode: "normal" }]] }).cells[1]!.mode).toBeUndefined();
  });

  it("a variable preset shows its name without a unit", () => {
    const l = layout({ vars: [{ name: "delay", type: "TIME" }], rungs: [[{ timer: "TON", instance: "t1", preset_ms: "delay" }]] });
    expect(el(l, "r0.0").lines).toEqual(["t1", "PT delay"]);
  });

  it("cells_name_the_power_that_feeds_them", () => {
    const l = layout(seal);
    expect([el(l, "r0.0.0.0").from, el(l, "r0.1").from, el(l, "r0.2").from]).toEqual([undefined, "r0.0", "r0.1"]);
    const vert = l.wires.filter((w) => w.x1 === w.x2);
    expect(vert.map((w) => w.from)).toEqual([undefined, "r0.0"]);
  });
});

describe("ladderLabel", () => {
  it("reads like the spec example", () => {
    const l = layout({ vars: [{ name: "start", address: "%IX0.0", type: "BOOL" }, { name: "m", type: "BOOL" }], rungs: [[], [{ contact: "start" }, { contact: "start", nc: true }, { coil: "m", mode: "reset" }, { timer: "TON", instance: "t", preset_ms: 1 }]] });
    expect(el(l, "r1.0").label).toBe("Rung 2, contact start, normally open, address %IX0.0");
    expect(el(l, "r1.1").label).toBe("Rung 2, contact start, normally closed, address %IX0.0");
    expect(el(l, "r1.2").label).toBe("Rung 2, coil m, reset");
    expect(el(l, "r1.3").label).toBe("Rung 2, timer t, TON");
    expect(el(l, "r0.s0").label).toBe("Rung 1, start of series");
    expect(el(l, "r1.s2").label).toBe("Rung 2, position 2");
  });

  it("names the branch and leg of a slot inside one", () => {
    const l = layout({ vars: [], rungs: [[{ parallel: [[{ contact: "a" }], [{ parallel: [[], [{ contact: "b" }]] }]] }]] });
    expect(el(l, "r0.0.0.s1").label).toBe("Rung 1, branch 1 leg 1, position 1");
    expect(el(l, "r0.0.1.0.1.s0").label).toBe("Rung 1, branch 1 leg 2, branch 1 leg 2, start of series");
  });
});

describe("LadderSvg", () => {
  const html = renderToStaticMarkup(createElement(LadderSvg, { program: seal }));
  it("draws_rails_rungs_and_symbols", () => {
    expect(html).toContain("Rung 001");
    expect(html.match(/class="rail"/g)).toHaveLength(2);
    // three contacts: two verticals each; the NC one adds a slash; the coil is two arcs
    expect(html.match(/class="sym"/g)).toHaveLength(3 * 2 + 1 + 2);
    expect(html.match(/<path/g)).toHaveLength(2);
    // the parallel's vertical connectors
    expect(html.match(/x1="(\d+)" y1="\d+" x2="\1" y2="\d+" class="lw"/g)).toHaveLength(2);
    expect(html).toContain("Start button");
    expect(html).toContain('aria-label="Rung 1, contact stop, normally closed, address %IX0.1"');
  });

  it("draws_p_and_n_in_edge_contacts", () => {
    const p: Program = { vars: [{ name: "a", address: "%IX0.0", type: "BOOL" }], rungs: [[{ contact: "a", edge: "p" }, { contact: "a", edge: "n" }]] };
    const h = renderToStaticMarkup(createElement(LadderSvg, { program: p }));
    expect(h).toContain('aria-label="Rung 1, contact a, rising edge, address %IX0.0"');
    expect(h).toContain('aria-label="Rung 1, contact a, falling edge, address %IX0.0"');
    expect(h).toMatch(/class="pin b">P</);
    expect(h).toMatch(/class="pin b">N</);
  });

  it("draws_s_and_r_in_coils_and_boxes", () => {
    const h = renderToStaticMarkup(
      createElement(LadderSvg, { program: { vars: [], rungs: [[{ coil: "a", mode: "set" }, { coil: "b", mode: "reset" }, { timer: "TON", instance: "t1", preset_ms: 5 }]] } }),
    );
    expect(h).toMatch(/>S<\/text>/);
    expect(h).toMatch(/>R<\/text>/);
    for (const t of [">TON<", ">IN<", ">PT<", ">Q<", ">ET<"]) expect(h).toContain(t);
    expect(h).toContain('class="box"');
  });
});

describe("setProgramOp", () => {
  it("set_program_op_shape", () => {
    const p = prog([[{ coil: "m" }]]);
    expect(setProgramOp("p1", p)).toEqual({ op: "set_program", name: "p1", program: p });
  });
});

describe("parseProgram", () => {
  it("bad_text_applies_nothing", () => {
    for (const bad of ["", "{", "[]", "null", '{"vars": []}', '{"vars": {}, "rungs": []}', '{"vars": [], "rungs": [1]}']) {
      const r = parseProgram("p1", bad);
      expect("error" in r).toBe(true);
      expect("op" in r).toBe(false);
    }
  });

  it("good text gives the op", () => {
    const p = prog([[{ coil: "m" }]]);
    expect(parseProgram("p1", JSON.stringify(p))).toEqual({ op: setProgramOp("p1", p) });
  });
});

describe("live", () => {
  const l = layout(seal);
  // start is false, motor true: the leg with motor passes, the join and the NC stop pass, the coil is fed
  const full: Record<string, number> = {
    "P.start": 0, "P.motor": 1, "P.stop": 0,
    "P.pw.r0.0.0.0": 0, "P.pw.r0.0.1.0": 1, "P.pw.r0.0": 1, "P.pw.r0.1": 1, "P.pw.r0.2": 1,
  };
  it("live_wire_into_next_cell_follows_power_out", () => {
    const v = live(l, full, "P");
    expect(v.wireOn.has("r0.0.1.0")).toBe(true); // rail into the leg
    expect(v.wireOn.has("r0.1")).toBe(true); // the join is on
    const off = live(l, { ...full, "P.pw.r0.0": 0, "P.pw.r0.1": 0 }, "P");
    expect(off.wireOn.has("r0.1")).toBe(false);
    expect(off.wireOn.has("r0.2")).toBe(false);
    expect(off.wireOn.has("r0.0.0.0")).toBe(true); // the rail stays lit
  });
  it("contact_true_independent_of_power", () => {
    const v = live(l, { ...full, "P.pw.r0.0.1.0": 0 }, "P");
    expect([...v.contactTrue]).toEqual(["r0.0.1.0"]); // motor true though its power-out is 0; start, stop false
  });
  it("edge_contact_lit_only_on_the_scan_it_fires", () => {
    const e = layout(prog([[{ contact: "a", edge: "p" }, { coil: "m" }]]));
    expect([...live(e, { "P.a": 1, "P.pw.r0.0": 0 }, "P").contactTrue]).toEqual([]);
    expect([...live(e, { "P.a": 1, "P.pw.r0.0": 1 }, "P").contactTrue]).toEqual(["r0.0"]);
  });
  it("coil_lit_iff_power_in", () => {
    expect([...live(l, full, "P").coilLit]).toEqual(["r0.2"]);
    expect(live(l, { ...full, "P.pw.r0.1": 0, "P.motor": 1 }, "P").coilLit.size).toBe(0);
    const sr = layout(prog([[{ coil: "m", mode: "set" }], [{ contact: "a" }, { coil: "m", mode: "reset" }]]));
    const v = live(sr, { "P.pw.r0.0": 1, "P.pw.r1.0": 0, "P.m": 0 }, "P");
    expect([...v.coilLit]).toEqual(["r0.0"]);
  });
  it("parallel_join_uses_its_own_path", () => {
    const v = live(l, { ...full, "P.pw.r0.0": 0, "P.pw.r0.0.0.0": 1, "P.pw.r0.0.1.0": 1 }, "P");
    expect(v.wireOn.has("r0.1")).toBe(false); // legs lit, the joined power is what feeds the next element
    expect(v.fromOn.has("r0.0")).toBe(false);
    expect(v.fromOn.has("r0.0.0.0")).toBe(true); // a cell's own power-out lights its right lead
  });
  it("timer_et_and_counter_cv_shown", () => {
    const p = layout(prog([[{ timer: "TON", instance: "t1", in: "a", preset_ms: 3000 } as never, { counter: "CTU", instance: "c1", preset: 5 } as never]]));
    const v = live(p, { "P.pw.r0.0": 1, "P.t1.ET": 1500, "P.c1.CV": 4 }, "P");
    expect(v.values).toEqual({ "r0.0": "ET 1500 ms", "r0.1": "CV 4" });
  });
  it("missing_keys_draw_unlit", () => {
    const v = live(l, undefined, "P");
    expect(v.wireOn.size + v.fromOn.size + v.contactTrue.size + v.coilLit.size).toBe(0);
    expect(Object.keys(v.values)).toEqual([]);
    expect(live(l, { "Q.start": 1 }, "P").fromOn.size).toBe(0); // another block's keys
  });
  it("renders_lit_classes_and_values", () => {
    const html = renderToStaticMarkup(createElement(LadderSvg, { program: seal, view: live(l, full, "P") }));
    expect(html).toContain('class="lw on"');
    expect(html).toContain('class="sym on"');
    expect(html).toContain("coilbody on");
    expect(renderToStaticMarkup(createElement(LadderSvg, { program: seal }))).not.toContain(" on");
  });
});

describe("forcing", () => {
  const tags = ["P.force.start", "P.forceval.start", "P.force.stop", "P.forceval.stop", "P.motor"];
  it("first_click_forces_opposite_of_current", () => {
    expect(forceWrites("P", "start", 0)).toEqual({ "P.force.start": 1, "P.forceval.start": 1 });
    expect(forceWrites("P", "start", 1)).toEqual({ "P.force.start": 1, "P.forceval.start": 0 });
  });
  it("forcedTags_counts_flags_that_are_on", () => {
    const m = { "P.force.start": 1, "P.forceval.start": 0, "P.force.stop": 0, "P.forceval.stop": 1, "a.force.b": 1, "P.motor": 1 };
    expect(forcedTags(m)).toEqual(["P.force.start"]);
  });
  it("forceOf_reads_marker_and_value_of_tagged_variables", () => {
    const m = { "P.force.start": 1, "P.forceval.start": 1, "P.force.stop": 0, "P.forceval.stop": 1, "Q.force.start": 1 };
    expect(forceOf(m, tags, "P")).toEqual({ start: { on: true, value: 1 }, stop: { on: false, value: 1 } });
    expect(forceOf({}, tags, "P")).toEqual({ start: { on: false, value: 0 }, stop: { on: false, value: 0 } });
    expect(forceOf(m, ["P.motor"], "P")).toEqual({});
  });
  it("clear_all_writes_every_force_to_0", () => {
    expect(clearAllWrites("P", ["start", "stop"])).toEqual({ "P.force.start": 0, "P.force.stop": 0 });
  });
  it("import_error_names_file_and_reason", () => {
    expect(importError("a.xml", "pou `Main` is reserved")).toBe("a.xml is outside the supported ladder subset: pou `Main` is reserved");
  });
  it("forced_contact_draws_F_and_differs_in_colour", () => {
    const l = layout(seal);
    const force = { forced: { start: { on: true, value: 1 } }, can: new Set(["start", "stop"]), onClick() {}, onClear() {} };
    const h = renderToStaticMarkup(createElement(LadderSvg, { program: seal, force }));
    expect(h.match(/>F<\/text>/g)).toHaveLength(1);
    expect(h).toContain("sym forced");
    expect(h).not.toContain("Only inputs");
    expect(renderToStaticMarkup(createElement(LadderSvg, { program: seal }))).not.toContain(">F<");
    expect(l.cells.length).toBeGreaterThan(0);
  });
});
