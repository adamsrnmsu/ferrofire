import { describe, expect, it } from "vitest";
import { busLabel, byChange, comparePlots, editLabel, failBanner, feederNotes, flowText, fmtChange, fmtLoading, fmtNum, fmtRating, fmtViolation, outageBad, powerElements, problemText, sortViolations, worstFirst } from "./analyze";
import type { FixList, TagInfo, Trace, BranchRes, ElemRes, FeederReport, OutageRow, Violation } from "./api";

const br = (device: string, loading: number | null): BranchRes => ({ device, from: 1, to: 2, on: true, mva: 0, rate_a: null, rate_c: null, loading, loss_mw: 0, loss_mvar: 0 });

const el = (o: Partial<ElemRes>): ElemRes => ({ device: "branch_650632", role: "line", on: true, amps: 0, phase: 1, norm_amps: 400, emerg_amps: 600, loading: null, ...o });
const feeder = (o: Partial<FeederReport>): FeederReport => ({ kind: "feeder", converged: true, error: null, vmin: 0.95, vmax: 1.05, ratings: true, nodes: [], elements: [], violations: [], ...o });

const row = (o: Partial<OutageRow>): OutageRow => ({ element: "e", kind: "branch", converged: true, dead_buses: 0, worst_vm: null, worst_loading: null, islands: 1, violations: 0, new_violations: 0, ...o });

describe("analyze helpers", () => {
  it("outageBad marks a row by new violations, dead buses, a split or no convergence, not by the base violations", () => {
    expect(outageBad(row({ violations: 5 }))).toBe(false);
    expect(outageBad(row({ violations: 5, new_violations: 1 }))).toBe(true);
    expect(outageBad(row({ dead_buses: 1 }))).toBe(true);
    expect(outageBad(row({ islands: 2 }))).toBe(true);
    expect(outageBad(row({ converged: false }))).toBe(true);
  });
  it("worstFirst sorts by loading, null last, ties keep their order", () => {
    const out = worstFirst([br("a", null), br("b", 50), br("c", 90), br("d", 50), br("e", null)]);
    expect(out.map((x) => x.device)).toEqual(["c", "b", "d", "a", "e"]);
  });
  it("worstFirst does not change its input", () => {
    const a = [br("a", 1), br("b", 2)];
    worstFirst(a);
    expect(a.map((x) => x.device)).toEqual(["a", "b"]);
  });
  it("worstFirst sorts element rows the same way", () => {
    const out = worstFirst([el({ device: "a", loading: null }), el({ device: "b", loading: 10 }), el({ device: "c", loading: 99 }), el({ device: "d", loading: 10 })]);
    expect(out.map((x) => x.device)).toEqual(["c", "b", "d", "a"]);
  });
  it("fmtRating gives the rating, or the reason there is none", () => {
    expect(fmtRating(el({ role: "switch" }), true)).toBe("switch, not rated");
    expect(fmtRating(el({ role: "regulator" }), false)).toBe("regulator, not rated");
    expect(fmtRating(el({}), true)).toBe("400 A, emergency 600 A");
    expect(fmtRating(el({}), false)).toBe("unknown");
    expect(fmtRating(el({ emerg_amps: 0 }), true)).toBe("400 A");
    expect(fmtRating(el({ norm_amps: 400, emerg_amps: null }), true)).toBe("400 A");
    expect(fmtRating(el({ norm_amps: null }), true)).toBe("no rating");
    expect(fmtRating(el({ norm_amps: 0 }), true)).toBe("no rating");
    expect(fmtRating(el({ norm_amps: 399.6, emerg_amps: 0 }), true)).toBe("400 A");
  });
  it("feederNotes names the limits, and says when the ratings are unknown", () => {
    expect(feederNotes(feeder({}))).toEqual(["Feeder report: voltage and current only. Limits 0.950 to 1.050 pu."]);
    expect(feederNotes(feeder({ vmin: 0.99, vmax: 1, ratings: false }))).toEqual([
      "Feeder report: voltage and current only. Limits 0.990 to 1.000 pu.",
      "Ratings unknown: this feeder file has no NormAmps. Export it again with tools/dss-export.",
    ]);
  });
  it("fmtNum shows a dash for null (JSON null stands for NaN)", () => {
    expect(fmtNum(null)).toBe("-");
    expect(fmtNum(1.23456)).toBe("1.235");
    expect(fmtNum(1.23456, 1)).toBe("1.2");
  });
  it("fmtLoading", () => {
    expect(fmtLoading(null)).toBe("no limit");
    expect(fmtLoading(87.46)).toBe("87.5 %");
  });
  it("failBanner prints the error once", () => {
    expect(failBanner("Power flow did not converge")).toBe("Power flow did not converge");
    expect(failBanner("singular matrix")).toBe("singular matrix");
    expect(failBanner(null)).toBe("Power flow did not converge");
  });
  it("busLabel", () => {
    expect(busLabel("no_limit")).toBe("no limit");
    expect(busLabel("ok")).toBe("ok");
    expect(busLabel("low")).toBe("low");
    expect(busLabel("high")).toBe("high");
    expect(busLabel("dead")).toBe("dead");
  });
  it("fmtViolation shows a unit and keeps a near miss apart from its limit", () => {
    const v = fmtViolation({ kind: "low_voltage", value: 0.8996, limit: 0.9 });
    expect(v).toEqual({ value: "0.8996 pu", limit: "0.9000 pu" });
    expect(fmtViolation({ kind: "high_voltage", value: 1.1, limit: 1.05 }).value).toBe("1.1000 pu");
    expect(fmtViolation({ kind: "thermal", value: 185.07, limit: 100 })).toEqual({ value: "185.1 %", limit: "100.0 %" });
    expect(fmtViolation({ kind: "q_limit", value: 310.456, limit: 300 })).toEqual({ value: "310.46 MVAr", limit: "300.00 MVAr" });
  });
  it("fmtViolation adds decimals when value and limit would print the same", () => {
    expect(fmtViolation({ kind: "thermal", value: 100.04, limit: 100 })).toEqual({ value: "100.04 %", limit: "100.00 %" });
    expect(fmtViolation({ kind: "low_voltage", value: 0.89996, limit: 0.9 })).toEqual({ value: "0.89996 pu", limit: "0.90000 pu" });
    expect(fmtViolation({ kind: "thermal", value: 100, limit: 100 })).toEqual({ value: "100.0 %", limit: "100.0 %" });
  });
  it("sortViolations puts bus-2 before bus-10 inside a kind and keeps the kind order", () => {
    const v = (kind: Violation["kind"], element: string): Violation => ({ kind, element, value: 0, limit: 0, tags: [] });
    const out = sortViolations([v("low_voltage", "bus-10"), v("thermal", "line-9"), v("low_voltage", "bus-2"), v("thermal", "line-10")]);
    expect(out.map((x) => x.element)).toEqual(["bus-2", "bus-10", "line-9", "line-10"]);
  });
  it("editLabel names an outage, a load factor and a write", () => {
    expect(editLabel({ kind: "outage", element: "branch-1_4-5" })).toBe("branch-1_4-5 out");
    expect(editLabel({ kind: "outage", element: "generator-2" })).toBe("generator-2 out");
    expect(editLabel({ kind: "load_scale", factor: 1.2 })).toBe("load x 1.2");
    expect(editLabel({ kind: "write", tag: "trip", value: true })).toBe("trip = true");
  });
  it("fmtChange signs a change and has no sign for a zero", () => {
    expect(fmtChange(0.0123)).toBe("+0.012");
    expect(fmtChange(-0.5)).toBe("-0.500");
    expect(fmtChange(-0.0001)).toBe("0.000");
    expect(fmtChange(0.0001)).toBe("0.000");
    expect(fmtChange(1.26, 1)).toBe("+1.3");
    expect(fmtChange(null)).toBe("-");
  });
  it("byChange puts the largest absolute change first, null last, and keeps the order of equal ones", () => {
    const out = byChange([{ n: "a", c: 2 }, { n: "b", c: null }, { n: "c", c: -3 }, { n: "d", c: 2 }, { n: "e", c: null }], (r) => r.c);
    expect(out.map((r) => r.n)).toEqual(["c", "a", "d", "b", "e"]);
  });
  it("powerElements lists the devices that have an active tag, branches or generators", () => {
    const t = (tag: string): TagInfo => ({ tag, kind: "analog", writable: false, min: null, max: null, refused: null });
    const tags = ["branch-1_4-5.active", "branch-1_4-5.current", "bus-5.voltage", "generator-2.active", "branch-2_3-4.active"].map(t);
    expect(powerElements(tags, "branch")).toEqual(["branch-1_4-5", "branch-2_3-4"]);
    expect(powerElements(tags, "generator")).toEqual(["generator-2"]);
    expect(powerElements([t("tank.level")], "branch")).toEqual([]);
  });
  it("comparePlots gives one plot for each scenario tag, base first", () => {
    const tr = (series: Record<string, number[]>): Trace => ({ t: [0, 1], series, refused: [] });
    const out = comparePlots(tr({ a: [1, 2], b: [3, 4] }), tr({ a: [1, 5], b: [3, 6] }));
    expect(out.map((p) => p.tag)).toEqual(["a", "b"]);
    expect(out[0]!.lines).toEqual([{ name: "base", y: [1, 2] }, { name: "scenario", y: [1, 5] }]);
  });
});

describe("problemText", () => {
  const v: Violation = { kind: "low_voltage", element: "bus-5", value: 0.9, limit: 0.95, tags: [] };
  it("names each problem", () => {
    expect(problemText({ problem: "violation", violation: v, fixes: [] } as FixList)).toBe("low voltage at bus-5: 0.9000 pu (limit 0.9500 pu)");
    expect(problemText({ problem: "island", buses: [2, 7], fixes: [] })).toBe("Dead buses: 2, 7");
    expect(problemText({ problem: "not_converged", fixes: [] })).toBe("The power flow does not converge");
  });
});

describe("flowText", () => {
  it("names the direction", () => {
    expect(flowText({ flow_mw: 41.24 }, 4, 5)).toBe("Flow 41.2 MW from bus 4 to bus 5");
    expect(flowText({ flow_mw: -41.24 }, 4, 5)).toBe("Flow 41.2 MW from bus 5 to bus 4");
  });
});
