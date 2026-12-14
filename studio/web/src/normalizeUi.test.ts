import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { TagInfo } from "./api";
import { LivePlots } from "./LivePanel";
import { RunPanel } from "./RunPanel";
import { StoreProvider, useStore } from "./store";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const h = vi.hoisted(() => ({ api: vi.fn() }));
vi.mock("./api", async (orig) => ({ ...(await orig<typeof import("./api")>()), api: h.api }));
vi.mock("./events", () => ({ connect: () => () => {} }));

const tag = (t: string, kind: TagInfo["kind"] = "analog"): TagInfo => ({ tag: t, kind, writable: false, min: null, max: null, refused: null });
// default pick: the first two analog tags, a line flow with a rating and a bus voltage with none
const TAGS = [tag("l.source_mw"), tag("bus.v"), tag("l.mva_max"), tag("k.on", "binary")];

let store: ReturnType<typeof useStore>;
const Probe = () => {
  store = useStore();
  return null;
};
let host: HTMLElement;
let root: ReturnType<typeof createRoot>;
const q = <T extends Element>(sel: string) => host.querySelector<T>(sel);
const setSel = (el: HTMLSelectElement, v: string) =>
  act(async () => {
    Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype, "value")!.set!.call(el, v);
    el.dispatchEvent(new Event("change", { bubbles: true }));
  });
const click = (text: string) => act(async () => void [...host.querySelectorAll("button")].find((b) => b.textContent?.trim() === text)!.click());
const legend = (title: string) => [...(q(`[aria-label="${title}"]`)?.closest(".plot")?.querySelectorAll(".legend > span") ?? [])].map((s) => s.textContent!.replace("━", "").trim());
const unit = (title: string) => q(`[aria-label="${title}"]`)?.closest(".plot")?.querySelector(".pt .sub")?.textContent;
const ticks = (title: string) => [...(q(`[aria-label="${title}"]`)?.querySelectorAll('text.axis[text-anchor="end"]') ?? [])].map((t) => Number(t.textContent));
const norm = () => q<HTMLSelectElement>('[aria-label="Normalize"]')!;

beforeEach(() => {
  vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));
  vi.stubGlobal("ResizeObserver", class { observe() {} disconnect() {} });
  h.api.mockReset();
  h.api.mockImplementation(async (m: string, p: string) => {
    if (p === "/api/blocks") return [];
    if (p === "/api/diagrams") return [{ name: "a", rev: 3, blocks: 0 }];
    if (p === "/api/runs") return [];
    if (p.endsWith("/validate")) return { issues: [] };
    if (p.endsWith("/tags")) return { tags: TAGS };
    if (p.endsWith("/simulate"))
      return { t: [0, 1], series: { "l.source_mw": [-50, 100], "bus.v": [1, 1.02], "l.mva_max": [200, 200] }, refused: [] };
    if (m === "GET") return { diagram: { version: 2, dt: 0.1, blocks: [], wires: [] }, rev: 3, ports: {} };
    throw new Error("missing " + p);
  });
  host = document.createElement("div");
  root = createRoot(host);
});
afterEach(async () => {
  await act(() => root.unmount());
  vi.unstubAllGlobals();
});

function Gate({ live }: { live?: boolean }) {
  const { state } = useStore();
  if (!state.open) return null;
  if (live) return state.run ? createElement(LivePlots) : null;
  return createElement(RunPanel, { onClose() {} });
}

describe("Normalize in Simulate", () => {
  it("asks for the rating with the picked tags but does not plot it, and Percent of rating plots only rated tags", async () => {
    await act(async () => root.render(createElement(StoreProvider, null, createElement(Probe), createElement(Gate))));
    await act(() => store.open("a"));
    await click("Run");
    const sent = h.api.mock.calls.find((c) => String(c[1]).endsWith("/simulate"))![2] as { tags: string[] };
    expect(sent.tags).toEqual(["l.source_mw", "bus.v", "l.mva_max"]);
    expect(legend("Analog tags")).toEqual(["l.source_mw", "bus.v"]);
    expect(unit("Analog tags")).toBe("vs time (s)");
    expect(q('[aria-label="Analog tags"]')!.closest(".plot")!.className).toBe("plot"); // Simulate plots never fill their box
    expect(q('[aria-label="Binary tags"]')).toBeNull();
    expect(host.textContent).not.toContain("No rating");

    await setSel(norm(), "rating");
    expect(legend("Analog tags")).toEqual(["l.source_mw"]);
    expect(unit("Analog tags")).toBe("% of rating vs time (s)");
    expect(host.textContent).toContain("No rating, so not shown: bus.v");
    const t = ticks("Analog tags"); // 25 % then 50 %
    expect(Math.min(...t)).toBeGreaterThan(20);
    expect(Math.max(...t)).toBeLessThan(55);
  });

  const sentFor = async (tags: TagInfo[]) => {
    const keep = TAGS.splice(0, TAGS.length, ...tags);
    try {
      await act(async () => root.render(createElement(StoreProvider, null, createElement(Probe), createElement(Gate))));
      await act(() => store.open("a"));
      await click("Run");
      return (h.api.mock.calls.find((c) => String(c[1]).endsWith("/simulate"))![2] as { tags: string[] }).tags;
    } finally {
      TAGS.splice(0, TAGS.length, ...keep);
    }
  };
  it("sends a rating two picked tags share once", async () => {
    expect(await sentFor([tag("l.source_mw"), tag("l.target_mw"), tag("l.mva_max")])).toEqual(["l.source_mw", "l.target_mw", "l.mva_max"]);
  });
  it("does not send a rating twice when it is picked", async () => {
    expect(await sentFor([tag("l.source_mw"), tag("l.mva_max")])).toEqual(["l.source_mw", "l.mva_max"]);
  });
});

describe("Normalize in the live drawer", () => {
  const ev = (t: number, flow: number) => ({ name: "a", rev: 3, t, step_ms: 0.1, overruns: 0, ports: {}, values: { "l.source_mw": flow, "bus.v": 1, "l.mva_max": 200, "k.on": 1 } });

  it("Absolute value and Percent of rating change only the analog plot", async () => {
    await act(async () => root.render(createElement(StoreProvider, null, createElement(Probe), createElement(Gate, { live: true }))));
    await act(() => store.open("a"));
    await act(async () => store.dispatch({ type: "plotTags", tags: ["l.source_mw", "bus.v", "k.on"] }));
    for (const [t, f] of [[0, -100], [1, -100], [2, -50]] as const) await act(async () => store.dispatch({ type: "run", run: ev(t, f) as never }));
    expect(Math.min(...ticks("Analog tags"))).toBeLessThan(-50);
    expect(legend("Binary tags")).toEqual(["k.on"]);

    await setSel(norm(), "abs");
    expect(unit("Analog tags")).toBe("absolute vs time (s)");
    expect(Math.min(...ticks("Analog tags"))).toBeGreaterThan(-10); // the axis pads 5 % below the lowest value, 1
    expect(unit("Binary tags")).toBe("vs time (s)");

    await setSel(norm(), "rating");
    expect(legend("Analog tags")).toEqual(["l.source_mw"]);
    expect(host.textContent).toContain("No rating, so not shown: bus.v");
    expect(Math.max(...ticks("Analog tags"))).toBeLessThan(55); // 100 MW of 200 is 50 %
    expect(legend("Binary tags")).toEqual(["k.on"]);
  });
});
