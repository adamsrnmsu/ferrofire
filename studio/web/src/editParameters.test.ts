import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { ApiError } from "./api";
import { App } from "./App";
import { StoreProvider } from "./store";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const h = vi.hoisted(() => ({ api: vi.fn() }));
vi.mock("./api", async (orig) => ({ ...(await orig<typeof import("./api")>()), api: h.api }));
// the canvas needs a layout engine: a button stands in for its double-click
vi.mock("./Canvas", async () => {
  const { createElement } = await import("react");
  return { Canvas: ({ onEditParameters }: { onEditParameters(id: string): void }) => createElement("button", { onClick: () => onEditParameters("b1") }, "double-click b1") };
});
vi.mock("./events", () => ({ connect: (_e: unknown, r: () => void) => (queueMicrotask(r), () => {}) }));

const t = { name: "t", group: "g", doc: "", ports: [], params: [{ name: "alpha", required: false, kind: "Num" }] };
let host: HTMLElement;
let root: ReturnType<typeof createRoot>;
const btn = (s: string) => [...host.querySelectorAll("button")].find((b) => b.textContent?.includes(s))!;
const click = (s: string) => act(async () => void btn(s).click());

beforeEach(async () => {
  vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));
  h.api.mockReset();
  h.api.mockImplementation(async (_m: string, p: string) => {
    if (p.startsWith("/api/range")) throw new ApiError(404, "no range");
    if (p === "/api/blocks") return [t];
    if (p === "/api/diagrams") return [{ name: "a", rev: 1, blocks: 1, kind: "diagram" }];
    if (p.includes("/lessons")) return [];
    if (p.endsWith("/run")) return { name: "a", rev: 1, t: 0, step_ms: 1, overruns: 0, values: {}, ports: {}, hardware: "off", stopped: null };
    if (p.endsWith("/tags") || p.startsWith("/api/suggest")) return { tags: [], names: [] };
    return { diagram: { version: 2, dt: 0.1, blocks: [{ id: "b1", type: "t" }], wires: [] }, rev: 1, ports: {}, issues: [] };
  });
  host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
  await act(async () => root.render(createElement(StoreProvider, null, createElement(App))));
  await act(async () => {
    const sel = host.querySelector("select")!;
    Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype, "value")!.set!.call(sel, "a");
    sel.dispatchEvent(new Event("change", { bubbles: true }));
  });
});
afterEach(async () => {
  await act(() => root.unmount());
  host.remove();
  vi.unstubAllGlobals();
});

it("a double-click closes Lessons, shows the block's inspector and focuses its first field", async () => {
  await click("Lessons");
  expect(host.querySelector(".lessons")).not.toBeNull();
  await click("double-click b1");
  expect(host.querySelector(".lessons")).toBeNull();
  expect(host.querySelector(".insp h3")!.textContent).toBe("b1");
  expect(document.activeElement).toBe(host.querySelector('[aria-label="alpha"]'));
});

it("during a live run it only selects and says to stop the run", async () => {
  await click("Run live");
  await click("double-click b1");
  expect(host.textContent).toContain("Stop the run to edit parameters.");
  expect(host.querySelector('[aria-label="alpha"]')).toBeNull();
});
