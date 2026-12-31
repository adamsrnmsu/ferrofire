import { describe, expect, it } from "vitest";
import { gaps, MARGIN, path, scale, spans } from "./plot";

describe("scale", () => {
  it("scale pads the range", () => {
    const s = scale([0, 1, 2], [[0, 10, 5]], 200, 100);
    // 5% of a span of 10 is 0.5 each side: -0.5 sits on the bottom edge and 10.5 on the top
    expect(s.y(-0.5)).toBeCloseTo(100 - MARGIN.b);
    expect(s.y(10.5)).toBeCloseTo(MARGIN.t);
    expect(s.y(0)).toBeLessThan(100 - MARGIN.b);
    expect(s.x(0)).toBeCloseTo(MARGIN.l);
    expect(s.x(2)).toBeCloseTo(200 - MARGIN.r);
    expect(s.ticks.y.length).toBeGreaterThan(1);
  });

  it("flat series gets ±1", () => {
    const s = scale([0, 1], [[5, 5]], 200, 100);
    expect(s.y(4)).toBeCloseTo(100 - MARGIN.b);
    expect(s.y(6)).toBeCloseTo(MARGIN.t);
  });

  it("ignores non-finite values and takes a fixed time range", () => {
    const s = scale([0, 1], [[NaN, 2, Infinity]], 200, 100, [10, 20]);
    expect(s.y(1)).toBeCloseTo(100 - MARGIN.b);
    expect(s.y(3)).toBeCloseTo(MARGIN.t);
    expect(s.x(10)).toBeCloseTo(MARGIN.l);
    expect(s.x(20)).toBeCloseTo(200 - MARGIN.r);
    expect(scale([], [], 200, 100).y(0)).toBeGreaterThan(0); // nothing to draw is still a valid scale
  });
});

const pts = (d: string) => [...d.matchAll(/([ML])(-?[\d.]+),(-?[\d.]+)/g)].map((m) => ({ c: m[1]!, x: Number(m[2]), y: Number(m[3]) }));

describe("path", () => {
  const id = (v: number) => v;
  it("path breaks on NaN", () => {
    const p = pts(path([0, 1, 2, 3, 4], [1, 2, NaN, 4, 5], id, id));
    expect(p.map((q) => q.c)).toEqual(["M", "L", "M", "L"]);
    expect(p.map((q) => q.x)).toEqual([0, 1, 3, 4]);
  });

  it("path decimates 100k points to ≤ 2 per column", () => {
    const n = 100_000;
    const t = Array.from({ length: n }, (_, i) => i);
    const y = t.map((i) => Math.sin(i / 50) * 100);
    const p = pts(path(t, y, (v) => (v / n) * 500, id));
    const cols = new Map<number, number>();
    for (const q of p) cols.set(Math.floor(q.x), (cols.get(Math.floor(q.x)) ?? 0) + 1);
    expect(Math.max(...cols.values())).toBeLessThanOrEqual(2);
    expect(p.length).toBeLessThanOrEqual(1002);
    // the extremes of a column survive, so a spike is not lost
    const spike = y.slice();
    spike[50_000] = 1e6;
    expect(Math.max(...pts(path(t, spike, (v) => (v / n) * 500, id)).map((q) => q.y))).toBe(1e6);
  });

  it("an empty or all-gap series is an empty path", () => {
    expect(path([], [], id, id)).toBe("");
    expect(path([0, 1], [NaN, NaN], id, id)).toBe("");
  });
});

describe("spans", () => {
  it("gives the time a switch was on, and counts its flips", () => {
    expect(spans([0, 1, 2, 3, 4], [1, 1, 0, 0, 1])).toEqual({ on: [[0, 2], [4, 4]], flips: 2 });
    expect(spans([0, 1], [0, 0])).toEqual({ on: [], flips: 0 });
  });
  it("a hole in the data ends a stretch and is no flip", () => {
    expect(spans([0, 1, 2, 3], [1, NaN, 1, 1])).toEqual({ on: [[0, 1], [2, 3]], flips: 0 });
  });
});

describe("gaps", () => {
  it("runs from the last value to the next one", () => {
    expect(gaps([0, 1, 2, 3, 4, 5], [1, NaN, NaN, 4, NaN, 6])).toEqual([[0, 3], [3, 5]]);
    expect(gaps([0, 1, 2], [NaN, 1, NaN])).toEqual([[0, 1], [1, 2]]);
    expect(gaps([0, 1], [1, 2])).toEqual([]);
  });
});
