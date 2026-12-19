import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { describe, expect, it } from "vitest";
import type { ShortCircuit as Sc } from "./api";
import { ShortCircuit } from "./ShortCircuit";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const sc = (over: Partial<Sc> = {}, row = {}): Sc => ({
  rows: [{ bus: "bus-1", kv: 16.5, ik3_pu: 4.5, ik3_ka: 15.75, sk3_mva: 450, ik1_pu: 3.1, ik1_ka: 10.86, ...row }],
  unreached: [],
  zero_seq: null,
  assumed: { grid: false, gens: [], branches: [] },
  ...over,
});
async function show(s: Sc): Promise<HTMLElement> {
  const host = document.createElement("div");
  await act(async () => createRoot(host).render(createElement(ShortCircuit, { sc: s })));
  return host;
}
const cells = (h: HTMLElement) => [...h.querySelectorAll("tbody td")].map((c) => c.textContent);

describe("ShortCircuit", () => {
  it("shows kA and MVA for a bus with a base voltage", async () => {
    const h = await show(sc());
    expect([...h.querySelectorAll("th")].map((c) => c.textContent)).toEqual(["Bus", "kV", "3-phase kA", "3-phase MVA", "Line to ground kA"]);
    expect(cells(h)).toEqual(["bus-1", "16.5", "15.75", "450.0", "10.86"]);
    expect(h.querySelectorAll(".sub")).toHaveLength(0);
  });

  it("falls back to per unit when kv is null, and a null line to ground is a dash", async () => {
    expect(cells(await show(sc({}, { kv: null, ik3_ka: null, ik1_ka: null })))).toEqual(["bus-1", "-", "4.500 pu", "450.0", "3.100 pu"]);
    expect(cells(await show(sc({}, { ik1_pu: null, ik1_ka: null })))[4]).toBe("-");
  });

  it("shows the zero sequence note, the assumed line and the unreached buses", async () => {
    const h = await show(sc({ zero_seq: "No path to ground for: bus-7", unreached: ["bus-5", "bus-6"], assumed: { grid: true, gens: ["g1", "g2", "g3"], branches: Array.from({ length: 9 }, (_, i) => `b${i}`) } }));
    const t = [...h.querySelectorAll(".sub")].map((p) => p.textContent);
    expect(t).toEqual(["No path to ground for: bus-7", "Typical values used for: grid, 3 generators, 9 branches", "Not connected to the grid: bus-5, bus-6"]);
  });

  it("uses the singular for one device and skips what is not assumed", async () => {
    const h = await show(sc({ assumed: { grid: false, gens: ["g1"], branches: ["b1"] } }));
    expect(h.querySelector(".sub")?.textContent).toBe("Typical values used for: 1 generator, 1 branch");
  });
});
