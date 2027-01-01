import { act, createElement, createRef, type RefObject } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { Inspector } from "./Inspector";
import { StoreProvider, useStore } from "./store";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const h = vi.hoisted(() => ({ api: vi.fn() }));
vi.mock("./api", async (orig) => ({ ...(await orig<typeof import("./api")>()), api: h.api }));
vi.mock("./events", () => ({ connect: (_e: unknown, r: () => void) => (queueMicrotask(r), () => {}) }));

const names = (n: number) => Array.from({ length: n }, (_, i) => `p${i}`);
const spec = (n: number) => ({ name: "t", group: "g", doc: "", ports: [], params: [...names(n), ...(n > 8 ? ["fault_gain"] : [])].map((name) => ({ name, required: false, kind: "Num" })) });
let width = 9;
let host: HTMLElement;
let root: ReturnType<typeof createRoot>;
let store: ReturnType<typeof useStore>;
const Probe = () => ((store = useStore()), null);
const seen: RefObject<number> = createRef<number>() as RefObject<number>;
const fields = () => [...host.querySelectorAll<HTMLInputElement>("table tr:not([hidden]) input")].map((i) => i.getAttribute("aria-label"));
const filter = () => host.querySelector<HTMLInputElement>('[aria-label="Filter parameters"]');
const setIn = (el: HTMLInputElement, v: string) => {
  Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(el, v);
  el.dispatchEvent(new Event("input", { bubbles: true }));
};
const draw = (selected: string | undefined, editRequest: number) =>
  act(async () => root.render(createElement(StoreProvider, null, createElement(Probe), createElement(Inspector, { selected, editRequest, editSeen: seen }))));

beforeEach(async () => {
  vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));
  (seen as { current: number }).current = 0;
  h.api.mockReset();
  h.api.mockImplementation(async (_m: string, p: string) => {
    if (p === "/api/blocks") return [spec(width)];
    if (p === "/api/diagrams") return [{ name: "a", rev: 1, blocks: 2 }];
    if (p.endsWith("/tags")) return { tags: [{ tag: "b1.fault", kind: "analog", writable: true, min: 0, max: 1, refused: null, modes: ["ok", "stuck"] }] };
    if (p.startsWith("/api/suggest")) return { names: [] };
    return { diagram: { version: 2, dt: 0.1, blocks: [{ id: "b1", type: "t" }, { id: "b2", type: "t" }], wires: [] }, rev: 1, ports: {} };
  });
  host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
});
afterEach(async () => {
  await act(() => root.unmount());
  host.remove();
  vi.unstubAllGlobals();
});
const opened = async (n = 9) => {
  width = n;
  await draw(undefined, 0);
  await act(() => store.open("a"));
};

describe("double-click to parameters", () => {
  it("focuses the first field when the edit request changes, and again on a repeat", async () => {
    await opened();
    await draw("b1", 1);
    expect(document.activeElement).toBe(host.querySelector('[aria-label="p0"]'));
    (document.activeElement as HTMLElement).blur();
    await draw("b1", 1);
    expect(document.activeElement).not.toBe(host.querySelector('[aria-label="p0"]'));
    await draw("b1", 2);
    expect(document.activeElement).toBe(host.querySelector('[aria-label="p0"]'));
    expect(host.querySelector('[role="status"]')!.textContent?.trim()).toBe("Editing b1");
  });

  it("a plain selection, or another block after the request, never steals focus", async () => {
    await opened();
    await draw("b1", 0);
    expect(document.activeElement).toBe(document.body);
    await draw("b1", 1);
    (document.activeElement as HTMLElement).blur();
    await draw("b2", 1);
    expect(document.activeElement).toBe(document.body);
    expect(host.querySelector('[role="status"]')!.textContent).toBe("");
  });

  it("a request that arrives with the block (and an inspector that was covered) still focuses", async () => {
    await opened();
    await draw("b2", 1);
    expect(document.activeElement).toBe(host.querySelector('[aria-label="p0"]'));
  });

  it("the filter shows from 9 parameters, not at 8", async () => {
    await opened(8);
    await draw("b1", 0);
    expect(filter()).toBeNull();
    await act(() => root.unmount());
    root = createRoot(host);
    await opened(9);
    await draw("b1", 0);
    expect(filter()).not.toBeNull();
  });

  it("typing hides rows by name, and clearing it brings every row back", async () => {
    await opened();
    await draw("b1", 0);
    const all = fields();
    expect(all).toHaveLength(10);
    await act(async () => setIn(filter()!, "P1"));
    expect(fields()).toEqual(["p1"]);
    await act(async () => setIn(filter()!, "p1 zzz"));
    expect(fields()).toEqual([]);
    await act(async () => setIn(filter()!, ""));
    expect(fields()).toEqual(all);
  });

  it("filtering keeps uncommitted text typed into a row that is hidden", async () => {
    await opened();
    await draw("b1", 0);
    await act(async () => setIn(host.querySelector<HTMLInputElement>('[aria-label="p0"]')!, "42"));
    await act(async () => setIn(filter()!, "p1"));
    expect(fields()).toEqual(["p1"]);
    await act(async () => setIn(filter()!, ""));
    expect(host.querySelector<HTMLInputElement>('[aria-label="p0"]')!.value).toBe("42");
  });

  it("a repeat request for the same block changes the announcement so it is read again", async () => {
    await opened();
    await draw("b1", 1);
    const first = host.querySelector('[role="status"]')!.textContent;
    await draw("b1", 2);
    const second = host.querySelector('[role="status"]')!.textContent;
    expect(first).toContain("Editing b1");
    expect(second).toContain("Editing b1");
    expect(second).not.toBe(first);
  });

  it("the read-only fault tag line is searched too", async () => {
    await opened();
    await draw("b1", 0);
    expect(host.textContent).toContain("Fault tag b1.fault");
    await act(async () => setIn(filter()!, "stuck"));
    expect(host.textContent).toContain("Fault tag b1.fault");
    await act(async () => setIn(filter()!, "p1"));
    expect(host.textContent).not.toContain("Fault tag b1.fault");
  });
});

describe("text in a number field", () => {
  const kinds = { gain: "Num", base: "Const", soc_min: "Num", tag: "Text" };
  const posted = () => h.api.mock.calls.filter(([, p]) => String(p).endsWith("/ops"));
  const type = async (name: string, v: string) => {
    const el = host.querySelector<HTMLInputElement>(`[aria-label="${name}"]`)!;
    await act(async () => el.focus());
    await act(async () => setIn(el, v));
    await act(async () => el.blur());
    return el;
  };
  const open = async () => {
    const before = h.api.getMockImplementation()!;
    h.api.mockImplementation(async (m: string, p: string) =>
      p === "/api/blocks" ? [{ ...spec(1), params: Object.entries(kinds).map(([name, kind]) => ({ name, required: false, kind })) }] : before(m, p),
    );
    await opened();
    await draw("b1", 0);
  };

  it.each([["base", "lots"], ["base", "Infinity"], ["soc_min", "1+1"]])("%s refuses %s", async (name, v) => {
    await open();
    const el = await type(name, v);
    expect(posted()).toEqual([]);
    expect(el.value).toBe("");
    expect(el.getAttribute("aria-invalid")).toBe("true");
    expect(host.querySelector('[role="alert"]')!.textContent).toBe(`"${v}" is not a number. ${name} did not change.`);
    // focus and blur with no edit (tabbing through) keeps the message
    await act(async () => el.focus());
    await act(async () => el.blur());
    expect(host.querySelector('[role="alert"]')).not.toBeNull();
    await type(name, "2");
    expect(host.querySelector('[role="alert"]')).toBeNull();
    expect(posted()).toHaveLength(1);
  });

  it.each([["gain", "k * 2"], ["tag", "lots"], ["base", "1e3"]])("%s accepts %s", async (name, v) => {
    await open();
    await type(name, v);
    expect(posted()).toHaveLength(1);
    expect(host.querySelector('[role="alert"]')).toBeNull();
  });
});

describe("a list of entries", () => {
  it.each(["Points", "Channels"])("a %s param is shown as text and cannot be edited", async (kind) => {
    const base = h.api.getMockImplementation()!;
    h.api.mockImplementation(async (m: string, p: string) => {
      if (p === "/api/blocks") return [{ ...spec(0), params: [{ name: "list", required: true, kind }] }];
      const r = await base(m, p);
      if (r.diagram) r.diagram.blocks[0].params = { list: [{ ch: 1, max: 5 }, { ch: 2, max: 6 }] };
      return r;
    });
    await draw(undefined, 0);
    await act(() => store.open("a"));
    await draw("b1", 0);
    const el = host.querySelector<HTMLInputElement>('[aria-label="list"]')!;
    expect(el.value).toBe('{"ch":1,"max":5}, {"ch":2,"max":6}');
    expect(el.readOnly).toBe(true);
  });
});

describe("plain help", () => {
  it("says what the block is, what it connects to and what each parameter does, and hides the help with its row", async () => {
    await opened();
    store.state.registry[0] = { ...store.state.registry[0]!, about: "It is a tap.", connects: "A tank.", params: names(9).map((name) => ({ name, required: false, kind: "Num", help: `Help of ${name}.` })) };
    await draw("b1", 0);
    expect(host.textContent).toContain("It is a tap.");
    expect(host.textContent).toContain("A tank.");
    const p1 = host.querySelector('[aria-label="p1"]')!;
    expect(document.getElementById(p1.getAttribute("aria-describedby")!)!.textContent).toBe("Help of p1.");
    await act(async () => setIn(filter()!, "p1"));
    expect([...host.querySelectorAll("tr.help:not([hidden])")].map((r) => r.textContent)).toEqual(["Help of p1."]);
  });
});
