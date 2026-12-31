import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { LivePlots } from "./LivePanel";
import { StoreProvider, useStore } from "./store";
import { Toasts } from "./Toasts";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const h = vi.hoisted(() => ({ api: vi.fn() }));
vi.mock("./api", async (orig) => ({ ...(await orig<typeof import("./api")>()), api: h.api }));
vi.mock("./events", () => ({ connect: () => () => {} }));
vi.mock("./PlotChart", async (orig) => ({ ...(await orig<typeof import("./PlotChart")>()), Plot: () => null })); // no canvas in jsdom

let store: ReturnType<typeof useStore>;
let host: HTMLElement;
let root: ReturnType<typeof createRoot>;
const Probe = () => ((store = useStore()), store.state.open && store.state.plot.hist.length ? createElement(LivePlots) : null);

beforeEach(() => {
  vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));
  sessionStorage.clear();
  h.api.mockReset();
  h.api.mockImplementation(async (m: string, p: string) => {
    if (p === "/api/blocks" || p === "/api/runs") return [];
    if (p === "/api/diagrams") return [{ name: "a", rev: 3, blocks: 0 }];
    if (p.endsWith("/validate")) return { issues: [] };
    if (p.endsWith("/tags")) return { tags: [{ tag: "x", kind: "analog", writable: false, min: null, max: null, refused: null }] };
    if (m === "GET") return { diagram: { version: 2, dt: 0.1, blocks: [], wires: [] }, rev: 3, ports: {} };
    throw new Error("missing " + p);
  });
  host = document.createElement("div");
  root = createRoot(host);
});
afterEach(async () => {
  await act(() => root.unmount());
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

async function render() {
  await act(async () => root.render(createElement(StoreProvider, null, createElement(Probe), createElement(Toasts))));
  await act(() => store.open("a"));
  await act(async () => store.dispatch({ type: "run", run: { name: "a", rev: 3, t: 1, step_ms: 1, overruns: 0, values: { x: 1 }, ports: {}, hardware: "off", stopped: null } }));
}

async function openWindow() {
  await render();
  await act(async () => void [...host.querySelectorAll("button")].find((b) => b.textContent === "Open plots in a new window")!.click());
}

it("a blocked plot window shows a toast and brings the drawer back", async () => {
  vi.spyOn(window, "open").mockReturnValue(null);
  await openWindow();
  expect(host.textContent).toContain("The browser blocked the plot window.");
  expect(host.textContent).not.toContain("Plots are open in another window.");
  expect(host.textContent).toContain("Open plots in a new window");
});

it("an open plot window shows no toast", async () => {
  const doc = document.implementation.createHTMLDocument("");
  vi.spyOn(window, "open").mockReturnValue(Object.assign(new EventTarget(), { document: doc, close: vi.fn() }) as never);
  await openWindow();
  expect(host.textContent).toContain("Plots are open in another window.");
  expect(host.textContent).not.toContain("blocked");
});

it("after the run ends the plots stay as the last run until they are closed", async () => {
  await render();
  const close = () => host.querySelector<HTMLButtonElement>("button[aria-label='Close plots']");
  expect(host.querySelector(".bar b")!.textContent).toBe("Live");
  expect(close()).toBeNull();
  await act(async () => store.dispatch({ type: "run", run: undefined }));
  expect(host.querySelector(".bar b")!.textContent).toBe("Last run");
  expect(host.textContent).toContain("Tags (1)");
  await act(async () => close()!.click());
  expect(host.querySelector(".drawer")).toBeNull();
});

it("an on/off tag that flipped and is not in the plot is offered, and goes in with one press", async () => {
  const quiet = h.api.getMockImplementation()!;
  const sw = (tag: string) => ({ tag, kind: "binary", writable: false, min: null, max: null, refused: null });
  h.api.mockImplementation(async (m: string, p: string) => (p.endsWith("/tags") ? { tags: [sw("a.on"), sw("b.on"), sw("c.on")] } : quiet(m, p)));
  const at = (t: number, values: Record<string, number>) =>
    act(async () => store.dispatch({ type: "run", run: { name: "a", rev: 3, t, step_ms: 1, overruns: 0, values, ports: {}, hardware: "off", stopped: null } }));
  const offer = () => [...host.querySelectorAll("button")].find((b) => b.textContent!.includes("flipped"));
  await render();
  await act(async () => store.dispatch({ type: "plotTags", tags: ["a.on"] }));
  await at(2, { "a.on": 1, "b.on": 1, "c.on": 1 });
  expect(offer()).toBeUndefined();
  await at(3, { "a.on": 0, "b.on": 0, "c.on": 1 });
  // a.on is in the plot already and c.on did nothing
  expect(offer()!.textContent).toBe("1 on/off tag flipped: show it");
  await act(async () => offer()!.click());
  expect(store.state.plot.picked).toEqual(["a.on", "b.on"]);
  expect(offer()).toBeUndefined();
});

it("the picked tags outlive a reload of the page", async () => {
  await render();
  expect(host.querySelector(".picker summary")!.textContent).toBe("Tags (1)"); // the default pick
  await act(async () => store.dispatch({ type: "plotTags", tags: [] }));
  await act(() => root.unmount());
  root = createRoot(host);
  await render();
  expect(store.state.plot.picked).toBeUndefined();
  expect(host.querySelector(".picker summary")!.textContent).toBe("Tags (0)");
});
