import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import soap from "./fixtures/soapRange.json";
import { HostNode, healthLabel, roleName } from "./HostNode";
import { RangePanel } from "./RangePanel";
import { RangeView } from "./RangeView";
import { rangeApi, type Range } from "./rangeApi";
import { rangeInitial, rangeReducer, type RangeState } from "./rangeStore";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

// React Flow needs a real layout engine (the build and the e2e tests cover it): this stand-in draws each node with its type
vi.mock("@xyflow/react", () => ({
  Controls: () => null,
  Handle: () => null,
  Panel: (p: { children: unknown }) => p.children,
  Position: { Left: "left", Right: "right" },
  useReactFlow: () => ({ fitView: () => {} }),
  useStore: (f: (s: { width: number; height: number }) => unknown) => f({ width: 0, height: 0 }),
  ReactFlow: (p: { nodes: { id: string; type: string; data: unknown; selected?: boolean }[]; edges: { id: string; source: string; target: string }[]; nodeTypes: Record<string, (q: unknown) => unknown>; onNodeClick: (e: unknown, n: unknown) => void; nodesFocusable?: boolean; children: unknown }) =>
    createElement(
      "div",
      { "data-focusable": String(p.nodesFocusable), "data-edges": p.edges.length, "data-ends": p.edges.map((e) => `${e.source}>${e.target}`).join() },
      p.children as never,
      p.nodes.map((n) => createElement("div", { key: n.id, "data-id": n.id, onClick: (e: unknown) => p.onNodeClick(e, n) }, createElement(p.nodeTypes[n.type] as never, { id: n.id, data: n.data, selected: n.selected }))),
    ),
}));

const range = soap as unknown as Range;
const loaded: RangeState = rangeReducer(rangeInitial, { type: "loaded", range });
let host: HTMLElement;
let root: ReturnType<typeof createRoot>;
const draw = (el: ReturnType<typeof createElement>) => act(async () => root.render(el));
beforeEach(() => {
  host = document.createElement("div");
  root = createRoot(host);
});
afterEach(async () => act(() => root.unmount()));

describe("RangeView", () => {
  const view = (o: object) => draw(createElement(RangeView, { theme: "light", selected: undefined, onSelect: () => {}, onConnect: () => {}, ...o } as never));
  const none = { ...rangeInitial, range: null };
  const row = (name: string, open = false) => ({ dir: `/r/${name}`, name, hosts: 9, open });
  const choose = (v: string) =>
    act(async () => {
      const s = host.querySelector("select")!;
      s.value = v;
      s.dispatchEvent(new Event("change", { bubbles: true }));
    });
  it("without a range lists the ranges in the folder, and a choice opens that one", async () => {
    vi.spyOn(rangeApi, "found").mockResolvedValue({ ranges: [row("soap"), row("waterway")], in: "/r" });
    const onOpen = vi.fn().mockResolvedValue(undefined);
    await view({ state: none, onOpen });
    expect([...host.querySelectorAll("option")].map((o) => o.textContent)).toEqual(["Choose a range", "soap (9 hosts)", "waterway (9 hosts)"]);
    await choose("/r/waterway");
    expect(onOpen).toHaveBeenCalledWith("/r/waterway");
  });
  it("without a range and with none to open says where to put one, and Look again asks again", async () => {
    const found = vi.spyOn(rangeApi, "found").mockResolvedValueOnce({ ranges: [], in: "/r" }).mockResolvedValue({ ranges: [row("soap")], in: "/r" });
    await view({ state: none, onOpen: vi.fn() });
    expect(host.textContent).toContain("Studio found no range in /r");
    expect(host.textContent).toContain("ferrofire studio --range");
    await act(async () => host.querySelector("button")!.click());
    expect(found).toHaveBeenCalledTimes(2);
    expect(host.querySelector("select")).not.toBeNull();
  });
  it("shows why a range did not open", async () => {
    vi.spyOn(rangeApi, "found").mockResolvedValue({ ranges: [row("soap")], in: "/r" });
    await view({ state: none, onOpen: vi.fn().mockRejectedValue(new Error("no range in this folder")) });
    await choose("/r/soap");
    expect(host.querySelector("[role=alert]")!.textContent).toBe("no range in this folder");
    expect(host.querySelector("select")!.disabled).toBe(false);
  });
  it("with a range shown, the list is there only when there is another one", async () => {
    vi.spyOn(rangeApi, "found").mockResolvedValue({ ranges: [row("soap", true)], in: "/r" });
    await view({ state: loaded, onOpen: vi.fn() });
    expect(host.querySelector("select")).toBeNull();
    await act(async () => root.render(null));
    vi.spyOn(rangeApi, "found").mockResolvedValue({ ranges: [row("soap", true), row("b")], in: "/r" });
    await view({ state: loaded, onOpen: vi.fn() });
    expect(host.querySelector("select")!.value).toBe("/r/soap");
  });

  it("draws every host of the soap range, with its edges", async () => {
    await draw(createElement(RangeView, { state: loaded, theme: "light", selected: undefined, onSelect: () => {}, onConnect: () => {} }));
    for (const n of range.nodes) expect(host.querySelector(`[data-id="${n.host}"]`)).not.toBeNull();
    expect(host.querySelectorAll("[data-id]")).toHaveLength(range.nodes.length);
    expect(host.querySelector("[data-edges]")!.getAttribute("data-edges")).toBe(String(range.edges.length));
  });

  it("says in one line how many hosts of the topology it does not show", async () => {
    await draw(createElement(RangeView, { state: loaded, theme: "light", selected: undefined, onSelect: () => {}, onConnect: () => {} }));
    expect(host.textContent).toContain("4 other hosts in the topology are not shown");
    await draw(createElement(RangeView, { state: { ...loaded, range: { ...range, hidden: 0 } }, theme: "light", selected: undefined, onSelect: () => {}, onConnect: () => {} }));
    expect(host.textContent).not.toContain("not shown");
    await draw(createElement(RangeView, { state: { ...loaded, range: { ...range, hidden: 1 } }, theme: "light", selected: undefined, onSelect: () => {}, onConnect: () => {} }));
    expect(host.textContent).toContain("1 other host in the topology is not shown");
  });

  it("an edge always runs from the left column to the right one", async () => {
    await draw(createElement(RangeView, { state: loaded, theme: "light", selected: undefined, onSelect: () => {}, onConnect: () => {} }));
    const ends = host.querySelector("[data-ends]")!.getAttribute("data-ends")!.split(",");
    expect(ends).toContain("power-provider>rtu-1");
    expect(ends.filter((e) => e.startsWith("rtu-"))).toEqual([]);
  });

  it("shows the armed bar only while armed", async () => {
    const arm = { armed: { hosts: ["rtu-1"], endsAt: Date.now() + 60_000 }, arm: async () => {}, disarm: () => {}, lost: () => {} };
    await draw(createElement(RangeView, { state: loaded, theme: "light", selected: undefined, onSelect: () => {}, onConnect: () => {}, arm }));
    expect(host.textContent).toContain("RANGE WRITES ARMED");
    await draw(createElement(RangeView, { state: loaded, theme: "light", selected: undefined, onSelect: () => {}, onConnect: () => {}, arm: { ...arm, armed: undefined } }));
    expect(host.textContent).not.toContain("RANGE WRITES ARMED");
  });

  it("every host has a health label in words", async () => {
    await draw(createElement(RangeView, { state: loaded, theme: "light", selected: undefined, onSelect: () => {}, onConnect: () => {} }));
    for (const el of host.querySelectorAll("[data-id]")) expect(el.querySelector(".hlabel")!.textContent).toBe("not connected");
    const on = rangeReducer(rangeReducer(loaded, { type: "connected", on: true }), { type: "event", ev: { kind: "status", host: "rtu-1", state: "ok", detail: "", n: 1 } });
    await draw(createElement(RangeView, { state: on, theme: "light", selected: undefined, onSelect: () => {}, onConnect: () => {} }));
    expect(host.querySelector('[data-id="rtu-1"] .hlabel')!.textContent).toBe("ok");
    expect(host.querySelector('[data-id="rtu-2"] .hlabel')!.textContent).toBe("unreachable from Studio");
  });

  it("each host has a button that selects it, and it is the only tab stop of the host", async () => {
    const got: string[] = [];
    await draw(createElement(RangeView, { state: loaded, theme: "light", selected: "rtu-1", onSelect: (h: string) => got.push(h), onConnect: () => {} }));
    const b = host.querySelector('[data-id="rtu-2"] button')!;
    expect(b.textContent).toBe("rtu-2");
    await act(async () => b.dispatchEvent(new MouseEvent("click", { bubbles: true })));
    expect(got).toContain("rtu-2");
    expect(host.querySelector('[data-id="rtu-1"] button')!.getAttribute("aria-pressed")).toBe("true");
    expect(host.querySelector('[data-id="rtu-2"] button')!.getAttribute("aria-pressed")).toBe("false");
    expect(host.querySelector("[data-focusable]")!.getAttribute("data-focusable")).toBe("false");
  });

  it("a click on a node selects that host", async () => {
    const got: string[] = [];
    await draw(createElement(RangeView, { state: loaded, theme: "light", selected: undefined, onSelect: (h: string) => got.push(h), onConnect: () => {} }));
    await act(async () => host.querySelector('[data-id="rtu-2"]')!.dispatchEvent(new MouseEvent("click", { bubbles: true })));
    expect(got).toEqual(["rtu-2"]);
  });
});

describe("stale view", () => {
  const view = (state: RangeState) => draw(createElement(RangeView, { state, theme: "light", selected: undefined, onSelect: () => {}, onConnect: () => {} }));
  it("a lost stream shows an alert that the values may be old", async () => {
    await view(loaded);
    expect(host.querySelector("[role=alert]")).toBeNull();
    await view(rangeReducer(loaded, { type: "event", ev: { kind: "lost", n: 0 } }));
    expect(host.querySelector("[role=alert]")!.textContent).toContain("Stream lost");
  });
  it("a failed reload shows its error, with or without a range", async () => {
    await view({ ...loaded, error: "HTTP 500" });
    expect(host.querySelector("[role=alert]")!.textContent).toContain("HTTP 500");
    await view({ ...rangeInitial, error: "HTTP 502" });
    expect(host.querySelector("[role=alert]")!.textContent).toContain("HTTP 502");
  });
});

describe("Connect and Disconnect", () => {
  const view = (state: RangeState, onConnect: (on: boolean) => void, drift?: Record<string, number>) =>
    draw(createElement(RangeView, { state, theme: "light", selected: undefined, onSelect: () => {}, onConnect, drift }));
  it("Connect asks to connect, and Disconnect takes its place once connected", async () => {
    const got: boolean[] = [];
    await view(loaded, (on) => got.push(on));
    const btn = () => [...host.querySelectorAll("button:not(.hbtn)")].map((b) => b.textContent);
    expect(btn()).toEqual(["Connect"]);
    await act(async () => host.querySelector("button")!.dispatchEvent(new MouseEvent("click", { bubbles: true })));
    await view(rangeReducer(loaded, { type: "connected", on: true }), (on) => got.push(on));
    expect(btn()).toEqual(["Disconnect"]);
    await act(async () => host.querySelector("button")!.dispatchEvent(new MouseEvent("click", { bubbles: true })));
    expect(got).toEqual([true, false]);
  });
  it("a host shows its drift count", async () => {
    await view(loaded, () => {}, { "rtu-1": 3 });
    expect(host.querySelector('[data-id="rtu-1"]')!.textContent).toContain("3 drift");
    expect(host.querySelector('[data-id="rtu-2"]')!.textContent).not.toContain("drift");
  });
});

describe("HostNode", () => {
  const data = { host: "rtu-1", role: "fd-server", ip: "172.16.1.4", health: "down", label: "down", drift: 2 };
  it("shows host, role, address and the drift count", async () => {
    await draw(createElement(HostNode as never, { id: "rtu-1", data, selected: false }));
    const t = host.textContent!;
    for (const s of ["rtu-1", "fd-server", "172.16.1.4", "down", "2 drift"]) expect(t).toContain(s);
  });
  it("names the OPC UA gateway in words and marks its node", async () => {
    await draw(createElement(HostNode as never, { id: "opc", data: { ...data, host: "opc", role: "opc-gateway" }, selected: false }));
    expect(host.querySelector(".rolepill")!.textContent).toBe("OPC UA gateway");
    expect(host.querySelector('.hnode[data-role="opc-gateway"]')).not.toBeNull();
    expect(roleName("fd-server")).toBe("fd-server");
  });
  it("marks a decoy, and says on it who contacted it", async () => {
    const at = { host: "rtu-3", role: "fd-server", ip: "10.0.0.3", health: "ok", label: "ok", drift: 0, decoy: true };
    await draw(createElement(HostNode, { data: at } as never));
    expect([...host.querySelectorAll(".rolepill")].map((p) => p.textContent)).toEqual(["fd-server", "decoy"]);
    expect(host.querySelector(".halert")).toBeNull();
    await draw(createElement(HostNode, { data: { ...at, alert: "contacted by 10.0.0.9" } } as never));
    expect(host.querySelector(".hnode.alarm .halert")!.textContent).toBe("⚠ contacted by 10.0.0.9");
  });
  it("shows no drift text for zero", async () => {
    await draw(createElement(HostNode as never, { id: "rtu-1", data: { ...data, drift: 0 }, selected: true }));
    expect(host.textContent).not.toContain("drift");
    expect(host.querySelector(".hnode.picked")).not.toBeNull();
  });
  it("healthLabel says unreachable from Studio only after Connect", () => {
    expect(healthLabel("unreachable", false)).toBe("not connected");
    expect(healthLabel("unreachable", true)).toBe("unreachable from Studio");
    expect(healthLabel("slow", true)).toBe("slow");
    expect(healthLabel("not_polled", true)).toBe("not polled");
    expect(healthLabel("not_polled", false)).toBe("not polled");
    expect(healthLabel("ok", false)).toBe("ok");
  });
});

describe("RangePanel", () => {
  it("asks for a host when none is selected", async () => {
    await draw(createElement(RangePanel, { state: loaded, host: undefined }));
    expect(host.textContent).toContain("Select a host");
  });
  it("lists interfaces, endpoints and points of the selected host", async () => {
    await draw(createElement(RangePanel, { state: loaded, host: "rtu-1" }));
    const t = host.textContent!;
    for (const s of ["rtu-1", "fd-server", "172.16.1.4", "tcp://172.16.1.2:5555", "dnp3", "tcp://10.117.4.101:20000", "tcp://172.16.1.4:1340", "bus-242.voltage"]) expect(t).toContain(s);
    expect(host.querySelectorAll("table th").length).toBeGreaterThan(0);
  });
  it("a host with no config says it has no points", async () => {
    const bare = { ...loaded, range: { ...loaded.range!, nodes: loaded.range!.nodes.map((n) => (n.host === "rtu-1" ? { ...n, config: null } : n)) } };
    await draw(createElement(RangePanel, { state: bare, host: "rtu-1" }));
    expect(host.textContent).toContain("no config.xml");
  });
});
