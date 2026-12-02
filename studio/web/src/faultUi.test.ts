import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { TagInfo } from "./api";
import { Explain } from "./Inspector";
import { faultBadge, useTags } from "./live";
import { RunPanel } from "./RunPanel";
import { StoreProvider, useStore } from "./store";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const h = vi.hoisted(() => ({ api: vi.fn() }));
vi.mock("./api", async (orig) => ({ ...(await orig<typeof import("./api")>()), api: h.api }));
vi.mock("./events", () => ({ connect: () => () => {} }));

const tag = (o: Partial<TagInfo>): TagInfo => ({ tag: "x", kind: "analog", writable: true, min: null, max: null, refused: null, ...o });
const fault = tag({ tag: "s1.fault", min: 0, max: 2, modes: ["ok", "stuck", "fail_high"] });
const load = tag({ tag: "load", min: 0, max: 100 });

let store: ReturnType<typeof useStore>;
const Probe = () => {
  store = useStore();
  return null;
};
let host: HTMLElement;
let root: ReturnType<typeof createRoot>;
const setSel = (el: HTMLSelectElement, v: string) => {
  Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype, "value")!.set!.call(el, v);
  el.dispatchEvent(new Event("change", { bubbles: true }));
};
const setIn = (el: HTMLInputElement, v: string) => {
  Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(el, v);
  el.dispatchEvent(new Event("input", { bubbles: true }));
};
const click = (text: string) =>
  act(async () => void [...host.querySelectorAll("button")].find((b) => b.textContent?.trim() === text)!.click());

beforeEach(async () => {
  vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));
  h.api.mockReset();
  h.api.mockImplementation(async (m: string, p: string) => {
    if (p === "/api/blocks") return [];
    if (p === "/api/diagrams") return [{ name: "a", rev: 3, blocks: 0 }];
    if (p === "/api/runs") return [];
    if (p.endsWith("/validate")) return { issues: [] };
    if (p.endsWith("/tags")) return { tags: [fault, load] };
    if (p.endsWith("/simulate")) return { t: [0], series: {}, refused: [] };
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

describe("fault UI", () => {
  it("Simulate: a modes tag gets a mode select that sends the index; switching tag clears the value", async () => {
    await act(async () => root.render(createElement(StoreProvider, null, createElement(Probe), createElement(Gate))));
    await act(() => store.open("a"));
    await click("+ write");
    const q = <T extends Element>(l: string) => host.querySelector<T>(`[aria-label="${l}"]`)!;
    await act(async () => setIn(q("Write time"), "2"));
    await act(async () => setSel(q("Write tag"), "load"));
    await act(async () => setIn(q("Write value"), "1.5"));
    expect(q("Write value").tagName).toBe("INPUT");
    await act(async () => setSel(q("Write tag"), "s1.fault"));
    const sel = q<HTMLSelectElement>("Write value");
    expect(sel.tagName).toBe("SELECT");
    expect([...sel.options].map((o) => o.textContent)).toEqual(["mode…", "ok", "stuck", "fail_high"]);
    expect(sel.value).toBe(""); // the 1.5 typed for the numeric tag is gone
    await click("Run"); // no mode chosen: nothing is sent (a stale 1.5 would be)
    expect(h.api.mock.calls.some((c) => String(c[1]).endsWith("/simulate"))).toBe(false);
    await act(async () => setSel(sel, "1"));
    await click("Run");
    const sent = h.api.mock.calls.find((c) => String(c[1]).endsWith("/simulate"))![2] as { writes: unknown[] };
    expect(sent.writes).toEqual([{ t: 2, tag: "s1.fault", value: 1 }]);
  });

  it("Inspector lists the mode names of the block's fault tag", async () => {
    await act(async () => root.render(createElement(StoreProvider, null, createElement(Probe), createElement(Gate, { explain: true }))));
    await act(() => store.open("a"));
    expect(host.textContent).toContain("Fault tag s1.fault: 0 ok, 1 stuck, 2 fail_high");
  });

  it("a fault value no mode names still gets a badge and a visible select option", () => {
    expect(faultBadge([fault], { "s1.fault": 7 }, "s1")).toBe("? (7)");
    expect(faultBadge([fault], { "s1.fault": NaN }, "s1")).toBe("? (NaN)");
    expect(faultBadge([fault], { "s1.fault": 0.2 }, "s1")).toBeUndefined();
  });

  it("many callers share one in-flight tags request", async () => {
    const Two = () => (useTags("a", 3), useTags("a", 3), null);
    await act(async () => root.render(createElement(Two)));
    expect(h.api.mock.calls.filter((c) => String(c[1]).endsWith("/tags"))).toHaveLength(1);
  });
});

function Gate({ explain }: { explain?: boolean }) {
  const { state } = useStore();
  if (!state.open) return null;
  return explain
    ? createElement(Explain, { o: state.open, block: { id: "s1", type: "sensor", params: {} } as never })
    : createElement(RunPanel, { onClose() {} });
}
