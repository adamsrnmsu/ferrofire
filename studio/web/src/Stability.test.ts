import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiError, type PvCurve, type QvCurve } from "./api";
import { AnalyzePanel } from "./AnalyzePanel";
import { Stability, weakestBuses } from "./Stability";
import { StoreProvider } from "./store";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const h = vi.hoisted(() => ({ power: vi.fn(), pv: vi.fn(), qv: vi.fn() }));
vi.mock("./api", async (orig) => ({ ...(await orig<typeof import("./api")>()), analyzePower: h.power, loadScenarios: async () => [], analyzePv: h.pv, analyzeQv: h.qv }));
vi.mock("./events", () => ({ connect: () => () => {} }));
vi.mock("./PlotChart", async (orig) => ({ ...(await orig<typeof import("./PlotChart")>()), Plot: ({ title, lines }: { title: string; lines: { name: string }[] }) => createElement("div", { "data-plot": title }, lines.map((l) => l.name).join(",")) })); // no layout in jsdom

const pv = (over: Partial<PvCurve> = {}): PvCurve => ({
  buses: [{ name: "bus-1", load_bus: false }, { name: "bus-5", load_bus: true }, { name: "bus-6", load_bus: true }],
  lam: [0, 0.6], load_mw: [315, 508], vm: [[1, 0.98, 0.99], [1, 0.7, 0.8]], base_load_mw: 315, max_lam: 0.612, margin_mw: 1234.4,
  nose: true, weakest: "bus-5", stop: null, unreached: [], ...over,
});
const qv = (over: Partial<QvCurve> = {}): QvCurve => ({ bus: "bus-5", v0: 0.98, v: [0.9, 1], q_mvar: [-45.6, 10], q_min_mvar: -45.6, v_at_q_min: 0.9, min_found: true, stop: null, ...over });

let host: HTMLElement;
let root: ReturnType<typeof createRoot>;
beforeEach(() => {
  host = document.createElement("div");
  root = createRoot(host);
});
afterEach(async () => {
  await act(() => root.unmount());
});
const show = (p?: PvCurve, q?: QvCurve, busy = false) => act(async () => root.render(createElement(Stability, { pv: p, qv: q, busy, runPv() {}, runQv() {} })));
const text = () => [...host.querySelectorAll(".sub, .answer")].map((p) => p.textContent);
const btn = (n: string) => [...host.querySelectorAll("button")].find((b) => b.textContent === n)!;

describe("Stability", () => {
  it("shows the margin, the weakest bus, the limits sentence and a stop text", async () => {
    await show(pv({ stop: "The curve ends there." }));
    expect(text()).toContain("Load can grow by 1234 MW (61 percent) before the voltage collapses. The weakest bus is bus-5.");
    expect(text()).toContain("Generator limits are not used. The real margin can be smaller.");
    expect(text()).toContain("The curve ends there.");
    expect(host.querySelector("[data-plot='PV curve']")?.textContent).toBe("bus-5,bus-6");
  });

  it("a curve that stopped before the nose gives a margin of at least", async () => {
    await show(pv({ nose: false, stop: "The curve ends there." }));
    expect(text()).toContain("Load can grow by at least 1234 MW (61 percent). The weakest bus is bus-5.");
  });

  it("hides the QV curve of another bus", async () => {
    await show(pv(), qv({ bus: "bus-6" }));
    expect(host.querySelector("[data-plot^='QV curve']")).toBeNull();
  });

  it("asks for the PV curve first and keeps QV off", async () => {
    await show();
    expect(text()).toContain(" Run the PV curve first.");
    expect(btn("QV curve").disabled).toBe(true);
    expect(btn("PV curve").disabled).toBe(false);
  });

  it("lists the load buses weakest first, and busy turns both buttons off", async () => {
    await show(pv(), undefined, true);
    expect([...host.querySelectorAll("option")].map((o) => o.value)).toEqual(["bus-5", "bus-6"]);
    expect(btn("QV curve").disabled).toBe(true);
    expect(btn("PV curve").disabled).toBe(true);
    expect(weakestBuses(pv(), 1).map((b) => b.name)).toEqual(["bus-5"]);
  });

  it("says how much reactive load a bus can take, or that it needs reactive power", async () => {
    await show(pv(), qv());
    expect(text()).toContain("bus-5 can take 45.6 MVAr more reactive load before the voltage collapses.");
    expect(host.querySelector("[data-plot='QV curve of bus-5']")).not.toBeNull();
    await show(pv(), qv({ q_min_mvar: -1e-10, min_found: false, stop: "The power flow did not converge below 0.62 pu." }));
    expect(text()).toContain("bus-5 has no reactive power margin.");
    expect(text()).toContain("The sweep stopped before the lowest point of the curve. The real margin can be larger.");
    expect(text()).toContain("The power flow did not converge below 0.62 pu.");
  });
});

const bus = { bus: 1, tag: "b1", vm: 1, va: 0, status: "ok" };
const report = { kind: "balanced", converged: true, error: null, buses: [bus], branches: [], totals: { gen_mw: 1, load_mw: 1, loss_mw: 0, shunt_mw: 0 }, violations: [] };
const panel = (name: string) => act(async () => root.render(createElement(StoreProvider, null, createElement(AnalyzePanel, { name, onClose() {} }))));
const flush = () => act(async () => {});
const stab = () => act(async () => void (host.querySelector("#analyze-tab-Stability") as HTMLElement).click());

describe("AnalyzePanel stability", () => {
  let pvCall: { resolve(r: PvCurve): void; reject(e: unknown): void };
  beforeEach(() => {
    vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));
    h.power.mockReset().mockResolvedValue(report);
    h.pv.mockReset().mockImplementation(() => new Promise((resolve, reject) => (pvCall = { resolve, reject })));
    host = document.createElement("div");
    document.body.append(host);
    root = createRoot(host);
  });

  it("a late pv reply after a new run is dropped", async () => {
    await panel("a");
    await stab();
    await act(async () => void btn("PV curve").click());
    expect(host.textContent).toContain("Growing the load...");
    await panel("b"); // a new Analyze run
    await flush();
    await stab();
    await act(async () => pvCall.resolve(pv()));
    expect(host.textContent).not.toContain("Load can grow by");
    expect(host.textContent).not.toContain("Growing the load...");
  });

  it("a new PV run drops the QV curve, and a QV run that fails leaves no old one", async () => {
    h.pv.mockResolvedValue(pv());
    h.qv.mockResolvedValueOnce(qv()).mockResolvedValueOnce(qv()).mockRejectedValueOnce(new ApiError(409, "Another long run is going."));
    const press = (n: string) => act(async () => void btn(n).click());
    const curve = () => host.querySelector("[data-plot='QV curve of bus-5']");
    await panel("a");
    await stab();
    await press("PV curve");
    await press("QV curve");
    expect(curve()).not.toBeNull();
    await press("PV curve");
    expect(curve()).toBeNull();
    await press("QV curve");
    expect(curve()).not.toBeNull();
    await press("QV curve");
    expect(curve()).toBeNull();
    expect(host.querySelector("[role=alert]")?.textContent).toBe("Another long run is going.");
  });

  it("shows the busy text of a 409 in the view", async () => {
    await panel("a");
    await stab();
    await act(async () => void btn("PV curve").click());
    await act(async () => pvCall.reject(new ApiError(409, "Another long run is going.")));
    expect(host.querySelector("[role=alert]")?.textContent).toBe("Another long run is going.");
  });
});
