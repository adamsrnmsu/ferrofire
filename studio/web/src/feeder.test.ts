import { describe, expect, it } from "vitest";
import { amps, counts, findBus, grouped, groupState, level, linkState, near, partName, phaseNames, places, power, tap, tree, volts, type Feeder, type Hung, type Link } from "./feeder";

const link = (from: number, to: number, o: Partial<Link> = {}): Link => ({ kind: "line", device: `branch_${from}${to}`, from, to, phases: [1, 2, 3], on: true, winding: null, ...o });
const feeder = (names: string[], links: Link[], hung: Hung[] = [], source = 0): Feeder => ({ name: "f", vmin: 0.95, vmax: 1.05, source, buses: names.map((name) => ({ name, kv: 2.4, phases: [1, 2, 3] })), links, hung });

//   0 - 1 - 2 - 3 - 4
//       |   +- 5
//       +- 6 - 7
const small = () => feeder(["src", "a", "b", "c", "d", "e", "g", "h"], [link(0, 1), link(1, 2), link(2, 3), link(3, 4), link(5, 2), link(1, 6), link(6, 7)]);
/** A line of `n` buses with one more bus on each. */
const comb = (n: number) => {
  const links: Link[] = [];
  for (let i = 0; i < n; i++) links.push(...(i ? [link(i - 1, i)] : []), link(i, n + i));
  return feeder(Array.from({ length: 2 * n }, (_, i) => `b${i}`), links);
};
/** All spots, and all the spots that the line down from a bus to its last branch takes. */
const taken = (f: Feeder, p: ReturnType<typeof places>, t = tree(f)) => {
  const out: string[] = [];
  for (const [b, { col, row }] of p.at) {
    const last = Math.max(row, ...t.kids[b]!.flatMap((k) => p.at.get(k)?.row ?? []));
    for (let r = row; r <= last; r++) out.push(`${col},${r}`);
  }
  return out;
};

describe("tree", () => {
  it("starts at the source, whichever way the file has a line", () => {
    const t = tree(small());
    expect(t.parent).toEqual([-1, 0, 1, 2, 3, 2, 1, 6]);
    expect(t.size).toEqual([8, 7, 4, 2, 1, 1, 2, 1]);
  });
  it("does not go through a switch that the file has open, but keeps the buses behind it", () => {
    const f = feeder(["s", "a", "b"], [link(0, 1), link(1, 2, { kind: "switch", on: false })]);
    expect(tree(f).parent).toEqual([-1, 0, -1]);
    expect(places(tree(f), near(tree(f), 0)).at.get(2)).toEqual({ col: 0, row: 1 });
  });
});

describe("places", () => {
  it("the biggest branch goes straight on and the others go below it", () => {
    const t = tree(small());
    const { at, cuts } = places(t, near(t, 0));
    expect([0, 1, 2, 3, 4].map((b) => at.get(b))).toEqual([0, 1, 2, 3, 4].map((col) => ({ col, row: 0 })));
    expect([at.get(5), at.get(6), at.get(7)]).toEqual([{ col: 3, row: 1 }, { col: 2, row: 2 }, { col: 3, row: 2 }]);
    expect(cuts).toEqual([]);
  });
  it("no bus is on another bus or on the line down to a branch", () => {
    for (const f of [small(), comb(40)]) {
      const t = tree(f);
      const p = places(t, near(t, 0));
      expect(p.at.size).toBe(f.buses.length);
      const all = taken(f, p);
      expect(new Set(all).size).toBe(all.length);
    }
  });
  it("shows a big feeder in parts and says how many buses are out of it, on both sides", () => {
    const f = comb(2000);
    const t = tree(f);
    const shown = near(t, 1000, 100);
    expect(shown.size).toBe(100);
    expect(shown.has(1000)).toBe(true);
    const { at, cuts } = places(t, shown);
    expect(at.size).toBe(100);
    expect(cuts.filter((c) => c.up)).toHaveLength(1);
    expect(cuts.reduce((s, c) => s + c.count, 0)).toBe(4000 - 100);
    // a box leads to a bus that is not in the picture yet
    for (const c of cuts) expect([shown.has(c.at), shown.has(c.to)]).toEqual([true, false]);
  });
  it("draws a small feeder whole", () => {
    const t = tree(small());
    expect(near(t, 4, 8).size).toBe(8);
    expect(near(t, 4, 3)).toEqual(new Set([4, 3, 2]));
  });
});

describe("what a run says", () => {
  const f = small();
  const at = (...pu: number[]) => level(f.buses[1]!, f, Object.fromEntries(pu.map((x, k) => [`bus_a.voltage_mag_p${k + 1}`, x])));
  it("a bus shows its worst phase, with a word when it is out of the limits", () => {
    expect(at(1, 1.01, 0.94)).toEqual({ pu: 0.94, tone: "cool4", word: "low" });
    expect(at(1, 1.06, 0.96)).toEqual({ pu: 1.06, tone: "warm4", word: "high" });
    expect(at(1, 1.001, 0.999)).toMatchObject({ tone: "even" });
    expect(at(0.98, 1, 1)).toEqual({ pu: 0.98, tone: "cool0" });
    expect(at(1.04, 1, 1)).toEqual({ pu: 1.04, tone: "warm1" });
  });
  it("a bus with no voltage is dark, and one dead phase does not hide the others", () => {
    expect(at(0, 0, 0)).toEqual({ pu: 0, tone: "dark", word: "dark" });
    expect(at(0, 1, 0.96)).toMatchObject({ pu: 0.96 });
  });
  it("a bus shows nothing without a run", () => {
    expect(level(f.buses[1]!, f, undefined)).toBeUndefined();
    expect(volts(f.buses[1]!, undefined)).toEqual([]);
  });
  it("a switch is open, closed or open in part, and from the file without a run", () => {
    const s = link(0, 1, { kind: "switch", device: "branch_s" });
    expect(linkState(s, undefined)).toBe("closed");
    expect(linkState({ ...s, on: false }, undefined)).toBe("open");
    expect(linkState(s, { "branch_s.active": 0 })).toBe("open");
    expect(linkState({ ...s, on: false }, { "branch_s.active": 1 })).toBe("closed");
    expect(linkState(s, { "branch_s.active": 1, "branch_s.active_p1": 1, "branch_s.active_p2": 0, "branch_s.active_p3": 1 })).toBe("partly open");
    expect(linkState(s, { "branch_s.active": 1, "branch_s.active_p1": 0, "branch_s.active_p2": 0, "branch_s.active_p3": 0 })).toBe("open");
  });
  it("a regulator per phase is one thing in the picture", () => {
    const regs = [1, 2, 3].map((p) => link(p === 2 ? 1 : 0, p === 2 ? 0 : 1, { kind: "regulator", device: `transformer_r${p}`, phases: [p], winding: 2 }));
    const g = grouped(feeder(["s", "a"], [...regs, link(0, 1)]), new Set([0, 1]));
    expect(g.map((ls) => ls.length)).toEqual([3, 1]);
    expect(grouped(feeder(["s", "a"], regs), new Set([0]))).toEqual([]);
    expect(groupState(regs, {})).toBe("closed");
    expect(groupState(regs, { "transformer_r2.active": 0 })).toBe("partly open");
    expect(tap(regs[0]!, { "transformer_r1.tap_setting_wdg2": 1.05 })).toBe(1.05);
    expect(tap(link(0, 1), { "branch_01.tap_setting_wdg2": 1.05 })).toBeUndefined();
  });
  it("reads the current of a line at its start and of a transformer at its first winding", () => {
    expect(amps(link(0, 1, { phases: [1, 3] }), { "branch_01.current_mag_src_p1": 5, "branch_01.current_mag_src_p3": 7 })).toEqual([5, 7]);
    expect(amps(link(0, 1, { kind: "transformer", device: "transformer_t", phases: [2] }), { "transformer_t.current_mag_wdg1_p2": 9 })).toEqual([9]);
    expect(amps(link(0, 1), undefined)).toEqual([]);
  });
  it("the power of a load and of a capacitor is of the run, else of the file", () => {
    const load: Hung = { kind: "load", device: "load_x", bus: 0, kw: 100, kvar: 50, on: true };
    expect(power(load, undefined)).toBe(100);
    expect(power(load, { "load_x.real_power_p1": 40, "load_x.real_power_p2": 41 })).toBe(81);
    expect(power({ ...load, kind: "capacitor", device: "shunt_c", kvar: 600 }, { "shunt_c.reactive_power_p1": -590 })).toBe(590);
  });
});

describe("words", () => {
  it("finds the whole name first, then a start, then a part of it", () => {
    const f = feeder(["m710", "x71", "71", "712"], []);
    expect(["71", " 712 ", "7", "M71", "10", "zz", ""].map((q) => findBus(f, q))).toEqual([2, 3, 2, 0, 0, undefined, undefined]);
  });
  it("says what is in the file, one or many", () => {
    const h: Hung = { kind: "load", device: "load_x", bus: 0, kw: 1, kvar: 0, on: true };
    expect(counts(feeder(["a", "b"], [link(0, 1), link(0, 1, { kind: "switch" }), link(0, 1, { kind: "switch" })], [h, h, h]))).toBe("2 buses, 3 loads, 2 switches, 1 line");
    expect(phaseNames([1, 3, 0])).toEqual(["A", "C", "N"]);
    expect(partName("branch_sw_3")).toBe("sw_3");
  });
});
