import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Op, Program } from "./api";
import { Ladder } from "./LadderDialog";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

type Opts = { done?(): void; onError?(e: unknown): void };
const h = vi.hoisted(() => ({
  state: {} as Record<string, unknown>,
  sent: [] as unknown[][],
  refuse: undefined as string | undefined,
  /** The answer of the server waits for this. */
  hold: undefined as Promise<void> | undefined,
}));
const w = vi.hoisted(() => ({ writes: [] as unknown[], downloads: [] as string[][], refused: [] as { tag: string; reason: string }[], fail: undefined as string | undefined }));
vi.mock("./live", () => ({
  writeTags: async (_n: string, ws: unknown[]) => (w.writes.push(ws), { refused: w.refused }),
}));
vi.mock("./api", async (orig) => ({ ...(await orig<typeof import("./api")>()), download: async (u: string, f: string) => {
    if (w.fail !== undefined) throw new Error(w.fail);
    w.downloads.push([u, f]);
  } }));
vi.mock("./store", async (orig) => ({
  pendingPrograms: (await orig<typeof import("./store")>()).pendingPrograms,
  say: (e: unknown) => (e instanceof Error ? e.message : String(e)),
  useStore: () => ({
    state: h.state,
    edit: async (ops: Op[], o?: Opts) => {
      h.sent.push(ops);
      if (h.refuse !== undefined) return o?.onError?.(new Error(h.refuse));
      const programs = (h.state.open as { diagram: { programs: Record<string, Program> } }).diagram.programs;
      const op = ops[0] as Op;
      if (op.op === "import_tc6") {
        // what the server does: one LD pou goes to `into` when given, else each pou is a program under its lowercased name
        const doc = new DOMParser().parseFromString(op.xml, "text/xml");
        const names = [...doc.getElementsByTagName("pou")].map((p) => p.getAttribute("name")!.toLowerCase());
        for (const n of op.into !== undefined ? [op.into] : names) programs[n] = { vars: [], rungs: [[{ coil: "z" }]] };
      } else if (op.op === "set_program") programs[op.name] = op.program;
      await h.hold;
      o?.done?.();
    },
  }),
}));

const vars: Program["vars"] = [
  { name: "start", address: "%IX0.0", type: "BOOL", desc: "Start button" },
  { name: "stop", address: "%IX0.1", type: "BOOL" },
  { name: "motor", address: "%QX0.0", type: "BOOL" },
];
const base: Program = { vars, rungs: [[{ contact: "start" }, { coil: "motor" }]] };
let host: HTMLElement;
let root: ReturnType<typeof createRoot>;
const program = () => (h.state.open as { diagram: { programs: Record<string, Program> } }).diagram.programs["p"]!;
const sent = () => h.sent.map((o) => (o[0] as { program: Program }).program);

const set = (p: Program, run = false) => {
  h.state = { open: { name: "d", rev: 1, diagram: { programs: { p } } }, run: run ? {} : undefined, runPrograms: run ? { p: structuredClone(p) } : undefined };
};
const mount = (onClose = () => {}) => act(async () => root.render(createElement(Ladder, { name: "p", block: "plc1", onClose })));
const app = () => host.querySelector<HTMLElement>('[role="application"]')!;
const key = (k: string, init: KeyboardEventInit = {}) => act(async () => void app().dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true, ...init })));
const click = (el: Element) => act(async () => void el.dispatchEvent(new MouseEvent("click", { bubbles: true })));
const at = (path: string) => host.querySelector(`[data-path="${path}"]`)!;
const status = () => host.querySelector('[role="status"]')!.textContent;
const button = (name: string) => host.querySelector<HTMLButtonElement>(`button[aria-label="${name}"]`)!;
const type = (el: HTMLInputElement | HTMLSelectElement, v: string) =>
  act(async () => {
    Object.getOwnPropertyDescriptor(Object.getPrototypeOf(el), "value")!.set!.call(el, v);
    el.dispatchEvent(new Event(el instanceof HTMLSelectElement ? "change" : "input", { bubbles: true }));
  });
const combo = () => host.querySelector<HTMLInputElement>('[role="combobox"]')!;
const options = () => [...host.querySelectorAll('[role="option"]')].map((o) => o.textContent);

beforeEach(async () => {
  h.sent = [];
  w.writes = [];
  w.downloads = [];
  w.refused = [];
  w.fail = undefined;
  h.refuse = undefined;
  h.hold = undefined;
  set(structuredClone(base));
  host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
  await mount();
});
afterEach(async () => {
  await act(() => root.unmount());
  host.remove();
});

describe("ladder dialog", () => {
  it("labels every element and slot", () => {
    const labels = [...host.querySelectorAll("svg [data-path]")].map((g) => g.getAttribute("aria-label"));
    expect(labels).toContain("Rung 1, start of series");
    expect(labels).toContain("Rung 1, contact start, normally open, address %IX0.0");
    expect(labels).toContain("Rung 1, coil motor, address %QX0.0");
    expect(labels).toContain("Rung 1, position 1");
    // no slot after the coil is offered
    expect(labels).not.toContain("Rung 1, position 2");
    expect(labels.every((l) => l)).toBe(true);
    expect(app().getAttribute("aria-label")).toBe("Ladder editor");
  });

  it("shows the program as Instruction List, or why it cannot", async () => {
    const box = () => host.querySelector<HTMLTextAreaElement>('textarea[aria-label="Instruction List"]')!;
    expect(box().value).toBe("RUNG\nLD start\nST motor");
    expect(box().readOnly).toBe(false);
    set({ vars, rungs: [[{ parallel: [[{ contact: "start" }]] }]] });
    await mount();
    expect(box().value).toBe("");
    expect(box().readOnly).toBe(true);
    expect(box().parentElement!.querySelector('[role="alert"]')!.textContent).toBe("rung 1: a parallel needs two legs or more");
    expect(box().parentElement!.querySelector("button")).toBeNull();
    expect(button("Delete").disabled).toBe(false);
  });

  describe("typed Instruction List", () => {
    const box = () => host.querySelector<HTMLTextAreaElement>('textarea[aria-label="Instruction List"]')!;
    const enter = (t: string) =>
      act(async () => {
        Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")!.set!.call(box(), t);
        box().dispatchEvent(new Event("input", { bubbles: true }));
      });
    const act_ = (name: string) => [...box().parentElement!.querySelectorAll("button")].find((b) => b.textContent === name)!;
    const alert = () => box().parentElement!.querySelector('[role="alert"]')?.textContent;
    const text = "RUNG\nLD start\nST motor";

    it("redraws on typing and locks the drawing", async () => {
      set(structuredClone(base), true);
      h.state.run = { values: { "plc1.force.start": 0 }, ladder: { "plc1.start": 0 } };
      await mount();
      expect(host.querySelector(".forcehit")).not.toBeNull();
      await enter("LD start\nAND stop\nST motor");
      expect(at("r0.2").getAttribute("aria-label")).toContain("coil motor");
      expect(host.querySelector(".forcehit")).toBeNull();
      for (const b of ["Coil", "Delete", "Add rung", "Import"]) expect(button(b).disabled).toBe(true);
      expect(button("Export").disabled).toBe(false);
      expect(button("Clear all forces").disabled).toBe(false);
      await click(at("r0.1"));
      expect(host.querySelector(".ladder-props")).toBeNull();
      await key("Delete");
      expect(h.sent).toHaveLength(0);
    });

    it("an error keeps the last good drawing", async () => {
      await enter("LD start\nAND stop\nST motor");
      await enter("LD start\nAND nope\nST motor");
      expect(alert()).toBe("line 2, column 5: `nope` is not a variable of this program");
      expect(at("r0.1").getAttribute("aria-label")).toContain("contact stop");
      expect(act_("Apply").disabled).toBe(true);
    });

    it("Apply sends one set_program, and Undo takes it back", async () => {
      await enter("LD start\nAND stop\nST motor\nRUNG");
      await click(act_("Apply"));
      expect(sent()).toHaveLength(1);
      expect(program().rungs).toEqual([[{ contact: "start" }, { contact: "stop" }, { coil: "motor" }], []]);
      expect(button("Undo").disabled).toBe(false);
      await click(button("Undo"));
      expect(program()).toEqual(base);
      expect(box().value).toBe(text);
    });

    it("a refused Apply keeps the text", async () => {
      h.refuse = "no";
      await enter("LD stop\nST motor");
      await click(act_("Apply"));
      expect(box().value).toBe("LD stop\nST motor");
      expect(status()).toBe("no");
    });

    it("Apply of a comment sends nothing, drops it and frees the toolbar", async () => {
      await enter(`(* note *)\n${text}`);
      expect(button("Delete").disabled).toBe(true);
      await click(act_("Apply"));
      expect(h.sent).toHaveLength(0);
      expect(box().value).toBe(text);
      expect(button("Delete").disabled).toBe(false);
    });

    it("Revert brings back the printed text and drawing", async () => {
      await enter("");
      expect(status()).toContain("1 rung,");
      expect(host.querySelector('[data-path="r0.1"]')).toBeNull();
      await click(act_("Revert"));
      expect(box().value).toBe(text);
      expect(at("r0.1")).not.toBeNull();
      expect(button("Delete").disabled).toBe(false);
    });

    it("a change of the variables only keeps the typed text and checks it again", async () => {
      await enter("LD lamp\nST motor");
      expect(alert()).toContain("`lamp` is not a variable");
      program().vars.push({ name: "lamp", type: "BOOL" });
      await mount();
      expect(box().value).toBe("LD lamp\nST motor");
      expect(alert()).toBeUndefined();
      expect(at("r0.0").getAttribute("aria-label")).toContain("contact lamp");
    });

    it("a variable added in the JSON box keeps the dialog and the typed text", async () => {
      const closed = vi.fn();
      await mount(closed);
      await enter("LD lamp\nST motor");
      const json = host.querySelector<HTMLTextAreaElement>('textarea[aria-label="Program text"]')!;
      await act(async () => {
        Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")!.set!.call(json, JSON.stringify({ ...base, vars: [...vars, { name: "lamp", type: "BOOL" }] }));
        json.dispatchEvent(new Event("input", { bubbles: true }));
      });
      await click([...json.parentElement!.querySelectorAll("button")].find((b) => b.textContent === "Apply")!);
      await mount(closed);
      expect(sent()).toHaveLength(1);
      expect(closed).not.toHaveBeenCalled();
      expect(box().value).toBe("LD lamp\nST motor");
      expect(alert()).toBeUndefined();
    });

    it("a one-leg parallel leaves the toolbar on", async () => {
      set({ vars, rungs: [[{ parallel: [[{ contact: "start" }]] }]] });
      await mount();
      expect(button("Delete").disabled).toBe(false);
    });
  });

  it("slots in different legs have different labels", async () => {
    set({ vars, rungs: [[{ parallel: [[{ contact: "start" }], [{ contact: "stop" }]] }]] });
    await mount();
    const slots = [...host.querySelectorAll('svg [data-path*=".s"]')].map((g) => g.getAttribute("aria-label"));
    expect(new Set(slots).size).toBe(slots.length);
  });

  it("a place picked while an edit is saved stays picked", async () => {
    let answer = () => {};
    h.hold = new Promise((ok) => (answer = ok));
    await click(at("r0.0"));
    await key("b"); // Branch picks the new empty leg when it is saved
    await click(at("r0.s1"));
    await act(async () => answer());
    expect(h.sent).toHaveLength(1);
    expect(at("r0.s1").getAttribute("aria-current")).toBe("true");
    // with no click in between, the new leg is picked
    await click(at("r0.1"));
    await key("b");
    expect(at("r0.1.1.s0").getAttribute("aria-current")).toBe("true");
  });

  it("arrows move between elements and slots, Escape clears", async () => {
    await key("ArrowRight");
    expect(status()).toContain("Rung 1, start of series");
    await key("ArrowRight");
    expect(status()).toContain("Rung 1, contact start, normally open, address %IX0.0");
    await key("ArrowRight");
    expect(status()).toContain("Rung 1, position 1");
    await key("ArrowRight");
    expect(status()).toContain("Rung 1, coil motor");
    await key("ArrowRight"); // the end: stays
    expect(status()).toContain("Rung 1, coil motor");
    await key("ArrowLeft");
    expect(status()).toContain("position 1");
    expect(at("r0.s1").getAttribute("aria-current")).toBe("true");
    expect(app().getAttribute("aria-activedescendant")).toBe(at("r0.s1").id);
    await key("Escape");
    expect(status()).not.toContain("position 1");
    expect(host.querySelector("[aria-current=true]")).toBeNull();
  });

  it("arrows up and down move between legs", async () => {
    set({ vars, rungs: [[{ parallel: [[{ contact: "start" }], [{ contact: "stop" }]] }, { coil: "motor" }]] });
    await mount();
    await click(at("r0.0.0.0"));
    await key("ArrowDown");
    expect(status()).toContain("contact stop");
    await key("ArrowUp");
    expect(status()).toContain("contact start");
  });

  it("a click selects, Enter on a slot opens the picker and Enter picks", async () => {
    await click(at("r0.s1"));
    expect(status()).toContain("position 1");
    await key("Enter");
    expect(combo()).not.toBeNull();
    await type(combo(), "sto");
    expect(options()).toEqual(["stop  %IX0.1", "New tag…"]);
    await act(async () => void combo().dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true })));
    expect(sent()).toHaveLength(1);
    expect(program().rungs[0]).toEqual([{ contact: "start" }, { contact: "stop" }, { coil: "motor" }]);
    expect(host.querySelector('[role="combobox"]')).toBeNull();
  });

  it("a toolbar tool with a slot selected asks for the tag, a coil's picker offers outputs only", async () => {
    await click(at("r0.s1"));
    await click(button("Coil"));
    expect(options()).toEqual(["motor  %QX0.0", "New tag…"]);
    await click(host.querySelector('[role="option"]')!);
    // a coil in the middle of a rung is refused locally, and nothing is sent
    expect(sent()).toHaveLength(0);
    expect(status()).toMatch(/follow a coil/);
  });

  it("the toolbar inserts a timer without asking and the picker Escape cancels", async () => {
    await click(at("r0.s0"));
    await click(button("TON"));
    expect(program().rungs[0]![0]).toEqual({ timer: "TON", instance: "t1", preset_ms: 1000 });
    await key("ArrowRight");
    await click(button("NO contact"));
    expect(combo()).not.toBeNull();
    await act(async () => void combo().dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true })));
    expect(host.querySelector('[role="combobox"]')).toBeNull();
    expect(sent()).toHaveLength(1);
  });

  it("New tag creates a variable and inserts it in one set_program", async () => {
    await click(at("r0.s0"));
    await click(button("NO contact"));
    await type(combo(), "lamp");
    await click([...host.querySelectorAll('[role="option"]')].find((o) => o.textContent === "New tag…")!);
    const f = (n: string) => host.querySelector<HTMLInputElement>(`[aria-label="${n}"]`)!;
    expect(f("Name").value).toBe("lamp");
    expect(f("Address").value).toBe("%IX0.2");
    await type(f("Description"), "Lamp lit");
    await type(f("Kind") as unknown as HTMLInputElement, "out");
    expect(f("Address").value).toBe("%QX0.1");
    await click(button("Create tag"));
    expect(sent()).toHaveLength(1);
    expect(program().vars.at(-1)).toEqual({ name: "lamp", address: "%QX0.1", type: "BOOL", desc: "Lamp lit" });
    expect(program().rungs[0]![0]).toEqual({ contact: "lamp" });
  });

  it("New tag declares a REAL on a %QD address", async () => {
    await click(at("r0.s0"));
    await click(button("NO contact"));
    await type(combo(), "flow");
    await click([...host.querySelectorAll('[role="option"]')].find((o) => o.textContent === "New tag…")!);
    const f = (n: string) => host.querySelector<HTMLInputElement>(`[aria-label="${n}"]`)!;
    await type(f("Type"), "REAL");
    await type(f("Kind"), "out");
    expect(f("Address").value).toBe("%QD0");
    await click(button("Create tag"));
    expect(program().vars.at(-1)).toEqual({ name: "flow", address: "%QD0", type: "REAL" });
  });

  it("a bad new tag shows why and sends nothing", async () => {
    await click(at("r0.s0"));
    await click(button("NO contact"));
    await type(combo(), "Start");
    await click([...host.querySelectorAll('[role="option"]')].find((o) => o.textContent === "New tag…")!);
    await click(button("Create tag"));
    expect(status()).toMatch(/name/);
    expect(sent()).toHaveLength(0);
  });

  it("Delete removes the element, b branches, l adds a leg", async () => {
    await click(at("r0.0"));
    await key("b");
    expect(program().rungs[0]![0]).toEqual({ parallel: [[{ contact: "start" }], []] });
    expect(status()).toContain("start of series"); // the empty leg's slot is selected
    expect(host.querySelector("[aria-current=true]")!.getAttribute("data-path")).toBe("r0.0.1.s0");
    await key("l");
    expect(program().rungs[0]![0]).toEqual({ parallel: [[{ contact: "start" }], [], []] });
    expect(host.querySelector("[aria-current=true]")!.getAttribute("data-path")).toBe("r0.0.2.s0");
    await key("Delete"); // the empty leg goes
    expect(program().rungs[0]![0]).toEqual({ parallel: [[{ contact: "start" }], []] });
    await click(at("r0.0.0.0"));
    await key("Delete");
    expect(program().rungs[0]).toEqual([{ coil: "motor" }]);
  });

  it("shift+arrow extends the selection and branch wraps it", async () => {
    set({ vars, rungs: [[{ contact: "start" }, { contact: "stop" }, { coil: "motor" }]] });
    await mount();
    await click(at("r0.0"));
    await key("ArrowRight", { shiftKey: true }); // slot
    await key("ArrowRight", { shiftKey: true }); // stop
    expect(host.querySelectorAll("[aria-current=true]").length).toBeGreaterThanOrEqual(2);
    await key("b");
    expect(program().rungs[0]).toEqual([{ parallel: [[{ contact: "start" }, { contact: "stop" }], []] }, { coil: "motor" }]);
  });

  it("a server refusal appears in the live region and the drawing keeps the stored program", async () => {
    h.refuse = "rung 1: nope";
    await click(at("r0.1"));
    await key("Delete");
    expect(status()).toContain("rung 1: nope");
    expect(program()).toEqual(base);
    expect(sent()).toHaveLength(1);
    expect(at("r0.1")).not.toBeNull();
  });

  it("a live run takes edits, shows them as pending without forcing, and applies them", async () => {
    const calls: [string, string | undefined][] = [];
    let answer = () => new Response("{}");
    vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => (calls.push([url, init?.method]), answer()));
    set(structuredClone(base), true);
    h.state = { ...h.state, run: { values: { "plc1.force.start": 0, "plc1.forceval.start": 0 }, ladder: {} } };
    await mount();
    const applyButton = () => [...host.querySelectorAll("button")].find((b) => b.textContent === "Apply to run");
    expect(host.textContent).not.toContain("Pending changes");
    expect(applyButton()).toBeUndefined();
    expect(host.querySelector(".forcehit")).not.toBeNull();
    expect(button("Add rung").disabled).toBe(false);
    await click(button("Add rung"));
    await mount();
    expect(host.textContent).toContain("Pending changes");
    expect(host.querySelector(".forcehit")).toBeNull();
    expect(button("Clear all forces")).not.toBeNull();

    answer = () => new Response(JSON.stringify({ error: "rung 2: nope" }), { status: 422 });
    await click(applyButton()!);
    expect(calls).toEqual([["/api/diagrams/d/run/apply", "POST"]]);
    expect(host.querySelector(".ladder-pending .err")!.textContent).toBe("rung 2: nope");
    expect(host.textContent).toContain("the run still has its older logic");
    answer = () => new Response(JSON.stringify({ rev: 2 }));
    await click(applyButton()!);
    expect(host.querySelector(".err")).toBeNull();

    // the run's next event carries the new revision: the store takes these programs as the run's
    h.state = { ...h.state, runPrograms: { p: structuredClone(program()) } };
    await mount();
    expect(host.textContent).not.toContain("Pending changes");
    expect(host.querySelector(".forcehit")).not.toBeNull();
    // a page that joined a run it cannot match to the saved diagram counts as pending
    h.state = { ...h.state, runPrograms: undefined };
    await mount();
    expect(applyButton()).toBeDefined();
    expect(host.textContent).toContain("the run may have older logic");
    vi.unstubAllGlobals();
  });

  it("rung buttons add, move and delete rungs; Undo and Redo step one gesture", async () => {
    await click(at("r0.0"));
    await click(button("Add rung"));
    expect(program().rungs).toEqual([base.rungs[0], []]);
    expect(button("Undo").disabled).toBe(false);
    await click(button("Rung down"));
    expect(sent()).toHaveLength(1); // the new rung is selected and last: moving it down is not a gesture
    await click(at("r0.s0"));
    await click(button("Rung down"));
    expect(program().rungs).toEqual([[], base.rungs[0]]);
    await click(button("Undo"));
    expect(program().rungs).toEqual([base.rungs[0], []]);
    await click(button("Redo"));
    expect(program().rungs).toEqual([[], base.rungs[0]]);
    await click(button("Undo"));
    await click(button("Undo"));
    expect(program()).toEqual(base);
    expect(button("Undo").disabled).toBe(true);
    await click(at("r0.0"));
    await click(button("Delete rung"));
    expect(program().rungs).toEqual([[]]);
  });

  it("a counter preset takes an INT variable", async () => {
    set({ vars: [...vars, { name: "lim", type: "INT" }], rungs: [[{ counter: "CTU", instance: "c1", preset: 3 }]] });
    await mount();
    await click(at("r0.0"));
    const preset = host.querySelector<HTMLInputElement>('[aria-label="Preset (count or INT tag)"]')!;
    await type(preset, "lim");
    await act(async () => void preset.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true })));
    expect(program().rungs[0]![0]).toEqual({ counter: "CTU", instance: "c1", preset: "lim" });
  });

  it("presets and operands edit in place", async () => {
    set({ vars, rungs: [[{ timer: "TON", instance: "t1", preset_ms: 5 }, { compare: ">", a: "start", b: 2 }, { coil: "motor" }]] });
    await mount();
    await click(at("r0.0"));
    const preset = host.querySelector<HTMLInputElement>('[aria-label="Preset (ms or TIME tag)"]')!;
    await type(preset, "250");
    await act(async () => void preset.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true })));
    expect(program().rungs[0]![0]).toEqual({ timer: "TON", instance: "t1", preset_ms: 250 });
    await click(at("r0.1"));
    const b = host.querySelector<HTMLInputElement>('[aria-label="B"]')!;
    await type(b, "9");
    await act(async () => void b.dispatchEvent(new FocusEvent("focusout", { bubbles: true })));
    expect(program().rungs[0]![1]).toEqual({ compare: ">", a: "start", b: 9 });
    const op = host.querySelector<HTMLSelectElement>('[aria-label="Operator"]')!;
    await type(op, "<=");
    expect(program().rungs[0]![1]).toEqual({ compare: "<=", a: "start", b: 9 });
    // a refused value shows why and leaves the program
    await click(at("r0.0"));
    const again = host.querySelector<HTMLInputElement>('[aria-label="Preset (ms or TIME tag)"]')!;
    await type(again, "abc");
    await act(async () => void again.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true })));
    expect(status()).toMatch(/`abc` is not a variable/);
    expect(program().rungs[0]![0]).toEqual({ timer: "TON", instance: "t1", preset_ms: 250 });
  });

  it("an empty program shows one placeholder rung and edits from it", async () => {
    set({ vars: [], rungs: [] });
    await mount();
    expect(host.querySelector('[data-path="r0.s0"]')).not.toBeNull();
    await click(at("r0.s0"));
    await click(button("TON"));
    expect(program().rungs).toEqual([[{ timer: "TON", instance: "t1", preset_ms: 1000 }]]);
  });

  it("with nothing selected a tool appends to the last rung", async () => {
    await click(button("TON"));
    expect(program().rungs[0]).toEqual([{ contact: "start" }, { coil: "motor" }]); // after a coil: refused
    expect(status()).toMatch(/follow a coil/);
    set({ vars, rungs: [[{ contact: "start" }]] });
    await mount();
    await click(button("TON"));
    expect(program().rungs[0]).toEqual([{ contact: "start" }, { timer: "TON", instance: "t1", preset_ms: 1000 }]);
  });

  it("the JSON text follows the stored program", async () => {
    await click(at("r0.1"));
    await key("Delete");
    const ta = host.querySelector<HTMLTextAreaElement>('[aria-label="Program text"]')!;
    expect(JSON.parse(ta.value).rungs).toEqual([[{ contact: "start" }]]);
  });

  describe("forcing and import", () => {
    const running = (ladder: Record<string, number>, values: Record<string, number> = {}) => {
      set(structuredClone(base), true);
      h.state.run = {
        values: { "plc1.force.start": 0, "plc1.forceval.start": 0, "plc1.force.stop": 0, "plc1.forceval.stop": 0, ...values },
        ladder: { "plc1.start": 0, "plc1.stop": 0, "plc1.motor": 0, ...ladder },
      };
    };
    const forceHit = (path: string) => at(path).querySelectorAll<SVGElement>(".hit")[1]!;
    const sentWrites = () => w.writes.map((x) => Object.fromEntries((x as { tag: string; value: number }[]).map((y) => [y.tag, y.value])));
    it("first click forces the opposite of the current value", async () => {
      running({ "plc1.start": 0 });
      await mount();
      await click(forceHit("r0.0"));
      expect(sentWrites()).toEqual([{ "plc1.force.start": 1, "plc1.forceval.start": 1 }]);
    });
    it("a click on a forced contact flips the value and the F clears", async () => {
      running({ "plc1.start": 1 }, { "plc1.force.start": 1, "plc1.forceval.start": 1 });
      await mount();
      expect(host.querySelector('[aria-label="Release force on start"] rect.fbox')).not.toBeNull();
      await click(forceHit("r0.0"));
      await click(host.querySelector('[aria-label="Release force on start"]')!);
      expect(sentWrites()).toEqual([{ "plc1.force.start": 1, "plc1.forceval.start": 0 }, { "plc1.force.start": 0 }]);
      expect(host.textContent).toContain("F");
    });
    it("Clear all forces writes every force to 0", async () => {
      running({});
      await mount();
      await click(button("Clear all forces"));
      expect(sentWrites()).toEqual([{ "plc1.force.start": 0, "plc1.force.stop": 0 }]);
    });
    it("a click on a coil forces its variable; its F says a release may keep the value", async () => {
      running({ "plc1.motor": 1 }, { "plc1.force.motor": 0 });
      await mount();
      await click(forceHit("r0.1"));
      expect(sentWrites()).toEqual([{ "plc1.force.motor": 1, "plc1.forceval.motor": 0 }]);
      running({}, { "plc1.force.motor": 1, "plc1.force.start": 1 });
      await mount();
      const title = (v: string) => host.querySelector(`[aria-label="Release force on ${v}"] title`)!.textContent;
      expect(at("r0.1").querySelector(".sym.forced")).not.toBeNull();
      expect(title("motor")).toContain("keeps this value");
      expect(title("start")).toBe("Release the force");
    });
    it("no click target without force tags", async () => {
      set({ vars, rungs: [[{ contact: "t1.Q" }, { coil: "motor" }]] }, true);
      h.state.run = { values: { "plc1.force.start": 0 }, ladder: {} };
      await mount();
      expect(host.querySelector(".forcehit")).toBeNull();
    });
    it("write refusals are shown", async () => {
      running({});
      w.refused = [{ tag: "plc1.force.start", reason: "not writable" }];
      await mount();
      await click(forceHit("r0.0"));
      expect(status()).toBe("plc1.force.start: not writable");
    });
    it("no force controls without a run", () => {
      expect(button("Clear all forces")).toBeNull();
      expect(host.querySelector(".forcehit")).toBeNull();
      expect(host.querySelector(".rungs [tabindex], .rungs [role=button]")).toBeNull();
    });
    const press = async (el: Element, k: string, init: KeyboardEventInit = {}) => {
      const e = new KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true, ...init });
      await act(async () => void el.dispatchEvent(e));
      return e;
    };
    it("Enter and Space on a contact or coil force it, as a click does", async () => {
      running({ "plc1.motor": 1 }, { "plc1.force.motor": 0 });
      await mount();
      const contact = forceHit("r0.0");
      expect(contact.getAttribute("tabindex")).toBe("0");
      expect(contact.getAttribute("role")).toBe("button");
      expect(contact.getAttribute("aria-label")).toBe("Force start: not forced");
      expect((await press(contact, "Enter")).defaultPrevented).toBe(true);
      expect((await press(forceHit("r0.1"), " ")).defaultPrevented).toBe(true);
      expect(sentWrites()).toEqual([{ "plc1.force.start": 1, "plc1.forceval.start": 1 }, { "plc1.force.motor": 1, "plc1.forceval.motor": 0 }]);
    });
    it("other keys, chords and a held key force nothing", async () => {
      running({});
      await mount();
      await press(forceHit("r0.0"), "a");
      await press(forceHit("r0.0"), "Enter", { ctrlKey: true });
      await press(forceHit("r0.0"), "Enter", { repeat: true });
      expect(sentWrites()).toEqual([]);
    });
    it("Enter on the F releases the force and puts the focus back on the contact", async () => {
      running({ "plc1.start": 1 }, { "plc1.force.start": 1, "plc1.forceval.start": 1 });
      await mount();
      expect(forceHit("r0.0").getAttribute("aria-label")).toBe("Force start: forced to 1");
      const f = host.querySelector<SVGElement>('[aria-label="Release force on start"]')!;
      expect(f.getAttribute("tabindex")).toBe("0");
      await press(f, "Enter");
      expect(sentWrites()).toEqual([{ "plc1.force.start": 0 }]);
      expect(document.activeElement).toBe(forceHit("r0.0"));
    });

    const file = (text: string, name = "x.xml") => new File([text], name, { type: "text/xml" });
    const choose = (f: File) =>
      act(async () => {
        const input = host.querySelector<HTMLInputElement>('input[type="file"]')!;
        Object.defineProperty(input, "files", { value: [f], configurable: true });
        input.dispatchEvent(new Event("change", { bubbles: true }));
      });
    const tc6 = '<project><types><pous><pou name="Other" pouType="program"><body><LD/></body></pou></pous></types></project>';
    it("a refused import names the file and the reason and leaves the program", async () => {
      h.refuse = "pou `Main` is reserved";
      await choose(file("<project/>", "bad.xml"));
      expect(host.querySelector(".err")!.textContent).toBe("bad.xml is outside the supported ladder subset: pou `Main` is reserved");
      expect(program()).toEqual(base);
    });
    it("a one-pou import lands in the program the block runs, as one undoable edit", async () => {
      const send = vi.spyOn(h.sent, "push");
      await choose(file(tc6));
      // `into` is the dialog's program, so the block (which runs it) runs the imported ladder
      expect(send).toHaveBeenCalledWith([{ op: "import_tc6", xml: tc6, into: "p" }]);
      expect(Object.keys((h.state.open as { diagram: { programs: object } }).diagram.programs)).toEqual(["p"]);
      expect(host.querySelector("h2")!.textContent).toBe("Ladder: p");
      expect(status()).toBe("Imported Other as p. Undo restores the old one.");
      expect(program().rungs).toEqual([[{ coil: "z" }]]);
      await click(button("Undo"));
      expect(program()).toEqual(base);
    });
    it("a several-pou import keeps the pous' names and says which program the block runs", async () => {
      const send = vi.spyOn(h.sent, "push");
      const two = '<project><types><pous><pou name="Other" pouType="program"><body><LD/></body></pou><pou name="Third"><body><LD/></body></pou></pous></types></project>';
      h.state.open = { name: "d", rev: 1, diagram: { programs: { p: base }, blocks: [{ id: "plc1", type: "plc", params: { program: "p" } }] } };
      await mount();
      await choose(file(two));
      expect(send).toHaveBeenCalledWith([{ op: "import_tc6", xml: two }]);
      expect(host.querySelector("h2")!.textContent).toBe("Ladder: other");
      expect(status()).toBe("Imported other, third. plc1 runs p, not other: set its program to other (Inspector) to run it.");
    });
    it("Export downloads <program>.xml", async () => {
      await click(button("Export"));
      expect(w.downloads).toEqual([["/api/diagrams/d/programs/p/tc6", "p.xml"]]);
    });
    it("a failed export shows the reason", async () => {
      w.fail = "Not Found";
      await click(button("Export"));
      expect(host.querySelector(".err")!.textContent).toBe("Not Found");
      expect(w.downloads).toEqual([]);
    });
  });
});

describe("Structured Text", () => {
  const st = "PROGRAM main\nVAR\n  motor AT %QX0.0 : BOOL;\nEND_VAR\nmotor := TRUE;\nEND_PROGRAM\n";
  const box = () => host.querySelector<HTMLTextAreaElement>('textarea[aria-label="Structured Text"]')!;
  const enter = (t: string) =>
    act(async () => {
      Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")!.set!.call(box(), t);
      box().dispatchEvent(new Event("input", { bubbles: true }));
    });
  const act_ = (name: string) => [...box().closest(".dialog")!.querySelectorAll("button")].find((b) => b.textContent === name)!;
  const open = async (p: Program = { vars: [vars[2]!], rungs: [], st }, run = false) => {
    set(p, run);
    await mount();
  };
  const importFile = async (name: string, content: string) => {
    const input = host.querySelector<HTMLInputElement>('input[aria-label="Import file"]')!;
    Object.defineProperty(input, "files", { value: [new File([content], name)], configurable: true });
    await act(async () => void input.dispatchEvent(new Event("change", { bubbles: true })));
    await act(() => new Promise((r) => setTimeout(r, 0)));
  };

  it("shows the text with line numbers in place of the ladder tools, IL and drawing", async () => {
    await open();
    expect(box().value).toBe(st);
    expect(host.querySelector(".st-gutter")!.children).toHaveLength(7);
    expect(app()).toBeNull();
    expect(host.querySelector('textarea[aria-label="Instruction List"]')).toBeNull();
    expect(button("Coil")).toBeNull();
    expect(act_("Write as Structured Text")).toBeUndefined();
    expect(act_("Apply").disabled).toBe(true);
    expect(host.querySelector("table")).toBeNull();
  });

  it("Apply sends one op and Undo takes it back", async () => {
    await open();
    const next = st.replace("TRUE", "FALSE");
    await enter(next);
    expect(button("Import").disabled).toBe(true);
    await click(act_("Apply"));
    expect(h.sent).toEqual([[{ op: "set_program", name: "p", program: { vars: [], rungs: [], st: next } }]]);
    await click(button("Undo"));
    expect(box().value).toBe(st);
    await click(button("Redo"));
    expect(box().value).toBe(next);
  });

  it("a refusal marks its line, puts the caret there and keeps the text", async () => {
    await open();
    const next = st.replace("motor := TRUE;", "motor := 1;");
    await enter(next);
    h.refuse = "p: line 5, column 10: cannot assign INT to BOOL variable `motor`";
    await click(act_("Apply"));
    expect(host.querySelector('[role="alert"]')!.textContent).toBe(h.refuse);
    expect(host.querySelector(".st-gutter .bad")!.textContent).toBe("5");
    expect(box().value).toBe(next);
    expect(document.activeElement).toBe(box());
    expect(box().selectionStart).toBe(next.indexOf("1;"));
    await enter(st);
    expect(host.querySelector('[role="alert"]')).toBeNull();
    expect(host.querySelector(".st-gutter .bad")).toBeNull();
  });

  it("marks the line of a stored program with an error, from the block's issue", async () => {
    set({ vars: [vars[2]!], rungs: [], st });
    const message = "plc1.p: line 5, column 10: unknown variable";
    Object.assign(h.state.open!, { issues: [{ block: "plc1", severity: "error", message }] });
    await mount();
    expect(host.querySelector('[role="alert"]')!.textContent).toBe(message);
    expect(host.querySelector(".st-gutter .bad")!.textContent).toBe("5");
    await enter("x");
    expect(host.querySelector('[role="alert"]')).toBeNull();
  });

  it("a press beside the box closes it, but not over typed text", async () => {
    set({ vars: [vars[2]!], rungs: [], st });
    const closed = vi.fn();
    await mount(closed);
    const beside = () => act(async () => void host.querySelector("dialog")!.dispatchEvent(new MouseEvent("mousedown", { bubbles: true })));
    await enter("x");
    await beside();
    expect(closed).not.toHaveBeenCalled();
    await click(act_("Revert"));
    await beside();
    expect(closed).toHaveBeenCalledTimes(1);
  });

  it("Revert brings back the stored text", async () => {
    await open();
    await enter("x");
    await click(act_("Revert"));
    expect(box().value).toBe(st);
    expect(h.sent).toHaveLength(0);
  });

  it("an empty program offers a template; a ladder program keeps the drawing", async () => {
    expect(act_2("Write as Structured Text")).toBeUndefined();
    expect(app()).not.toBeNull();
    await open({ vars: [], rungs: [] });
    await click(act_2("Write as Structured Text")!);
    expect(h.sent).toHaveLength(1);
    expect(box().value).toMatch(/^PROGRAM main\n[^]*END_PROGRAM\n$/);
    await click(button("Undo"));
    expect(app()).not.toBeNull();
  });
  const act_2 = (name: string) => [...host.querySelectorAll("button")].find((b) => b.textContent === name);

  it("imports a .st file as this program and shows why one is refused", async () => {
    await importFile("tank.st", st);
    expect(h.sent).toEqual([[{ op: "set_program", name: "p", program: { vars: [], rungs: [], st } }]]);
    expect(box().value).toBe(st);
    expect(status()).toBe("Imported tank.st as p. Undo restores the old one.");
    h.refuse = "p: line 1, column 1: no";
    await importFile("bad.ST", "nope");
    expect(host.textContent).toContain("bad.ST: p: line 1, column 1: no");
    expect(box().value).toBe(st);
  });

  it("Export saves the text as <program>.st and never asks for TC6", async () => {
    await open();
    const url = vi.fn(() => "blob:x");
    Object.assign(URL, { createObjectURL: url, revokeObjectURL: () => {} });
    const names: string[] = [];
    const press = vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(function (this: HTMLAnchorElement) {
      names.push(this.download);
    });
    await click(button("Export"));
    press.mockRestore();
    expect(names).toEqual(["p.st"]);
    expect(w.downloads).toEqual([]);
  });

  it("a run shows the block's values, and none while edits wait", async () => {
    set({ vars: [vars[2]!], rungs: [], st }, true);
    h.state.run = { values: {}, ladder: { "plc1.motor": 1, "plc1.t1.ET": 250, "plc2.motor": 0 } };
    await mount();
    expect([...host.querySelectorAll("tbody tr")].map((r) => r.textContent)).toEqual(["motor1", "t1.ET250"]);
    h.state.runPrograms = { p: {} };
    await mount();
    expect(host.querySelector("table")).toBeNull();
  });
});
