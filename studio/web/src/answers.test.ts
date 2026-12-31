import { describe, expect, it } from "vitest";
import type { BranchRes, BusRes, Margin, NMinus1, OpfResult, OutageRow, PowerReport, Proof, PvCurve, Screen, Sens, ShortCircuit, Violation } from "./api";
import { easier, faultAnswer, growAnswer, loadAnswer, marginAnswer, names, opfAnswer, outageAnswer, proveAnswer, scenarioAnswer, screenAnswer, sensAnswer, violationAnswer, voltAnswer, weakCount, weakMoments, type Volt } from "./answers";
import { paintOf } from "./paint";
import { resultPaint } from "./resultPaint";
import { blockOf, casesFor, limitLine, rulesFor, spelled } from "./safety";

const volt = (name: string, vm: number, status: Volt["status"] = "ok"): Volt => ({ name, vm, vmin: 0.9, vmax: 1.1, status });
const violation = (over: Partial<Violation> = {}): Violation => ({ kind: "thermal", element: "l1", value: 153, limit: 100, tags: [], ...over });
const outage = (element: string, over: Partial<OutageRow> = {}): OutageRow => ({ element, kind: "branch", converged: true, dead_buses: 0, worst_vm: null, worst_loading: null, islands: 1, violations: 0, new_violations: 0, ...over });
const bus = (n: number, vm: number, status: BusRes["status"] = "ok"): BusRes => ({ bus: n, tag: `bus-${n}`, vm, va: 0, vmin: 0.9, vmax: 1.1, status });
const branch = (device: string, loading: number | null, on = true): BranchRes => ({ device, from: 1, to: 2, on, mva: 0, rate_a: 100, rate_c: null, loading, loss_mw: 0, loss_mvar: 0 });
const report = (over: Partial<PowerReport> = {}): PowerReport => ({ kind: "balanced", converged: true, error: null, buses: [], branches: [], totals: { gen_mw: 0, gen_mvar: 0, load_mw: 0, load_mvar: 0, loss_mw: 0, loss_mvar: 0, shunt_mw: 0, shunt_mvar: 0 }, violations: [], ...over });
const opf = (over: Partial<OpfResult> = {}): OpfResult => ({
  converged: true, iterations: 9, cost: 5300, unreached: [], gens: [], branches: [], binding: [],
  buses: [{ name: "bus-1", va_deg: 0, lmp: 24, vm_pu: 1 }, { name: "bus-2", va_deg: 0, lmp: 25, vm_pu: 1 }], ...over,
});

describe("the answer of a power flow", () => {
  it("says that all is well and gives the range, or which bus is out and which way", () => {
    expect(voltAnswer([volt("a", 1), volt("b", 0.95)])).toEqual({ say: "Every bus voltage is inside its limits.", more: ["The lowest is b at 0.950 pu, the highest is a at 1.000 pu."] });
    const bad = voltAnswer([volt("a", 1), volt("b", 0.8, "low"), volt("c", 0, "dead")]);
    expect(bad.say).toBe("2 of 3 bus voltages are outside the limits.");
    // a dark bus has no voltage, so it is not the lowest
    expect(bad.more).toEqual(["Too low: b.", "Dark, with no supply: c.", "The lowest is b at 0.800 pu, the highest is a at 1.000 pu."]);
  });

  it("names the fullest branch, and counts those over the rating", () => {
    expect(loadAnswer([branch("a", 20), branch("b", 65.5)]).say).toBe("Every branch has room. The fullest is b, at 65.5 % of its rating.");
    expect(loadAnswer([branch("a", 120), branch("b", 153), branch("off", 400, false)]).say).toBe("2 branches carry more than the rating. The worst is b, at 153.0 %.");
    expect(loadAnswer([branch("a", null)]).say).toBe("No branch has a rating, so nothing says how full it is.");
  });

  it("takes the worst violation by how far it is over, not by its place in the list", () => {
    const vs = [violation({ kind: "low_voltage", element: "bus-5", value: 0.8, limit: 0.9 }), violation()];
    expect(violationAnswer(vs).say).toBe("2 limits are broken. The worst is l1 (thermal): 153.0 %, limit 100.0 %.");
    expect(violationAnswer([]).say).toMatch(/^No violations\./);
  });
});

describe("the answer of the outages", () => {
  const n1 = (...rows: OutageRow[]): NMinus1 => ({ rows, not_run: 0, skipped: [] });
  it("says which outage is the worst: dark buses before new violations before a split", () => {
    const rows = [outage("split", { islands: 2 }), outage("new", { new_violations: 4, violations: 4 }), outage("dark", { dead_buses: 1, worst_vm: ["bus-9", 0.873] }), outage("fine")];
    const a = outageAnswer(n1(...rows));
    expect(a.say).toBe("3 of 4 outages cause trouble. The worst is to lose dark: 1 bus goes dark.");
    expect(a.more).toEqual(["Lowest voltage then: bus-9 at 0.873 pu."]);
    expect(outageAnswer(n1(outage("a"), outage("b"))).say).toMatch(/^The grid holds: each of the 2 parts/);
  });

  it("says that the DC screen is an estimate, and which outages split the grid", () => {
    const s: Screen = { rows: [{ element: "a", splits: true, worst: null, overloads: 0 }, { element: "b", splits: false, worst: ["c", 97.9], overloads: 0 }] };
    expect(screenAnswer(s)).toEqual({ say: "No outage overloads a branch, by a quick estimate. The fullest: with b out, c goes to about 97.9 %.", more: ["1 outage splits the grid: a."] });
  });
});

describe("the other answers", () => {
  const sc = (kv: boolean): ShortCircuit => ({ unreached: [], zero_seq: null, assumed: { grid: false, gens: [], branches: [] }, rows: [["bus-1", 17.32, 10348], ["bus-7", 1.52, 907]].map(([b, ka, mva]) => ({ bus: b as string, kv: kv ? 345 : null, ik3_pu: 1, ik3_ka: kv ? (ka as number) : null, sk3_mva: mva as number, ik1_pu: null, ik1_ka: null })) });
  it("short circuit: the strongest and the weakest bus, in kA only when every bus has a base voltage", () => {
    expect(faultAnswer(sc(true))).toEqual({ say: "A short circuit is strongest at bus-1: 17.32 kA. A breaker there must be able to cut that.", more: ["It is weakest at bus-7: 1.52 kA. Protection there must still notice it."] });
    expect(faultAnswer(sc(false)).say).toContain("bus-1: 10348 MVA");
  });

  it("sensitivity: the sign is that of the flow as it goes now", () => {
    const s = (flow_mw: number): Sens => ({ branch: "l", flow_mw, buses: [["bus-5", -0.86], ["bus-9", 0.1]], gens: [], outages: [] });
    expect(sensAnswer(s(30)).say).toBe("bus-5 moves l the most: 1 MW more put in there takes 0.86 MW off its flow.");
    expect(sensAnswer(s(-30)).say).toBe("bus-5 moves l the most: 1 MW more put in there adds 0.86 MW to its flow.");
  });

  it("load growth: at least, when the curve has no end", () => {
    const pv = { margin_mw: 468, max_lam: 1.49, nose: true, weakest: "bus-9" } as PvCurve;
    expect(growAnswer(pv).say).toBe("Load can grow by 468 MW (149 percent) before the voltage collapses. The weakest bus is bus-9.");
    expect(growAnswer({ ...pv, nose: false, weakest: null }).say).toBe("Load can grow by at least 468 MW (149 percent).");
  });

  it("a scenario: what it breaks, or that the broken limits were broken before", () => {
    const [good, bad] = [report({ buses: [bus(1, 1)] }), report({ buses: [bus(1, 0.8)], violations: [violation()] })];
    expect(scenarioAnswer(good, bad, bad.violations, []).say).toBe("It breaks 1 new limit. The worst is l1 (thermal): 153.0 %, limit 100.0 %.");
    expect(scenarioAnswer(bad, bad, [], []).say).toBe("It breaks no new limit. 1 limit is broken before and after.");
    expect(scenarioAnswer(bad, good, [], bad.violations)).toEqual({ say: "It breaks no limit. It clears 1 violation.", more: ["Lowest voltage: 0.800 pu at bus-1 before, 1.000 pu at bus-1 after."] });
  });

  it("a list of names ends with how many more there are", () => {
    expect([names([]), names(["a"]), names(["a", "b"]), names(["a", "b", "c", "d", "e"])]).toEqual(["", "a", "a and b", "a, b, c and 2 more"]);
  });
});

describe("the answer of the OPF", () => {
  it("AC: the cost, the saving against now, what is in the way and why the price differs", () => {
    const a = opfAnswer(opf({ now: { cost: 5400, gens: [] }, binding: [{ name: "bus-1", limit: "vmax", mu: 1 }, { name: "g2", limit: "pmax", mu: 1 }] }));
    expect(a.say).toBe("The cheapest way to carry this load costs 5300.00 $/h.");
    expect(a.more).toEqual([
      "The grid costs 5400.00 $/h now, so this saves 100.00 $/h (1.9 %).",
      "Without these limits it could be cheaper: bus-1 is at its highest voltage; g2 is at full power.",
      "One more MW costs 24.00 $/MWh at bus-1 and 25.00 $/MWh at bus-2. The difference: the losses on the way.",
    ]);
  });

  it("more than one part at a limit is at their limit", () => {
    const at = (name: string, limit: "vmax" | "pmax") => ({ name, limit, mu: 1 });
    expect(opfAnswer(opf({ now: null, binding: [at("bus-1", "vmax"), at("bus-6", "vmax"), at("g1", "pmax"), at("g2", "pmax")] })).more![0]).toBe(
      "Without these limits it could be cheaper: bus-1 and bus-6 are at their highest voltage; g1 and g2 are at full power.",
    );
  });

  it("DC: no saving, because DC leaves out the losses", () => {
    const dc = opf({ now: { cost: 5400, gens: [] }, buses: [{ name: "bus-1", va_deg: 0, lmp: 24.04 }, { name: "bus-2", va_deg: 0, lmp: 24.0401 }] });
    expect(opfAnswer(dc).more).toEqual(["The grid costs 5400.00 $/h now. DC leaves out the losses, so run AC to see the true saving.", "No limit is in the way: every line and generator has room.", "One more MW costs 24.04 $/MWh at every bus."]);
  });

  it("a cheaper grid of now is one that runs outside a limit, and a full line is why the price differs", () => {
    const more = opfAnswer(opf({ now: { cost: 5000, gens: [] }, binding: [{ name: "l1", limit: "flow_to", mu: 1 }] })).more!;
    expect(more[0]).toBe("The grid costs 5000.00 $/h now. That is less, because it runs outside a limit.");
    expect(more[2]).toContain("a full line keeps the cheap power away");
    expect(opfAnswer(opf({ now: { cost: 5300.1, gens: [] } })).more![0]).toBe("The grid already runs at the lowest cost.");
    expect(opfAnswer(opf({ now: null })).more).toHaveLength(2);
  });
});

const proof = (moments: [number, number][][], over: Partial<Proof> = {}): Proof => ({
  never: "x", result: moments.length ? "found" : "none found", findings: moments.map((m, i) => ({ provider_tag: `t${i}`, value: 1, hits: 1, moments: m, rtu_point: `p${i}`, sent_at: 0 })),
  searched: { every: 1, for: 10, moments: 10, runs: 10, points: [] }, without_a_write: null, not_searched: [], note: "", ...over,
});
describe("the weak moments of a rule", () => {
  it("a moment counts once, whichever write it is, and both ends of a span count", () => {
    const p = proof([[[0, 2]], [[2, 3], [9, 9]]]);
    expect(weakMoments(p)).toEqual([true, true, true, true, false, false, false, false, false, true]);
    expect(weakCount(p)).toBe(5);
    expect(weakMoments({ never: "x", error: "no" })).toEqual([]);
    expect(weakCount(proof([], { result: "true without a write" }))).toBe(10);
  });

  it("names the easiest rule and the next one, and those that no single write breaks", () => {
    const [low, up, both] = [proof([[[7, 9]]]), proof([[[0, 5]]]), proof([])];
    const a = proveAnswer([{ name: "Lower gate", proof: low }, { name: "Upper gate", proof: up }, { name: "Both valves", proof: both }]);
    expect(a).toEqual({ say: "Upper gate is the easiest to attack: one write is enough, at 6 of 10 moments. Next is Lower gate, at 3.", more: ["No single write does it: Both valves."] });
  });

  it("the same moments: the rule that more writes break is easier; the same writes too is a tie", () => {
    const [one, two] = [proof([[[0, 5]]]), proof([[[0, 5]], [[0, 5]]])];
    expect([one, two].sort(easier)).toEqual([two, one]);
    expect(proveAnswer([{ name: "A", proof: one }, { name: "B", proof: two }]).say).toBe("B is the easiest to attack: one write is enough, at 6 of 10 moments. Next is A, at 6, with 1 write that does it against 2.");
    expect(proveAnswer([{ name: "A", proof: one }, { name: "B", proof: one }]).say).toBe("A and B are equally easy: one write is enough, at 6 of 10 moments.");
  });

  it("says so when nothing breaks, when it happens by itself, and when no rule could be read", () => {
    expect(proveAnswer([{ name: "A", proof: proof([]) }]).say).toMatch(/^No single write breaks a rule\./);
    expect(proveAnswer([{ name: "A", proof: proof([], { result: "true without a write" }) }])).toEqual({ say: "Nothing to attack here: it happens by itself.", more: ["It happens with no attack at all: A."] });
    expect(proveAnswer([{ name: "A", proof: { never: "x", error: "no" } }]).say).toBe("No rule could be tried.");
  });
});

describe("the time to act", () => {
  const margin = (left: number | null, over: Partial<Margin> = {}): Margin => ({
    event: "e", limit: "l", action: "pump.run=false", horizon: 100, result: "last moment", breaks: 72.1, last: 21.9, note: "", curve: null, rtus: { from: "made", names: [], left: [] },
    layers: [{ layer: "HMI person", verdict: left === null ? "not judged" : left < 0 ? "too late" : "in time", left, delay: left === null ? null : 6.2, parts: {} }], ...over,
  });
  it("is what a person has after the delays, in minutes too when it is long", () => {
    expect(marginAnswer(margin(15.7))).toEqual({ say: "A person has 15.7 s to notice, decide and act.", more: ["The plant needs the command 21.9 s after the event at the latest.", "The command itself takes up to 6.2 s on the way.", "With no action the limit breaks 72.1 s after the event."] });
    expect(marginAnswer(margin(1025.3)).say).toBe("A person has 1025.3 s (17 minutes) to notice, decide and act.");
  });

  it("says who cannot save it: a late person, or nobody at all", () => {
    expect(marginAnswer(margin(-0.25)).say).toBe("A person is too late by 0.3 s: nobody at the HMI can save it.");
    expect(marginAnswer(margin(null, { result: "action never helps", last: null })).say).toBe("Nobody can save it with pump.run=false, not even at the first moment.");
    expect(marginAnswer(margin(null, { result: "limit holds", breaks: null, last: null })).say).toBe("Nobody has to act: the limit holds by itself.");
    expect(marginAnswer(margin(null)).say).toBe("There are 21.9 s to do pump.run=false, before the delays of the range.");
  });
});

describe("colours on the canvas", () => {
  const values = [{ name: "a", v: 0, text: "0" }, { name: "b", v: 50, text: "50" }, { name: "c", v: 100, text: "100", mark: "full" }, { name: "x", v: 900, text: "900" }];
  it("a value gets a step of its scale; a device with no block is left out of the scale too", () => {
    const p = paintOf([{ title: "T", hue: "cool", fmt: String, values }], { a: "A", b: "B", c: "C" })!;
    expect(p.scales).toEqual([{ title: "T", hue: "cool", lo: "0", hi: "100" }]);
    expect(p.blocks).toEqual({ A: { text: "0", mark: undefined, hue: "cool", step: 0 }, B: { text: "50", mark: undefined, hue: "cool", step: 2 }, C: { text: "100", mark: "full", hue: "cool", step: 4 } });
  });

  it("values that read the same have the same colour", () => {
    const p = paintOf([{ title: "Price", hue: "cool", fmt: (v) => v.toFixed(2), values: [{ name: "a", v: 24.0401, text: "" }, { name: "b", v: 24.0399, text: "" }] }], { a: "A", b: "B" })!;
    expect([p.blocks["A"]!.step, p.blocks["B"]!.step]).toEqual([1, 1]);
    expect(p.scales[0]).toMatchObject({ lo: "24.04", hi: "24.04" });
  });

  it("a value past the end of a fixed scale has the last colour, and no value has none", () => {
    const p = paintOf([{ title: "L", hue: "warm", span: [0, 100], fmt: String, values: [{ name: "a", v: 153, text: "" }, { name: "b", v: null, text: "off" }] }], { a: "A", b: "B" })!;
    expect(p.blocks).toEqual({ A: { text: "", mark: undefined, hue: "warm", step: 4 }, B: { text: "off", mark: undefined } });
  });

  it("a model with no blocks has nothing to colour", () => {
    expect(paintOf([{ title: "T", hue: "cool", fmt: String, values }])).toBeUndefined();
  });

  const blocks = { "bus-1": "b1", "bus-2": "b2", l1: "line", g1: "gen" };
  it("each view shows its own result", () => {
    const rep = report({ blocks, buses: [bus(1, 1), bus(2, 0.8, "low")], branches: [branch("l1", 153)], violations: [violation()] });
    expect(resultPaint("Buses", { rep })!.blocks["b2"]).toMatchObject({ hue: "cool", step: 0, mark: "too low" });
    expect(resultPaint("Branches", { rep })!.blocks["line"]).toMatchObject({ hue: "warm", step: 4, text: "153 %", mark: "over its rating" });
    expect(resultPaint("Violations", { rep })!.blocks).toEqual({ line: { text: "153.0 %", mark: "thermal" } });
    // no result yet: the canvas stays as it is
    for (const view of ["N-1", "Stability", "OPF"]) expect(resultPaint(view, { rep })).toBeUndefined();
  });

  it("the OPF shows the price, the line loading and the output, and rings what is at a limit", () => {
    const o = opf({
      gens: [{ name: "g1", bus: "bus-1", pg_mw: 89.8, pmin_mw: 0, pmax_mw: 90, mu_pmin: 0, mu_pmax: 0 }],
      branches: [{ name: "l1", pf_mw: 30, pt_mw: -29, qf_mvar: 40, qt_mvar: 0, rate_a_mw: 100, mu_sf: 0, mu_st: 0, mu_angmin: 0, mu_angmax: 0 }],
      binding: [{ name: "bus-2", limit: "vmax", mu: 1 }],
    });
    const p = resultPaint("OPF", { rep: report({ blocks }), opf: o })!;
    expect(p.scales.map((s) => [s.title, s.lo, s.hi])).toEqual([["Price ($/MWh)", "24.00", "25.00"], ["Line loading", "0 %", "100 %"]]);
    expect(p.blocks["b2"]).toMatchObject({ text: "25.00", step: 4, mark: "at its highest voltage" });
    expect(p.blocks["line"]).toMatchObject({ text: "50 %", hue: "warm" }); // 30 MW and 40 MVAr are 50 MVA
    expect(p.blocks["gen"]).toEqual({ text: "90 MW", mark: undefined });
  });

  it("the N-1 view shows the newest of its three results", () => {
    const s = { rep: report({ blocks }), n1: { rows: [outage("l1", { new_violations: 1, worst_loading: ["l2", 80] })], not_run: 0, skipped: [] }, screen: { rows: [{ element: "l1", splits: true, worst: null, overloads: 0 }] } } as const;
    const show = (last: "n1" | "screen") => resultPaint("N-1", { rep: s.rep, n1: { ...s.n1, rows: [...s.n1.rows], skipped: [] }, screen: { rows: [...s.screen.rows] }, last })!.blocks["line"]!.mark;
    expect([show("n1"), show("screen")]).toEqual(["1 new violation", "splits the grid"]);
  });
});

describe("the examples of the Safety tab", () => {
  it("offers only the rules and cases whose tags the model has", () => {
    const lock = ["lock.height", "lowergate.open", "uppergate.open", "lowervalve.open", "uppervalve.open"];
    expect(rulesFor(lock, {}).map((r) => r.name)).toEqual(["Lower gate", "Upper gate", "Both valves"]);
    expect(rulesFor(["tank.level"], {}).map((r) => r.name)).toEqual(["Tank level"]);
    expect(casesFor(["drain.open", "tank.level", "pump.run"]).map((c) => c.ask.limit)).toEqual(["tank.level < 3.5", "tank.level < 3.2"]);
    expect(casesFor(["tank.level"])).toEqual([]);
  });

  it("a grid gets a voltage rule for each load bus, by the name of its block", () => {
    expect(rulesFor([], { "load-1_bus-5": "l5", "bus-5": "bus_5", "bus-1": "bus_1" })).toEqual([{ name: "Bus 5", rule: "bus_5.voltage < 0.9", means: "its voltage falls under 0.9 pu" }]);
  });

  it("a device with a hyphen is spelled as its block, and a minus stays a minus", () => {
    expect(spelled("bus-9.voltage < 0.9 && a.x-b.y > 1", { "bus-9": "bus_9" })).toBe("bus_9.voltage < 0.9 && a.x-b.y > 1");
  });

  it("finds the block of a write: the block with that tag first, then the device", () => {
    const d = [{ id: "br", type: "input", params: { tag: "br23.closed" } }];
    expect(blockOf("br23.closed", { br23: "other" }, d)).toBe("br");
    expect(blockOf("branch-1_1-2.active", { "branch-1_1-2": "l12" }, d)).toBe("l12");
    expect(blockOf("nothing.here", {}, d)).toBeUndefined();
  });

  it("a limit on one tag has a line on the plot, another one has none", () => {
    expect(limitLine("tank.level < 3.5")).toEqual({ at: 3.5, name: "limit 3.5" });
    expect(limitLine("!dam.overtopping")).toBeUndefined();
    expect(limitLine("a.x < 3 && b.y > 2")).toBeUndefined();
  });
});
