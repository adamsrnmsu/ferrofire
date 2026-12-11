import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiError } from "./api";
import { App } from "./App";
import { StoreProvider } from "./store";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const h = vi.hoisted(() => ({ api: vi.fn() }));
vi.mock("./api", async (orig) => ({ ...(await orig<typeof import("./api")>()), api: h.api }));
vi.mock("./Canvas", () => ({ Canvas: () => null }));
vi.mock("./events", () => ({ connect: (_e: unknown, r: () => void) => (queueMicrotask(r), () => {}) }));

const registry = [
  { name: "gain", group: "control", doc: "Multiply", params: [], ports: [] },
  { name: "sine_wave", group: "signal", doc: "A sine", params: [], ports: [] },
];
const dg = { version: 2, dt: 0.01, blocks: [{ id: "g1", type: "gain" }, { id: "g2", type: "gain" }, { id: "o1", type: "output", params: { tag: "freq.hz" } }], wires: [] };
let issueBlock = "g2";
let extra: typeof registry = [];
let host: HTMLElement;
let root: ReturnType<typeof createRoot>;

const click = (el: Element) => act(async () => void el.dispatchEvent(new MouseEvent("click", { bubbles: true })));
const text = (el: Element) => el.textContent ?? "";
const btn = (t: string) => [...host.querySelectorAll("button")].find((b) => text(b).includes(t))!;

beforeEach(async () => {
  vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));
  issueBlock = "g2";
  extra = [];
  h.api.mockReset();
  h.api.mockImplementation(async (_m: string, p: string) => {
    if (p.startsWith("/api/range")) throw new ApiError(404, "no range");
    if (p === "/api/blocks") return [...registry, ...extra];
    if (p === "/api/diagrams") return [{ name: "a", rev: 1, blocks: 2 }];
    if (p.endsWith("/validate")) return { issues: [{ block: issueBlock, port: "in", message: "unwired" }] };
    if (p.endsWith("/tags")) return { tags: [{ tag: "g1.out" }, { tag: "g2.out" }, { tag: "freq.hz" }] };
    if (p.includes("/explain")) return { text: `because ${decodeURIComponent(p.split("tag=")[1]!)}` };
    return { diagram: dg, rev: 1, ports: {} };
  });
  host = document.createElement("div");
  root = createRoot(host);
  await act(async () => root.render(createElement(StoreProvider, null, createElement(App))));
  const sel = host.querySelector("select")!;
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype, "value")!.set!.call(sel, "a");
    sel.dispatchEvent(new Event("change", { bubbles: true }));
  });
});
afterEach(async () => {
  await act(() => root.unmount());
  vi.unstubAllGlobals();
});

describe("editor chrome", () => {
  it("the issue pill selects its block, and the inspector explains only that block's tags", async () => {
    await click(btn("1 issue"));
    expect(text(host.querySelector(".insp")!)).toContain("g2");
    expect(btn("Explain g2.out")).toBeTruthy();
    expect(btn("Explain g1.out")).toBeUndefined();
    expect(btn("Explain freq.hz")).toBeUndefined();
    await click(btn("Explain g2.out"));
    expect(text(host.querySelector(".explain")!)).toBe("because g2.out");
  });

  it("an output block explains the tag its parameter names", async () => {
    issueBlock = "o1";
    await click(btn("Validate"));
    await click(btn("1 issue"));
    await click(btn("Explain freq.hz"));
    expect(text(host.querySelector(".explain")!)).toBe("because freq.hz");
  });

  it("palette search matches the chip text and groups by group", async () => {
    const chips = () => [...host.querySelectorAll(".chip")].map(text);
    expect(chips()).toEqual(["gain", "sine wave"]);
    const q = host.querySelector<HTMLInputElement>(".search")!;
    await act(async () => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(q, "sine wave");
      q.dispatchEvent(new Event("input", { bubbles: true }));
    });
    expect(chips()).toEqual(["sine wave"]);
  });

  it("lists the ibr group after frequency and before control", async () => {
    const blk = (name: string, group: string) => ({ name, group, doc: name, params: [], ports: [] });
    extra = [blk("inverter", "ibr"), blk("pv", "ibr"), blk("wind_turbine", "ibr"), blk("battery", "ibr"), blk("system_frequency", "frequency"), blk("generator", "power")];
    await act(async () => root.unmount());
    root = createRoot(host);
    await act(async () => root.render(createElement(StoreProvider, null, createElement(App))));
    expect([...host.querySelectorAll(".grp")].map(text)).toEqual(["power", "frequency", "ibr", "control", "signal"]);
    const sec = [...host.querySelectorAll("section")].find((s) => text(s.querySelector(".grp")!) === "ibr")!;
    expect([...sec.querySelectorAll(".chip")].map(text).sort()).toEqual(["battery", "inverter", "pv", "wind turbine"]);
  });

  it("clicking a palette chip adds that block", async () => {
    await click(btn("sine wave"));
    const call = h.api.mock.calls.find((c) => c[1] === "/api/diagrams/a/ops")!;
    expect(call[2].ops[0]).toMatchObject({ op: "add_block", type: "sine_wave" });
  });

  it("an edit revalidates", async () => {
    h.api.mockClear();
    await click(btn("gain"));
    const posts = h.api.mock.calls.map((c) => `${c[0]} ${c[1]}`);
    expect(posts.indexOf("POST /api/diagrams/a/validate")).toBeGreaterThan(posts.indexOf("POST /api/diagrams/a/ops"));
  });
});
