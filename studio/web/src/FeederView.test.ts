import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiError } from "./api";
import type { Feeder } from "./feeder";
import { FeederView } from "./FeederView";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const h = vi.hoisted(() => ({ api: vi.fn(), run: undefined as unknown, center: vi.fn() }));
vi.mock("./api", async (orig) => ({ ...(await orig<typeof import("./api")>()), api: h.api }));
vi.mock("./store", async (orig) => ({ ...(await orig<typeof import("./store")>()), useStore: () => ({ state: { theme: "light", run: h.run, open: { name: "d 1", rev: 1, diagram: { blocks: [{ id: "f", type: "feeder", params: { file: "x.feeder.json" } }] } } } }) }));
// React Flow needs a real layout engine (feeder.spec.ts has it): this stand-in draws each node and edge with its type
vi.mock("@xyflow/react", () => {
  const each = (kind: string, list: never[], types: Record<string, unknown>, click: (e: unknown, x: unknown) => void) =>
    (list as { id: string; type: string }[]).filter((x) => types[x.type]).map((x) => createElement("div", { key: x.id, "data-id": x.id, "data-kind": kind, onClick: (e: unknown) => click(e, x) }, createElement(types[x.type] as never, { ...x, sourceX: 0, sourceY: 0, targetX: 9, targetY: 9 })));
  const rest = (p: { children?: unknown }) => p.children ?? null;
  return {
    Background: () => null, Controls: () => null, Handle: () => null, MiniMap: () => null, Panel: (p: object) => createElement("div", p), ReactFlowProvider: rest,
    Position: { Left: "left", Right: "right", Bottom: "bottom" },
    useReactFlow: () => ({ fitView: () => {}, setViewport: () => {}, setCenter: h.center, getZoom: () => 1 }),
    useStore: (f: (s: unknown) => unknown) => f({ transform: [0, 0, 1] }),
    ReactFlow: (p: Record<string, never>) => createElement("div", null, p.children, each("node", p.nodes!, p.nodeTypes!, p.onNodeClick!), each("edge", p.edges!, p.edgeTypes!, p.onEdgeClick!)),
  };
});

const bus = (name: string) => ({ name, kv: 2.4, phases: [1, 2] });
const reply: Feeder = {
  name: "x", vmin: 0.95, vmax: 1.05, source: 0,
  buses: ["s", "a", "b"].map(bus),
  links: [
    { kind: "regulator", device: "transformer_r", from: 0, to: 1, phases: [1], on: true, winding: 2 },
    { kind: "switch", device: "branch_sw", from: 1, to: 2, phases: [1, 2], on: true, winding: null },
  ],
  hung: [{ kind: "load", device: "load_l", bus: 2, kw: 120, kvar: 60, on: true }],
};
const values = (o: object = {}) => ({ "bus_s.voltage_mag_p1": 1, "bus_a.voltage_mag_p1": 1.06, "bus_b.voltage_mag_p1": 0.99, "bus_b.voltage_mag_p2": 0.97, "branch_sw.active": 1, "branch_sw.current_mag_src_p1": 12.5, "transformer_r.active": 1, "transformer_r.tap_setting_wdg2": 1.05, "load_l.active": 1, "load_l.real_power_p1": 118, ...o });

let host: HTMLElement;
let root: ReturnType<typeof createRoot>;
const back = vi.fn();
const draw = () => act(async () => root.render(createElement(FeederView, { block: "f", onBack: back })));
beforeEach(() => {
  h.api.mockReset().mockResolvedValue(reply);
  h.center.mockReset();
  back.mockReset();
  h.run = undefined;
  host = document.createElement("div");
  root = createRoot(host);
});
afterEach(async () => act(() => root.unmount()));
const part = (id: string) => host.querySelector<HTMLElement>(`[data-id="${id}"]`)!;
const click = (el: Element) => act(async () => el.dispatchEvent(new MouseEvent("click", { bubbles: true })));
const card = () => host.querySelector(".partcard")?.textContent ?? "";
const find = async (text: string) => {
  const i = host.querySelector("input")!;
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(i, text);
    i.dispatchEvent(new InputEvent("input", { bubbles: true, inputType: "insertText" }));
  });
  await act(async () => host.querySelector("form")!.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true })));
};

describe("FeederView", () => {
  it("shows the parts of the feeder file before a run, and says where they come from", async () => {
    await draw();
    expect(h.api).toHaveBeenCalledWith("GET", "/api/diagrams/d%201/feeder");
    expect(host.querySelectorAll("[data-kind=node]")).toHaveLength(3);
    expect(part("bus-2").textContent).toContain("120 kW");
    expect(part("bus-0").textContent).toContain("supply");
    expect(host.textContent).toContain("For looking only: to change the parts, change x.feeder.json.");
    expect(host.textContent).toContain("Press Run live to see the voltages");
  });
  it("in a run, a bus has its voltage and a regulator its tap", async () => {
    h.run = { values: values() };
    await draw();
    expect(part("bus-1").textContent).toContain("1.060 high");
    expect(part("bus-2").textContent).toContain("0.970");
    expect(part("bus-2").textContent).toContain("118 kW");
    expect(part("transformer_r").textContent).toContain("tap 1.050");
    expect(part("branch_sw").textContent).not.toContain("open");
    expect(host.textContent).not.toContain("Press Run live");
  });
  it("an open switch says open, and the buses behind it say dark", async () => {
    h.run = { values: values({ "branch_sw.active": 0, "bus_b.voltage_mag_p1": 0, "bus_b.voltage_mag_p2": 0, "load_l.active": 0 }) };
    await draw();
    expect(part("branch_sw").textContent).toContain("open");
    expect(part("branch_sw").querySelector(".flink")!.classList.contains("open")).toBe(true);
    expect(part("bus-2").querySelector(".fbus")!.classList.contains("dark")).toBe(true);
    expect(part("bus-2").textContent).toContain("dark");
    expect(part("bus-2").textContent).toContain("off");
  });
  it("a click shows what is known of a bus or a switch, and the tag that moves it", async () => {
    h.run = { values: values() };
    await draw();
    await click(part("bus-2"));
    expect(card()).toContain("Bus b");
    expect(card()).toContain("phase B0.970 pu");
    expect(card()).toContain("load l: 118 kW");
    await click(part("branch_sw"));
    expect(card()).toContain("switch sw · closed");
    expect(card()).toContain("phase A12.5 A");
    expect(card()).toContain("branch_sw.active");
    await click(host.querySelector(".partcard button")!);
    expect(host.querySelector(".partcard")).toBeNull();
  });
  it("a search goes to the bus, and says so when there is none", async () => {
    await draw();
    await find("b");
    expect(h.center).toHaveBeenCalledOnce();
    expect(card()).toContain("Bus b");
    await find("zz");
    expect(host.querySelector("[role=status]")!.textContent).toBe("No bus has “zz” in its name.");
    expect(h.center).toHaveBeenCalledOnce();
  });
  it("Back and the name of the diagram both go back", async () => {
    await draw();
    await click(host.querySelector(".crumbs .btn")!);
    await click(host.querySelector(".crumbs .crumb")!);
    expect(back).toHaveBeenCalledTimes(2);
  });
  it("shows the reason when the file cannot be read", async () => {
    h.api.mockRejectedValue(new ApiError(422, "no file x.feeder.json"));
    await draw();
    expect(host.querySelector("[role=alert]")!.textContent).toBe("no file x.feeder.json");
  });
  it("shows the part round a bus of a feeder that is too big for one picture, and a box goes on", async () => {
    const n = 1000;
    h.api.mockResolvedValue({ ...reply, buses: Array.from({ length: n }, (_, i) => bus(`b${i}`)), links: Array.from({ length: n - 1 }, (_, i) => ({ ...reply.links[1]!, device: `branch_${i}`, from: i, to: i + 1 })), hung: [] });
    await draw();
    expect(host.querySelectorAll("[data-kind=node] .fbus")).toHaveLength(300);
    expect(host.textContent).toContain("you see the 300 buses nearest to b0");
    await click(host.querySelector(".cut")!);
    expect(host.textContent).toContain("you see the 300 buses nearest to b300");
    expect([...host.querySelectorAll(".cut")].map((b) => b.textContent)).toContain("150 more toward the supply");
  });
});
