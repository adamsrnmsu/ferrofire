import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { RunEvent, TagInfo } from "./api";
import type { StudioEvent } from "./events";
import { blockLabel, controls, faultBadge, modeName, push, readings, resume, sensorFault, switchWord, window as within, type Sample } from "./live";
import { LivePanel } from "./LivePanel";
import { StoreProvider, useStore, type State } from "./store";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const h = vi.hoisted(() => ({ api: vi.fn(), onEvent: undefined as undefined | ((e: StudioEvent) => void) }));
vi.mock("./api", async (orig) => ({ ...(await orig<typeof import("./api")>()), api: h.api }));
vi.mock("./events", () => ({
  connect: (e: (x: StudioEvent) => void) => {
    h.onEvent = e;
    return () => {};
  },
}));

const tag = (o: Partial<TagInfo>): TagInfo => ({ tag: "x", kind: "analog", writable: true, min: null, max: null, refused: null, ...o });

describe("controls", () => {
  it("controls: binary switch, bounded analog, read-only skipped", () => {
    const cs = controls([
      tag({ tag: "brk", kind: "binary" }),
      tag({ tag: "load", min: 0, max: 100 }),
      tag({ tag: "free" }),
      tag({ tag: "ro", writable: false, refused: "wired" }),
    ]);
    expect(cs).toEqual([
      { tag: "brk", kind: "switch" },
      { tag: "load", kind: "number", min: 0, max: 100 },
      { tag: "free", kind: "number", min: null, max: null },
    ]);
  });
});

describe("switchWord", () => {
  it("names a breaker closed or open, and anything else on or off", () => {
    expect([true, false].map((on) => switchWord("br23.closed", on))).toEqual(["closed", "open"]);
    expect([true, false].map((on) => switchWord("cb_100.close", on))).toEqual(["closed", "open"]);
    expect([true, false].map((on) => switchWord("bus-1.active", on))).toEqual(["on", "off"]);
  });
});

describe("the plot of a run in progress", () => {
  const h = { tags: ["x", "y"], t: [1, 2, 3], rows: [[10, null], [20, 5], [30, 6]] };
  it("goes on from what the server kept", () => {
    const s = resume(h, [{ t: 3, v: { x: 30 } }, { t: 4, v: { x: 40, y: 7 } }]);
    expect(s.map((p) => p.t)).toEqual([1, 2, 3, 4]);
    expect(s.map((p) => p.v.x)).toEqual([10, 20, 30, 40]);
    expect(s[0]!.v.y).toBeNaN();
  });
  it("is what the page saw when the server kept nothing", () => {
    const seen = [{ t: 4, v: { x: 40 } }];
    expect(resume({ tags: [], t: [], rows: [] }, seen)).toBe(seen);
  });
});

describe("a sensor that gives no reading", () => {
  const d = {
    blocks: [
      { id: "sens", type: "sensor" },
      { id: "g", type: "gain" },
      { id: "o_flow", type: "output", params: { tag: "flow" } },
      { id: "o_g", type: "output", params: { tag: "g" } },
    ],
    wires: [{ from: "sens.out", to: "o_flow.in" }, { from: "g.out", to: "o_g.in" }],
  } as never;
  const f = tag({ tag: "sens.fault", min: 0, max: 5, modes: ["ok", "stuck", "fail_high", "fail_low", "drift", "no_reading"] });
  it("is found from the tag that publishes it", () => {
    expect(sensorFault(d, "flow")).toBe("sens.fault");
    expect(sensorFault(d, "g")).toBeUndefined();
    expect(sensorFault(d, "other")).toBeUndefined();
  });
  it("leaves a gap in the plot only while it is out", () => {
    const line = readings(d, [f], "flow", [1, 2, 0, 0, 5], (t) => (t === "sens.fault" ? [0, 4, 5, 5, 0] : undefined));
    expect(line).toEqual({ name: "flow", y: [1, 2, NaN, NaN, 5], gap: "no reading" });
    expect(readings(d, [f], "g", [1, 2], () => [5, 5])).toEqual({ name: "g", y: [1, 2] });
    expect(readings(d, [f], "flow", [1, 2], () => undefined)).toEqual({ name: "flow", y: [1, 2] });
  });
});

describe("fault modes", () => {
  const t = tag({ tag: "s1.fault", min: 0, max: 4, modes: ["ok", "stuck", "fail_high", "fail_low", "drift"] });
  it("modeName is the nearest index, undefined out of range or without modes", () => {
    expect(modeName(t, 0)).toBe("ok");
    expect(modeName(t, 1)).toBe("stuck");
    expect(modeName(t, 2.4)).toBe("fail_high");
    expect(modeName(t, 2.5)).toBe("fail_low");
    expect(modeName(t, 5)).toBeUndefined();
    expect(modeName(t, -1)).toBeUndefined();
    expect(modeName(tag({}), 0)).toBeUndefined();
    expect(modeName(tag({ modes: null }), 0)).toBeUndefined();
  });
  it("a tag with modes gets a mode control, one without keeps the number control", () => {
    expect(controls([t, tag({ tag: "n", modes: [] })])).toEqual([
      { tag: "s1.fault", kind: "mode", modes: t.modes },
      { tag: "n", kind: "number", min: null, max: null },
    ]);
  });
  it("the badge shows only for a non-ok mode of that block's fault tag", () => {
    expect(faultBadge([t], { "s1.fault": 0 }, "s1")).toBeUndefined();
    expect(faultBadge([t], { "s1.fault": 1 }, "s1")).toBe("stuck");
    expect(faultBadge([t], { "s1.fault": 0.4 }, "s1")).toBeUndefined();
    expect(faultBadge([t], { "s1.fault": 1 }, "s2")).toBeUndefined();
    expect(faultBadge([t], {}, "s1")).toBeUndefined();
    expect(faultBadge([], { "s1.fault": 1 }, "s1")).toBeUndefined();
  });
});

describe("blockLabel", () => {
  it("blockLabel picks the block's own ports, two at most", () => {
    const ports = { "a.x": 1.23456, "a.y": 2, "a.z": 3, "ab.x": 9, "b.x": 7 };
    expect(blockLabel(ports, "a")).toEqual(["x=1.235", "y=2"]);
    expect(blockLabel(ports, "b")).toEqual(["x=7"]);
    expect(blockLabel(ports, "none")).toEqual([]);
    expect(blockLabel({ "a.p": 59.99747 }, "a")).toEqual(["p=60"]);
  });
  it("blockLabel follows the block's port order, not the wire's alphabetical one", () => {
    const ports = { "sf.df_hz": 0, "sf.dw": 1, "sf.h": 2, "sf.hz": 60 };
    expect(blockLabel(ports, "sf", ["dw", "hz", "df_hz", "h"])).toEqual(["dw=1", "hz=60"]);
    expect(blockLabel(ports, "sf", ["hz"])).toEqual(["hz=60", "df_hz=0"]);
  });
});

const ev = (o: Partial<RunEvent> = {}): RunEvent => ({ name: "a", rev: 1, t: 0, step_ms: 0.1, overruns: 0, values: {}, ports: {}, hardware: "off", stopped: null, ...o });

describe("window", () => {
  it("window keeps 120 s", () => {
    const h = Array.from({ length: 301 }, (_, t) => ({ t, v: {} }));
    const w = within(h, 300);
    expect(w[0]!.t).toBe(180);
    expect(w).toHaveLength(121);
    expect(within(h, 300, 10)).toHaveLength(11);
  });

  it("push appends, trims to 10 minutes, and drops what came after when the run goes back", () => {
    let hist = push([], ev({ t: 1, values: { f: 60 } }));
    hist = push(hist, ev({ t: 2 }));
    hist = push(hist, ev({ t: 2 })); // a repeat of the same instant adds nothing
    expect(hist.map((s) => s.t)).toEqual([1, 2]);
    expect(push(hist, ev({ t: 0.1 })).map((s) => s.t)).toEqual([0.1]);
    expect(push(hist, ev({ t: 1.5 })).map((s) => s.t)).toEqual([1, 1.5]);
    expect(push(hist, ev({ t: 600 })).map((s) => s.t)).toEqual([1, 2, 600]);
    expect(push(hist, ev({ t: 800 })).map((s) => s.t)).toEqual([800]);
  });

  it("push keeps the newest samples and one a second of those before", () => {
    let hist: Sample[] = [];
    for (let k = 0; k <= 5000; k++) hist = push(hist, ev({ t: k / 10 }));
    expect(hist).toHaveLength(380 + 1201);
    expect(hist.slice(0, 3).map((s) => s.t)).toEqual([0, 1, 2]);
    expect(hist.at(-1)!.t).toBe(500);
    expect(hist.at(-1201)!.t).toBe(380);
  });
});

let list: { name: string; rev: number; blocks: number }[];
let running: string[];
let diagramRev: number;
let store: ReturnType<typeof useStore>;
const Probe = () => {
  store = useStore();
  return null;
};
const state = (): State => store.state;
let host: HTMLElement;
let root: ReturnType<typeof createRoot>;
const dg = { version: 2, dt: 0.1, blocks: [], wires: [] };

beforeEach(async () => {
  vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));
  list = [{ name: "a", rev: 3, blocks: 0 }];
  running = [];
  diagramRev = 3;
  h.api.mockReset();
  h.api.mockImplementation(async (m: string, p: string) => {
    if (p === "/api/blocks") return [];
    if (p === "/api/diagrams") return list;
    if (p === "/api/runs") return running;
    if (p.endsWith("/validate")) return { issues: [] };
    if (p.endsWith("/tags")) return { tags: [tag({ tag: "brk", kind: "binary" })] };
    if (p.endsWith("/run") && m === "GET") return ev({ rev: 3, t: 5, values: { brk: 1 } });
    if (p.endsWith("/run/history")) return { tags: ["brk"], t: [3, 4], rows: [[1], [0]] };
    if (m === "GET") return { diagram: dg, rev: diagramRev, ports: {} };
    throw new Error("missing " + p);
  });
  host = document.createElement("div");
  root = createRoot(host);
  await act(async () => root.render(createElement(StoreProvider, null, createElement(Probe), createElement(LivePanel))));
});
afterEach(async () => {
  await act(() => root.unmount());
  vi.unstubAllGlobals();
});

describe("live view", () => {
  it("a fault tag is a select of mode names that writes the index", async () => {
    running = ["a"];
    const base = h.api.getMockImplementation()!;
    h.api.mockImplementation(async (m: string, p: string, b?: unknown) => {
      if (p.endsWith("/tags")) return { tags: [tag({ tag: "s1.fault", min: 0, max: 2, modes: ["ok", "stuck", "fail_high"] })] };
      if (p.endsWith("/run") && m === "GET") return ev({ rev: 3, t: 5, values: { "s1.fault": 1 } });
      if (p.endsWith("/run/writes")) return { refused: [] };
      return base(m, p, b);
    });
    await act(() => store.open("a"));
    const sel = host.querySelector<HTMLSelectElement>('select[aria-label="s1.fault"]')!;
    expect([...sel.options].map((o) => o.textContent)).toEqual(["ok", "stuck", "fail_high"]);
    expect(sel.value).toBe("1");
    await act(async () => {
      Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype, "value")!.set!.call(sel, "2");
      sel.dispatchEvent(new Event("change", { bubbles: true }));
    });
    expect(h.api).toHaveBeenCalledWith("POST", "/api/diagrams/a/run/writes", { writes: [{ tag: "s1.fault", value: 2 }] });
  });

  it("counts the forces that are on and clears them all", async () => {
    running = ["a"];
    const base = h.api.getMockImplementation()!;
    const values = { "p.force.x": 1, "p.forceval.x": 1, "p.force.y": 1, "p.forceval.y": 0, "p.force.z": 0, "p.forceval.z": 1 };
    h.api.mockImplementation(async (m: string, p: string, b?: unknown) => {
      if (p.endsWith("/run") && m === "GET") return ev({ rev: 3, t: 5, values });
      if (p.endsWith("/run/writes")) return { refused: [] };
      return base(m, p, b);
    });
    await act(() => store.open("a"));
    expect(host.querySelector(".pill.forced")!.textContent).toBe("2 forced");
    const clear = [...host.querySelectorAll("button")].find((b) => b.textContent === "Clear all forces")!;
    await act(async () => void clear.click());
    expect(h.api).toHaveBeenCalledWith("POST", "/api/diagrams/a/run/writes", { writes: [{ tag: "p.force.x", value: 0 }, { tag: "p.force.y", value: 0 }] });
  });

  it("no badge and no clear button with nothing forced", async () => {
    running = ["a"];
    await act(() => store.open("a"));
    expect(host.querySelector(".pill.forced")).toBeNull();
    expect(host.textContent).not.toContain("Clear all forces");
  });

  it("attaches to a running run on load", async () => {
    running = ["a"];
    await act(() => store.open("a"));
    expect(state().run?.name).toBe("a");
    expect(state().run?.t).toBe(5);
    // the plot goes on from before the page was opened
    expect(state().plot.hist.map((h) => [h.t, h.v.brk])).toEqual([[3, 1], [4, 0], [5, 1]]);
  });

  it("does not attach when the diagram is not running, and drops a run that ended while away", async () => {
    await act(() => store.open("a"));
    expect(state().run).toBeUndefined();
    running = ["a"];
    await act(() => store.open("a"));
    expect(state().run).toBeDefined();
    running = [];
    await act(() => store.open("a"));
    expect(state().run).toBeUndefined();
  });

  it("run stopped event leaves live view", async () => {
    running = ["a"];
    await act(() => store.open("a"));
    await act(async () => h.onEvent!({ type: "run", run: ev({ rev: 3, t: 9, stopped: "error: `f` is not finite at t=9" }) }));
    expect(state().run).toBeUndefined();
    expect(state().toasts.map((t) => t.text).join()).toContain("not finite");
  });

  it("rev above run rev shows the restart banner", async () => {
    running = ["a"];
    diagramRev = 4;
    await act(() => store.open("a"));
    expect(host.textContent).toContain("Diagram changed since start: restart to apply");
    expect(host.textContent).toContain("brk"); // the control for the writable tag
    diagramRev = 3;
    await act(() => store.open("a"));
    // the diagram is back at the run's rev: no banner
    expect(host.textContent).not.toContain("restart to apply");
  });
});
