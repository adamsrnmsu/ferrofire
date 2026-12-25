import { describe, expect, it } from "vitest";
import { COL, ROW, rangeLayout } from "./rangeLayout";

const n = (host: string, role: string) => ({ host, role });
const nodes = [n("prov", "provider"), n("rtu-1", "fd-server"), n("rtu-2", "fd-server"), n("fep", "fep"), n("scada", "scada-server"), n("hmi", "hmi"), n("r1", "plain")];

describe("rangeLayout", () => {
  it("gives the same positions for the same input", () => {
    expect(rangeLayout(nodes)).toEqual(rangeLayout([...nodes]));
  });
  it("uses one column for each role group", () => {
    const p = rangeLayout(nodes);
    const col = (h: string) => p[h]!.x;
    expect(new Set([col("rtu-1"), col("rtu-2"), col("fep")]).size).toBe(1);
    expect(new Set([col("scada"), col("hmi")]).size).toBe(1);
    expect(new Set([col("prov"), col("rtu-1"), col("scada"), col("r1")]).size).toBe(4);
    expect(col("prov")).toBeLessThan(col("rtu-1"));
    expect(col("rtu-1")).toBeLessThan(col("scada"));
    expect(col("scada")).toBeLessThan(col("r1"));
  });
  it("leaves no gap for a group with no host", () => {
    const p = rangeLayout([n("a", "provider"), n("b", "plain")]);
    expect(p.b!.x - p.a!.x).toBe(rangeLayout([n("a", "provider"), n("b", "hmi")]).b!.x - p.a!.x);
  });
  it("never puts two hosts at one place", () => {
    const seen = new Set(Object.values(rangeLayout(nodes)).map((q) => `${q.x},${q.y}`));
    expect(seen.size).toBe(nodes.length);
  });
  it("puts the OPC UA gateway in the scada column", () => {
    const p = rangeLayout([n("a", "provider"), n("s", "scada-server"), n("g", "opc-gateway")]);
    expect(p.g!.x).toBe(p.s!.x);
  });
  it("sends an unknown role to the last column", () => {
    const p = rangeLayout([n("a", "provider"), n("x", "weird")]);
    expect(p.x!.x).toBeGreaterThan(p.a!.x);
  });
  it("wraps a large range into columns by role: no overlap, stable order", () => {
    const roles = (i: number) => (i < 4 ? "provider" : i < 160 ? "fd-server" : i < 180 ? "hmi" : "plain");
    const big = Array.from({ length: 200 }, (_, i) => n(`h-${i}`, roles(i)));
    const p = rangeLayout(big);
    expect(new Set(Object.values(p).map((q) => `${q.x},${q.y}`)).size).toBe(200);
    const xs = (role: string) => big.filter((h) => h.role === role).map((h) => p[h.host]!.x);
    const order = ["provider", "fd-server", "hmi", "plain"];
    for (let i = 1; i < order.length; i++) expect(Math.min(...xs(order[i]!))).toBeGreaterThan(Math.max(...xs(order[i - 1]!)));
    const w = Math.max(...Object.values(p).map((q) => q.x)) + COL;
    const h = Math.max(...Object.values(p).map((q) => q.y)) + ROW;
    expect(w).toBeGreaterThan(h);
    // h-9 is above h-10, and in a wrapped group the order of the input does not matter
    expect(p["h-10"]!.y - p["h-9"]!.y).toBe(ROW);
    const q = rangeLayout([...big].reverse());
    for (const x of big.filter((m) => m.role === "fd-server")) expect(q[x.host]).toEqual(p[x.host]);
  });
});
