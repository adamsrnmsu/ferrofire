import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiError, type OpfResult } from "./api";
import { AnalyzePanel } from "./AnalyzePanel";
import { Opf } from "./Opf";
import { StoreProvider } from "./store";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const h = vi.hoisted(() => ({ power: vi.fn(), opf: vi.fn() }));
vi.mock("./api", async (orig) => ({ ...(await orig<typeof import("./api")>()), analyzePower: h.power, loadScenarios: async () => [], analyzeOpf: h.opf }));
vi.mock("./events", () => ({ connect: () => () => {} }));

const opf = (over: Partial<OpfResult> = {}): OpfResult => ({
  converged: true, iterations: 12, cost: 5216.026, unreached: [],
  buses: [{ name: "bus-1", va_deg: 0, lmp: 17.1 }, { name: "bus-2", va_deg: 5.5, lmp: 17.25 }],
  gens: [
    { name: "gen_1", bus: "bus-1", pg_mw: 89.8, pmin_mw: 10, pmax_mw: 250, mu_pmin: 0, mu_pmax: 0 },
    { name: "gen_2", bus: "bus-2", pg_mw: 134.3, pmin_mw: 10, pmax_mw: 134.3, mu_pmin: 0, mu_pmax: 2.5 },
  ],
  branches: [], binding: [{ name: "gen_2", limit: "pmax", mu: 2.5 }], ...over,
});

let host: HTMLElement;
let root: ReturnType<typeof createRoot>;
beforeEach(() => {
  host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
});
afterEach(async () => {
  await act(() => root.unmount());
});
const show = (o?: OpfResult, busy = false) => act(async () => root.render(createElement(Opf, { opf: o, mode: "dc", setMode() {}, busy, run() {} })));
const text = () => [...host.querySelectorAll(".sub")].map((p) => p.textContent);
const rows = (label: string) => [...host.querySelectorAll(`table[aria-label='${label}'] tbody tr`)].map((r) => [...r.children].map((c) => c.textContent));

describe("Opf", () => {
  it("shows the cost, the iterations and the note", async () => {
    await show(opf());
    expect(text()).toContain("Total cost: 5216.03 $/h. Solved in 12 iterations.");
    expect(text()).toContain("DC OPF: no losses, no reactive power, no voltage limits.");
  });

  it("counts one iteration as one", async () => {
    await show(opf({ iterations: 1 }));
    expect(text()).toContain("Total cost: 5216.03 $/h. Solved in 1 iteration.");
  });

  it("lists each generator and names the limit that binds", async () => {
    await show(opf());
    expect(rows("Dispatch")).toEqual([
      ["gen_1", "bus-1", "89.8", "10.0", "250.0", ""],
      ["gen_2", "bus-2", "134.3", "10.0", "134.3", "Pmax"],
    ]);
  });

  it("lists the price and the angle of each bus", async () => {
    await show(opf());
    expect(rows("Prices")).toEqual([["bus-1", "17.10", "0.00"], ["bus-2", "17.25", "5.50"]]);
  });

  it("lists the binding limits with their units, or says that none binds", async () => {
    await show(opf({ binding: [{ name: "gen_2", limit: "pmax", mu: 2.5 }, { name: "b3", limit: "ang_min", mu: 1 }] }));
    expect(rows("Binding limits")).toEqual([["gen_2", "Pmax", "2.50 $/MWh"], ["b3", "Angle min", "1.00 $/h per degree"]]);
    await show(opf({ binding: [] }));
    expect(text()).toContain("No limit binds.");
    expect(host.querySelector("table[aria-label='Binding limits']")).toBeNull();
  });

  it("names the buses that are not connected", async () => {
    await show(opf({ unreached: ["bus-5"] }));
    expect(text()).toContain("Not connected to the grid: bus-5");
    await show(opf());
    expect(text().join()).not.toContain("Not connected");
  });

  it("shows the AC columns, the branch losses and the units of the AC limits", async () => {
    const dc = opf();
    await show(opf({
      buses: [{ ...dc.buses[0]!, vm_pu: 1.1, lmp_q: -0.0001 }],
      gens: [{ ...dc.gens[0]!, qg_mvar: -12.3, qmin_mvar: null, qmax_mvar: 300 }],
      branches: [{ name: "b1", pf_mw: 10, rate_a_mw: null, mu_sf: 0, mu_st: 0, mu_angmin: 0, mu_angmax: 0, qf_mvar: 1, pt_mw: -9.5, qt_mvar: 0 }],
      binding: [{ name: "gen_1", limit: "qmax", mu: 3 }, { name: "bus-1", limit: "vmax", mu: 2 }, { name: "b1", limit: "flow_to", mu: 1 }],
    }));
    expect(text()).toContain("AC OPF: losses, reactive power and voltage limits. Branch losses 0.50 MW.");
    expect(rows("Dispatch")).toEqual([["gen_1", "bus-1", "89.8", "-12.3", "10.0", "250.0", "-", "300.0", "Qmax"]]);
    expect(rows("Prices")).toEqual([["bus-1", "17.10", "0.00", "1.100", "0.00"]]);
    expect(rows("Binding limits").map((r) => r[2])).toEqual(["3.00 $/MVArh", "2.00 $/h per pu", "1.00 $/MVAh"]);
  });

  it("asks for a run first, and busy turns the button off", async () => {
    await show();
    expect(text()).toContain(" Run the OPF to see the cheapest dispatch.");
    expect(host.querySelector("button")!.disabled).toBe(false);
    await show(undefined, true);
    expect(host.querySelector("button")!.disabled).toBe(true);
  });
});

describe("Opf pictures", () => {
  const cls = (label: string) => [...host.querySelectorAll(`section[aria-label='${label}'] .rk:not(.ends)`)].map((r) => [r.querySelector(".rn")!.textContent, r.querySelector(".rt")!.textContent, r.classList.contains("bad")]);
  const at = (sel: string) => (host.querySelector(sel) as HTMLElement).style;
  it("the answer comes before every table, and the tables are folded", async () => {
    await show(opf({ now: { cost: 5400, gens: [] } }));
    expect(host.querySelector(".answer")!.textContent).toBe("The cheapest way to carry this load costs 5216.03 $/h.");
    expect([...host.querySelectorAll("table")].every((t) => t.closest("details:not([open])"))).toBe(true);
  });

  it("each generator has its bar inside what it can do, and a tick at what it does now", async () => {
    await show(opf({ now: { cost: 5400, gens: [{ name: "gen_1", pg_mw: 50 }, { name: "gen_2", pg_mw: 134.3 }] } }));
    // gen_2 stands at Pmax and does not move
    expect(cls("What each generator should do")).toEqual([["gen_2", "134.3 MWat full power", true], ["gen_1", "89.8 MW (+39.8)", false]]);
    const row = "section[aria-label='What each generator should do'] .rowline:nth-of-type(3)";
    expect([at(`${row} .band`).left, at(`${row} .band`).right, at(`${row} .was`).left]).toEqual(["4%", "calc(0%)", "20%"]);
  });

  it("the price has a picture only where it differs", async () => {
    await show(opf());
    expect(cls("What one more MW costs at each bus").map((r) => r[0])).toEqual(["bus-2", "bus-1"]);
    await show(opf({ buses: [{ name: "bus-1", va_deg: 0, lmp: 24.0401 }, { name: "bus-2", va_deg: 0, lmp: 24.0399 }] }));
    expect(cls("What one more MW costs at each bus")).toEqual([]);
  });

  it("DC and AC of the same load stand side by side; another load starts again", async () => {
    const tiles = () => [...host.querySelectorAll(".tiles dd:not(.sub)")].map((d) => d.textContent);
    const ac = { buses: [{ name: "bus-1", va_deg: 0, lmp: 17, vm_pu: 1, lmp_q: 0 }], gens: [], cost: 5296.69 };
    await show(opf({ now: { cost: 5438.32, gens: [] } }));
    expect(tiles()).toEqual(["5438.32 $/h", "5216.03 $/h", "not run yet"]);
    await show(opf({ ...ac, now: { cost: 5438.35, gens: [] } })); // the governors move the cost a little
    expect(tiles()).toEqual(["5438.35 $/h", "5216.03 $/h", "5296.69 $/h"]);
    await show(opf({ ...ac, now: { cost: 7000, gens: [] } }));
    expect(tiles()).toEqual(["7000.00 $/h", "not run yet", "5296.69 $/h"]);
  });
});

const report = { kind: "balanced", converged: true, error: null, buses: [], branches: [], totals: { gen_mw: 1, load_mw: 1, loss_mw: 0, shunt_mw: 0 }, violations: [] };
const panel = (name: string) => act(async () => root.render(createElement(StoreProvider, null, createElement(AnalyzePanel, { name, onClose() {} }))));
const tab = () => act(async () => void (host.querySelector("#analyze-tab-OPF") as HTMLElement).click());
const runBtn = () => act(async () => void [...host.querySelectorAll("button")].find((b) => b.textContent === "Run OPF")!.click());

describe("AnalyzePanel OPF", () => {
  let call: { resolve(r: OpfResult): void; reject(e: unknown): void };
  beforeEach(() => {
    vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));
    h.power.mockReset().mockResolvedValue(report);
    h.opf.mockReset().mockImplementation(() => new Promise((resolve, reject) => (call = { resolve, reject })));
  });

  it("runs DC by default, and AC when chosen", async () => {
    await panel("a");
    await tab();
    await runBtn();
    expect(h.opf).toHaveBeenLastCalledWith("a", "dc");
    await act(async () => call.resolve(opf()));
    const [dc, ac] = host.querySelectorAll<HTMLInputElement>("[aria-label='OPF model'] input");
    expect(dc!.checked).toBe(true);
    await act(async () => ac!.click());
    // the DC result stays and keeps its note until the next run
    expect(host.textContent).toContain("DC OPF: no losses");
    await runBtn();
    expect(h.opf).toHaveBeenLastCalledWith("a", "ac");
  });

  it("a late opf reply after a new run is dropped", async () => {
    await panel("a");
    await tab();
    await runBtn();
    expect(host.textContent).toContain("Solving the OPF...");
    await panel("b");
    await act(async () => {});
    await tab();
    await act(async () => call.resolve(opf()));
    expect(host.textContent).not.toContain("Total cost");
    expect(host.textContent).not.toContain("Solving the OPF...");
  });

  it("shows the text of a 422 in the view", async () => {
    await panel("a");
    await tab();
    await runBtn();
    await act(async () => call.reject(new ApiError(422, "OPF needs a cost for every generator in service. gen_1 has none.")));
    expect(host.querySelector("[role=alert]")?.textContent).toBe("OPF needs a cost for every generator in service. gen_1 has none.");
  });

  it("a new Analyze run clears the result", async () => {
    await panel("a");
    await tab();
    await runBtn();
    await act(async () => call.resolve(opf()));
    expect(host.textContent).toContain("Total cost");
    await act(async () => void [...host.querySelectorAll("button")].find((b) => b.textContent === "Analyze again")!.click());
    expect(host.textContent).not.toContain("Total cost");
  });
});
