import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiError } from "./api";
import { App, stepKey } from "./App";
import soap from "./fixtures/soapRange.json";
import { StoreProvider } from "./store";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const h = vi.hoisted(() => ({ api: vi.fn() }));
vi.mock("./api", async (orig) => ({ ...(await orig<typeof import("./api")>()), api: h.api }));
// the canvas needs a real layout engine; it is covered by the build and the e2e tests
vi.mock("./Canvas", () => ({
  Canvas: ({ open, onInside }: { open: { name: string; diagram: { blocks: { id: string }[] } }; onInside(id: string): void }) => [
    `${open.name}: ${open.diagram.blocks.length} blocks`,
    createElement("button", { key: "in", onClick: () => onInside(open.diagram.blocks.at(-1)!.id) }, "enter"),
  ],
}));
vi.mock("./FeederView", () => ({ FeederView: ({ block, onBack }: { block: string; onBack(): void }) => createElement("button", { onClick: onBack }, `inside ${block}`) }));
// React Flow needs a real layout engine; RangeView.test.ts covers the view
vi.mock("./RangeView", () => ({ RangeView: ({ state, onSelect }: { state: { range?: { nodes: { host: string }[] } | null }; onSelect(h: string): void }) => createElement("div", { "aria-label": "Range network" }, state.range ? state.range.nodes.map((n) => createElement("button", { key: n.host, onClick: () => onSelect(n.host) }, n.host)) : "no range") }));
vi.mock("./events", () => ({ connect: (_e: unknown, r: () => void) => (queueMicrotask(r), () => {}) }));

const dg = { version: 2, dt: 0.01, blocks: [{ id: "b0", type: "gain" }], wires: [] };
let list: { name: string; rev: number; blocks: number; kind: string }[];
let rangeReply: unknown;
let model: string;
let blocks: { id: string; type: string }[];
let host: HTMLElement;
let root: ReturnType<typeof createRoot>;

const change = (el: Element, value: string, proto: unknown) =>
  act(async () => {
    Object.getOwnPropertyDescriptor(proto, "value")!.set!.call(el, value);
    el.dispatchEvent(new Event(el instanceof HTMLSelectElement ? "change" : "input", { bubbles: true }));
  });

beforeEach(async () => {
  sessionStorage.clear();
  vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));
  list = [{ name: "a", rev: 1, blocks: 1, kind: "diagram" }, { name: "m", rev: 2, blocks: 0, kind: "model" }];
  h.api.mockReset();
  rangeReply = undefined;
  model = "version: 1\n";
  blocks = dg.blocks;
  h.api.mockImplementation(async (m: string, p: string, b?: { name: string }) => {
    if (p.startsWith("/api/range/events")) return { events: [], values: {}, last: 0 };
    if (p === "/api/range") {
      if (rangeReply === undefined) throw new ApiError(404, "no range");
      return rangeReply;
    }
    if (p === "/api/blocks") return [{ name: "gain", group: "hardware", doc: "", ports: [], params: [] }];
    if (p.endsWith("/hardware/check")) return { devices: [{ block: "b0", endpoint: "127.0.0.1:1", ok: true, outputs: [], watchdog: false, inputs: [] }] };
    if (p === "/api/diagrams" && m === "POST") {
      list = [...list, { name: b!.name, rev: 1, blocks: 0, kind: "diagram" }];
      return { rev: 1 };
    }
    if (p === "/api/diagrams") return list;
    if (p.endsWith("/validate")) return { issues: [] };
    if (p === "/api/diagrams/m") return { kind: "model", rev: 2, text: model };
    return { kind: "diagram", diagram: { ...dg, blocks }, rev: 1, ports: {} };
  });
  host = document.createElement("div");
  root = createRoot(host);
  await act(async () => root.render(createElement(StoreProvider, null, createElement(App))));
});
afterEach(async () => {
  await act(() => root.unmount());
  vi.unstubAllGlobals();
});

const press = (label: string) =>
  act(async () => [...host.querySelectorAll("button")].find((b) => b.textContent === label)!.dispatchEvent(new MouseEvent("click", { bubbles: true })));
const labels = () => [...host.querySelectorAll("button")].map((b) => b.textContent);

describe("App", () => {
  it("the Range toggle flips aria-pressed and swaps the diagram for the range, and back", async () => {
    await change(host.querySelector("select")!, "a", HTMLSelectElement.prototype);
    const toggle = () => [...host.querySelectorAll("button")].find((b) => b.textContent === "Range")!;
    expect(toggle().getAttribute("aria-pressed")).toBe("false");
    expect(host.textContent).toContain("a: 1 blocks");
    await press("Range");
    expect(toggle().getAttribute("aria-pressed")).toBe("true");
    expect(host.querySelector("[aria-label='Range network']")).not.toBeNull();
    expect(host.textContent).not.toContain("a: 1 blocks");
    await press("Range");
    expect(toggle().getAttribute("aria-pressed")).toBe("false");
    expect(host.textContent).toContain("a: 1 blocks");
  });

  it("Range mode hides the Run, Tutor, Lessons and Hardware controls", async () => {
    await change(host.querySelector("select")!, "a", HTMLSelectElement.prototype);
    for (const l of ["▶ Run live", "Tutor", "Lessons", "Validate"]) expect(labels()).toContain(l);
    await press("Range");
    for (const l of ["▶ Run live", "Tutor", "Lessons", "Validate", "Simulate", "Import…"]) expect(labels()).not.toContain(l);
    expect(host.querySelector("aside.pal")).toBeNull();
  });

  it("choosing a host in the range shows its details in the panel", async () => {
    rangeReply = soap;
    await act(async () => root.unmount());
    root = createRoot(host);
    await act(async () => root.render(createElement(StoreProvider, null, createElement(App))));
    await press("Range");
    expect(host.querySelector("[aria-label='Range panel']")!.textContent).toContain("Select a host");
    await press("rtu-1");
    const panel = host.querySelector("[aria-label='Range panel']")!.textContent!;
    expect(panel).toContain("tcp://10.117.4.101:20000");
    expect(panel).toContain("bus-242.voltage");
  });

  it("choosing a diagram opens it", async () => {
    await change(host.querySelector("select")!, "a", HTMLSelectElement.prototype);
    expect(host.textContent).toContain("a: 1 blocks");
    expect(host.textContent).toContain("rev 1");
  });

  it("a reload shows the diagram that was open, and a link that names one comes first", async () => {
    const reload = async (hash = "") => {
      await act(async () => root.unmount());
      window.history.replaceState(null, "", "/" + hash);
      root = createRoot(host);
      await act(async () => root.render(createElement(StoreProvider, null, createElement(App))));
    };
    expect(host.textContent).toContain("Choose or create a diagram.");
    await change(host.querySelector("select")!, "a", HTMLSelectElement.prototype);
    await reload();
    expect(host.textContent).toContain("a: 1 blocks");
    await reload("#diagram=m");
    expect(host.querySelector("[aria-label='Model text']")).not.toBeNull();
    await reload();
    expect(host.querySelector("[aria-label='Model text']")).not.toBeNull();
  });

  it("a link to a diagram or the range shows it in the open page, with no reload", async () => {
    const follow = (hash: string) =>
      act(async () => {
        window.history.replaceState(null, "", hash);
        window.dispatchEvent(new HashChangeEvent("hashchange"));
      });
    await follow("#diagram=a");
    expect(host.textContent).toContain("a: 1 blocks");
    await follow("#range");
    expect(host.querySelector("[aria-label='Range network']")).not.toBeNull();
    await follow("#diagram=a");
    expect(host.querySelector("[aria-label='Range network']")).toBeNull();
    expect(host.textContent).toContain("a: 1 blocks");
    expect(window.location.hash).toBe("");
  });

  it("a run-only model shows its text and offers Run but no editing", async () => {
    await change(host.querySelector("select")!, "m", HTMLSelectElement.prototype);
    expect(host.querySelector("[aria-label='Model text']")!.textContent).toBe("version: 1\n");
    const buttons = [...host.querySelectorAll("button")].map((b) => b.textContent);
    expect(buttons).toContain("▶ Run live");
    for (const gone of ["Validate", "Simulate"]) expect(buttons).not.toContain(gone);
    expect(host.querySelector(".pill")).toBeNull();
  });

  it("the inside of a feeder takes the place of its diagram, and Back returns to it", async () => {
    blocks = [...dg.blocks, { id: "fd", type: "feeder" }];
    await change(host.querySelector("select")!, "a", HTMLSelectElement.prototype);
    expect(host.querySelector("aside.pal")).not.toBeNull();
    await press("enter");
    expect(labels()).toContain("inside fd");
    expect(host.textContent).not.toContain("a: 2 blocks");
    // no palette and no inspector: nothing in there can be edited, but it can be run
    expect(host.querySelectorAll("aside")).toHaveLength(0);
    expect(labels()).toContain("▶ Run live");
    expect(labels()).not.toContain("Validate");
    await press("inside fd");
    expect(host.textContent).toContain("a: 2 blocks");
  });

  it("another diagram does not open inside its feeder", async () => {
    blocks = [{ id: "fd", type: "feeder" }];
    list = [...list, { name: "b", rev: 1, blocks: 1, kind: "diagram" }];
    await change(host.querySelector("select")!, "a", HTMLSelectElement.prototype);
    await press("enter");
    await change(host.querySelector("select")!, "m", HTMLSelectElement.prototype);
    expect(labels()).not.toContain("inside fd");
    await change(host.querySelector("select")!, "a", HTMLSelectElement.prototype);
    expect(host.textContent).toContain("a: 1 blocks");
  });

  it("a run-only model with a feeder can be looked into, another one cannot", async () => {
    await change(host.querySelector("select")!, "m", HTMLSelectElement.prototype);
    expect(labels()).not.toContain("Look inside the feeder");
    await change(host.querySelector("select")!, "a", HTMLSelectElement.prototype);
    model = "version: 1\npower: {feeder: x.feeder.json}\n";
    await change(host.querySelector("select")!, "m", HTMLSelectElement.prototype);
    await press("Look inside the feeder");
    expect(labels()).toContain("inside feeder");
    await press("inside feeder");
    expect(host.querySelector("[aria-label='Model text']")).not.toBeNull();
  });

  it("New from template opens the dialog", async () => {
    h.api.mockImplementation(async (_m: string, p: string) => (p === "/api/templates" ? [] : p === "/api/blocks" ? [] : list));
    const b = [...host.querySelectorAll("button")].find((x) => x.textContent === "New from template…")!;
    await act(async () => b.dispatchEvent(new MouseEvent("click", { bubbles: true })));
    expect(host.querySelector("[aria-label='New from template']")).not.toBeNull();
  });

  it("New... asks for a name, creates the diagram and opens it", async () => {
    await change(host.querySelector("select")!, "\u0000new", HTMLSelectElement.prototype);
    const input = host.querySelector("input")!;
    await change(input, "fresh", HTMLInputElement.prototype);
    await act(async () => host.querySelector("form")!.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true })));
    expect(h.api).toHaveBeenCalledWith("POST", "/api/diagrams", { name: "fresh" });
    expect(host.textContent).toContain("fresh: 1 blocks");
    expect(host.querySelector("form")).toBeNull();
  });

  it("a toast shows and a click dismisses it", async () => {
    h.api.mockImplementationOnce(async () => {
      throw new Error("boom");
    });
    await change(host.querySelector("select")!, "\u0000new", HTMLSelectElement.prototype);
    await change(host.querySelector("input")!, "x", HTMLInputElement.prototype);
    await act(async () => host.querySelector("form")!.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true })));
    const t = host.querySelector(".toast")!;
    expect(t.textContent).toBe("Error: boom");
    await act(async () => t.dispatchEvent(new MouseEvent("click", { bubbles: true })));
    expect(host.querySelector(".toast")).toBeNull();
  });

  it("hardware mode is passed to the run, and a refused start turns it off again", async () => {
    await change(host.querySelector("select")!, "a", HTMLSelectElement.prototype);
    const btn = (label: string) => [...host.querySelectorAll("button")].find((b) => b.textContent?.includes(label)) as HTMLButtonElement;
    const click = (label: string) => act(async () => btn(label).click());
    const arm = async () => {
      await click("Hardware mode");
      for (let i = 0; i < 3; i++) await click("Next");
      await click("Confirm");
      expect(btn("Hardware mode").getAttribute("aria-pressed")).toBe("true");
    };
    const base = h.api.getMockImplementation()!;
    h.api.mockImplementation(async (m: string, p: string, b?: unknown) => {
      if (m === "POST" && p.endsWith("/run")) throw new Error("refused");
      return base(m, p, b as { name: string });
    });
    await arm();
    await click("Run live");
    expect(h.api).toHaveBeenCalledWith("POST", "/api/diagrams/a/run", { hardware: true });
    expect(btn("Hardware mode").getAttribute("aria-pressed")).toBe("false");
    // the next Run live is a plain one until the operator walks through again
    h.api.mockClear();
    await click("Run live");
    expect(h.api).toHaveBeenCalledWith("POST", "/api/diagrams/a/run", {});
  });

  it("the force count stays in sight while Lessons, Tutor or Range takes the live panel's place, once", async () => {
    const base = h.api.getMockImplementation()!;
    const run = { name: "a", rev: 1, t: 1, step_ms: 0.1, overruns: 0, values: { "p.force.x": 1, "p.forceval.x": 1 }, ports: {}, hardware: "off", stopped: null };
    h.api.mockImplementation(async (m: string, p: string, b?: unknown) => {
      if (p === "/api/runs") return ["a"];
      if (p === "/api/diagrams/a/run") return run;
      if (p === "/api/diagrams/a/run/history") return { tags: [], t: [], rows: [] };
      if (p.endsWith("/tags")) return { tags: [] };
      if (p.endsWith("/run/writes")) return { refused: [{ tag: "p.force.x", reason: "not writable" }] };
      if (p === "/api/lessons") return [];
      return base(m, p, b as { name: string });
    });
    await change(host.querySelector("select")!, "a", HTMLSelectElement.prototype);
    const badges = () => host.querySelectorAll(".pill.forced").length;
    expect(badges()).toBe(1);
    expect(host.querySelector(".forcebar")).toBeNull();
    for (const panel of ["Lessons", "Tutor", "Range"]) {
      await press(panel);
      expect(host.querySelector(".forcebar .pill.forced")!.textContent).toBe("1 forced");
      expect(badges()).toBe(1);
      await press(panel);
      expect(host.querySelector(".forcebar")).toBeNull();
    }
    await press("Lessons");
    await press("Clear all forces");
    expect(h.api).toHaveBeenCalledWith("POST", "/api/diagrams/a/run/writes", { writes: [{ tag: "p.force.x", value: 0 }] });
    expect(host.textContent).toContain("refused p.force.x: not writable");
  });

  it("a warning-only validate result still reads valid", async () => {
    h.api.mockImplementation(async (_m: string, p: string) => {
      if (p === "/api/blocks") return [];
      if (p === "/api/diagrams") return list;
      return { diagram: dg, rev: 1, ports: {}, issues: [{ block: null, port: null, message: "program `p` is unused", severity: "warning" }] };
    });
    await change(host.querySelector("select")!, "a", HTMLSelectElement.prototype);
    expect(host.querySelector(".pill")!.textContent).toBe("valid");
  });

  describe("Ladder header button", () => {
    const withBlocks = (blocks: unknown[]) => {
      const base = h.api.getMockImplementation()!;
      h.api.mockImplementation(async (m: string, p: string, b?: unknown) =>
        p === "/api/diagrams/a" ? { kind: "diagram", diagram: { ...dg, blocks, programs: { main: { vars: [], rungs: [] }, aux: { vars: [], rungs: [] } } }, rev: 1, ports: {} } : base(m, p, b as { name: string }),
      );
    };
    const ladderBtn = () => [...host.querySelectorAll("header button")].find((b) => b.textContent?.startsWith("Ladder"));
    const openA = () => change(host.querySelector("select")!, "a", HTMLSelectElement.prototype);

    it("is absent without a plc that has a program", async () => {
      withBlocks([{ id: "b0", type: "gain" }, { id: "p", type: "plc" }]);
      await openA();
      expect(ladderBtn()).toBeUndefined();
    });

    it("one plc opens its ladder directly", async () => {
      withBlocks([{ id: "p1", type: "plc", params: { program: "main" } }]);
      await openA();
      expect(ladderBtn()!.textContent).toBe("Ladder");
      await act(async () => ladderBtn()!.dispatchEvent(new MouseEvent("click", { bubbles: true })));
      expect(host.querySelector("[role=dialog][aria-label='Ladder main']")).not.toBeNull();
    });

    it("several plcs open a menu to choose from", async () => {
      withBlocks([{ id: "p1", type: "plc", params: { program: "main" } }, { id: "p2", type: "plc", params: { program: "aux" } }]);
      await openA();
      expect(host.querySelector("[role=dialog]")).toBeNull();
      await act(async () => ladderBtn()!.dispatchEvent(new MouseEvent("click", { bubbles: true })));
      const items = [...host.querySelectorAll("header [role=menuitem]")];
      expect(items.map((i) => i.textContent)).toEqual(["p1", "p2"]);
      await act(async () => items[1]!.dispatchEvent(new MouseEvent("click", { bubbles: true })));
      expect(host.querySelector("[role=dialog][aria-label='Ladder aux']")).not.toBeNull();
      expect(host.querySelector("header [role=menu]")).toBeNull();
    });
  });
});

describe("stepKey", () => {
  const press = (key: string, init: KeyboardEventInit = {}, el: Element = document.body) => {
    let got: ReturnType<typeof stepKey>;
    const on = (e: Event) => (got = stepKey(e as KeyboardEvent));
    document.addEventListener("keydown", on);
    el.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, ...init }));
    document.removeEventListener("keydown", on);
    return got;
  };
  afterEach(() => document.body.replaceChildren());

  it("knows the usual keys, with Cmd and with Ctrl", () => {
    expect(press("z", { metaKey: true })).toBe("undo");
    expect(press("z", { ctrlKey: true })).toBe("undo");
    expect(press("Z", { metaKey: true, shiftKey: true })).toBe("redo");
    expect(press("y", { ctrlKey: true })).toBe("redo");
    for (const i of [{}, { ctrlKey: true, altKey: true }]) expect(press("z", i)).toBeUndefined();
    expect(press("Y", { ctrlKey: true, shiftKey: true })).toBeUndefined();
    expect(press("a", { ctrlKey: true })).toBeUndefined();
  });

  it("leaves text fields and dialogs their own undo", () => {
    const input = document.body.appendChild(document.createElement("input"));
    expect(press("z", { ctrlKey: true }, input)).toBeUndefined();
    document.body.appendChild(document.createElement("div")).setAttribute("role", "dialog");
    expect(press("z", { ctrlKey: true })).toBeUndefined();
  });
});
