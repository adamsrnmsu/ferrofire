import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { BlockMenu, copyClip, duplicateOps, pasteOps, shortcut, freshId, menuPosition, plcWithProgram } from "./BlockMenu";
import type { Block, Diagram } from "./api";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let host: HTMLElement;
let root: ReturnType<typeof createRoot>;
const f = { close: vi.fn(), edit: vi.fn(), ladder: vi.fn(), inside: vi.fn(), dup: vi.fn(), del: vi.fn(), group: vi.fn(), ungroup: vi.fn(), rename: vi.fn(), copy: vi.fn(), paste: vi.fn(), toggle: vi.fn() };
const mount = (ids: string[], types: string[], x = 10, y = 10, off = false) =>
  act(async () => {
    host = document.createElement("div");
    document.body.append(host);
    root = createRoot(host);
    root.render(createElement(BlockMenu, { x, y, ids, types, onClose: f.close, onEdit: f.edit, onLadder: f.ladder, onInside: f.inside, onDuplicate: f.dup, onDelete: f.del, onGroup: f.group, onUngroup: f.ungroup, onRename: f.rename, onCopy: f.copy, onPaste: f.paste, onDisable: f.toggle, off }));
  });
const items = () => [...host.querySelectorAll<HTMLElement>("[role=menuitem]")];
const labels = () => items().map((b) => b.firstChild!.textContent);
const item = (label: string) => items().find((b) => b.firstChild!.textContent === label)!;
const key = (k: string) => act(async () => void document.activeElement!.dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true })));

beforeEach(() => Object.values(f).forEach((m) => m.mockReset()));
afterEach(async () => {
  await act(() => root.unmount());
  host.remove();
});

describe("BlockMenu items", () => {
  it("a plain block has no ladder item", async () => {
    await mount(["g"], ["gain"]);
    expect(labels()).toEqual(["Edit parameters", "Duplicate", "Rename", "Copy", "Copy id", "Make a subsystem", "Disable", "Delete"]);
  });
  it("a plc adds Edit ladder", async () => {
    await mount(["p"], ["plc"]);
    expect(labels()).toEqual(["Edit parameters", "Edit ladder", "Duplicate", "Rename", "Copy", "Copy id", "Make a subsystem", "Disable", "Delete"]);
  });
  it("a feeder opens: Look inside comes first and calls its handler", async () => {
    await mount(["f"], ["feeder"]);
    expect(labels()).toEqual(["Look inside", "Edit parameters", "Duplicate", "Rename", "Copy", "Copy id", "Make a subsystem", "Disable", "Delete"]);
    await act(async () => item("Look inside").click());
    expect(f.inside).toHaveBeenCalledOnce();
  });
  it("several blocks show only the items that act on all of them", async () => {
    await mount(["p", "q"], ["plc", "gain"]);
    expect(labels()).toEqual(["Duplicate", "Copy", "Make a subsystem", "Disable", "Delete"]);
  });
  it("picked blocks that are all disabled offer Enable", async () => {
    await mount(["p", "q"], ["plc", "gain"], 10, 10, true);
    expect(labels()).toEqual(["Duplicate", "Copy", "Make a subsystem", "Enable", "Delete"]);
  });
  it("a subsystem opens and can be taken away; it has no parameters", async () => {
    await mount(["house"], ["subsystem"]);
    expect(labels()).toEqual(["Look inside", "Duplicate", "Rename", "Copy", "Copy id", "Make a subsystem", "Take the box away", "Disable", "Delete"]);
    await act(async () => item("Take the box away").click());
    await act(async () => item("Make a subsystem").click());
    expect(f.ungroup).toHaveBeenCalledOnce();
    expect(f.group).toHaveBeenCalledOnce();
  });
  it("on empty canvas the menu only pastes", async () => {
    await mount([], []);
    expect(labels()).toEqual(["Paste"]);
    expect(host.querySelector("[role=menu]")!.getAttribute("aria-label")).toBe("Canvas");
    await act(async () => items()[0]!.click());
    expect(f.paste).toHaveBeenCalledOnce();
  });
  it("Rename, Copy and Disable call their handlers", async () => {
    await mount(["g"], ["gain"]);
    for (const l of ["Rename", "Copy", "Disable"]) await act(async () => item(l).click());
    expect([f.rename.mock.calls.length, f.copy.mock.calls.length, f.toggle.mock.calls.length]).toEqual([1, 1, 1]);
  });
  it("the first item is focused and the arrows, Home and End rove", async () => {
    await mount(["p"], ["plc"]);
    expect(document.activeElement).toBe(items()[0]);
    await key("ArrowDown");
    expect(document.activeElement).toBe(items()[1]);
    await key("End");
    expect(document.activeElement).toBe(items()[8]);
    await key("ArrowDown");
    expect(document.activeElement).toBe(items()[0]);
    await key("ArrowUp");
    expect(document.activeElement).toBe(items()[8]);
    await key("Home");
    expect(document.activeElement).toBe(items()[0]);
  });
  it("Escape closes and asks for focus back on the block; Tab closes without", async () => {
    await mount(["g"], ["gain"]);
    await key("Escape");
    expect(f.close).toHaveBeenLastCalledWith(true);
    await key("Tab");
    expect(f.close).toHaveBeenLastCalledWith(false);
  });
  it("an item closes the menu then acts", async () => {
    await mount(["p"], ["plc"]);
    await act(async () => item("Edit ladder").click());
    expect(f.close).toHaveBeenCalledWith(false);
    expect(f.ladder).toHaveBeenCalledOnce();
    expect(f.dup).not.toHaveBeenCalled();
    await act(async () => item("Duplicate").click());
    expect(f.dup).toHaveBeenCalledOnce();
  });
  it("Delete and Edit parameters call their handlers", async () => {
    await mount(["g"], ["gain"]);
    await act(async () => item("Edit parameters").click());
    await act(async () => item("Delete").click());
    expect([f.edit.mock.calls.length, f.del.mock.calls.length]).toEqual([1, 1]);
  });
  it("Copy id writes the id to the clipboard", async () => {
    const write = vi.fn();
    vi.stubGlobal("navigator", { clipboard: { writeText: write } });
    await mount(["g"], ["gain"]);
    await act(async () => item("Copy id").click());
    expect(write).toHaveBeenCalledWith("g");
    vi.unstubAllGlobals();
  });
  it("a click outside closes it, a click inside does not", async () => {
    await mount(["g"], ["gain"]);
    await act(async () => void host.firstElementChild!.dispatchEvent(new MouseEvent("pointerdown", { bubbles: true })));
    expect(f.close).not.toHaveBeenCalled();
    await act(async () => void document.body.dispatchEvent(new MouseEvent("pointerdown", { bubbles: true })));
    expect(f.close).toHaveBeenCalledWith(false);
  });
});

describe("helpers", () => {
  it("freshId raises a trailing number past every taken id", () => {
    expect(freshId("sensor1", new Set(["sensor1", "sensor2"]))).toBe("sensor3");
    expect(freshId("s9", new Set(["s9"]))).toBe("s10");
    expect(freshId("pump", new Set(["pump"]))).toBe("pump1");
    expect(freshId("a1", new Set(["a1", "a2", "a3"]))).toBe("a4");
    expect(freshId("x007", new Set())).toBe("x8");
  });
  it("menuPosition keeps the whole menu on screen", () => {
    expect(menuPosition(100, 100, 180, 150, 1000, 800)).toEqual({ x: 100, y: 100 });
    expect(menuPosition(990, 790, 180, 150, 1000, 800)).toEqual({ x: 812, y: 642 });
    expect(menuPosition(-5, -5, 180, 150, 1000, 800)).toEqual({ x: 8, y: 8 });
    expect(menuPosition(5, 5, 2000, 2000, 1000, 800)).toEqual({ x: 8, y: 8 });
  });
  it("plcWithProgram lists plcs that have a string program", () => {
    const b = [
      { id: "p1", type: "plc", params: { program: "main" } },
      { id: "p2", type: "plc" },
      { id: "p3", type: "plc", params: { program: 3 } },
      { id: "g", type: "gain", params: { program: "x" } },
    ];
    expect(plcWithProgram(b)).toEqual(["p1"]);
  });
  it("duplicateOps copies type and params, one step away, with fresh ids and no wires", () => {
    const b = [
      { id: "sensor1", type: "sensor", params: { min: 1 } },
      { id: "sensor2", type: "sensor" },
      { id: "g", type: "gain" },
    ];
    const ops = duplicateOps(b, ["sensor1", "sensor2"], (id) => (id === "sensor1" ? [100, 50] : [0, 0]), 20);
    expect(ops).toEqual([
      { op: "add_block", id: "sensor3", type: "sensor", params: { min: 1 }, at: [120, 70] },
      { op: "add_block", id: "sensor4", type: "sensor", at: [20, 20] },
    ]);
  });
  it("duplicateOps gives a plc its own copy of the ladder program under a fresh name", () => {
    const prog = { vars: [], rungs: [] };
    const b: Block[] = [{ id: "plc1", type: "plc", params: { program: "main", scan_ms: 10 } }, { id: "plc2", type: "plc", params: { program: "main2" } }];
    const ops = duplicateOps(b, ["plc1"], () => [0, 0], 20, { main: prog, main2: prog });
    expect(ops).toEqual([
      { op: "set_program", name: "main1", program: prog },
      { op: "add_block", id: "plc3", type: "plc", params: { program: "main1", scan_ms: 10 }, at: [20, 20] },
    ]);
  });
});

describe("copy and paste", () => {
  const prog = { vars: [], rungs: [] };
  const src: Diagram = {
    version: 2,
    dt: 0.1,
    blocks: [
      { id: "c", type: "constant", params: { value: 1 } },
      { id: "l1", type: "line" },
      { id: "br1", type: "breaker", params: { on: "l1" }, disabled: true },
      { id: "plc1", type: "plc", params: { program: "main" } },
    ],
    wires: [
      { from: "c.out", to: "plc1.in" },
      { from: "plc1.q", to: "br1.closed" },
    ],
    programs: { main: prog },
  };
  const at = (id: string): [number, number] => ({ c: [100, 100], l1: [300, 100], br1: [300, 200], plc1: [500, 100] } as Record<string, [number, number]>)[id]!;

  it("a disabled block stays disabled in a duplicate", () => {
    expect(duplicateOps(src.blocks, ["br1"], at, 20)).toEqual([
      { op: "add_block", id: "br2", type: "breaker", params: { on: "l1" }, at: [320, 220] },
      { op: "set_disabled", id: "br2", disabled: true },
    ]);
  });
  it("paste keeps places, wires between the copies, programs, the flag and a breaker's line, under fresh ids", () => {
    const clip = copyClip(src, ["l1", "br1", "plc1"], at);
    // the wire from a block that was not copied is left behind
    expect(clip.wires).toEqual([{ from: "plc1.q", to: "br1.closed" }]);
    const into = { version: 2, dt: 0.1, blocks: [{ id: "l2", type: "gain" }], wires: [] };
    expect(pasteOps(clip, into, [0, 0])).toEqual([
      { op: "add_block", id: "l3", type: "line", at: [0, 0] },
      { op: "add_block", id: "br2", type: "breaker", params: { on: "l3" }, at: [0, 100] },
      { op: "set_disabled", id: "br2", disabled: true },
      { op: "set_program", name: "main1", program: prog },
      { op: "add_block", id: "plc2", type: "plc", params: { program: "main1" }, at: [200, 0] },
      { op: "connect", from: "plc2.q", to: "br2.closed" },
    ]);
  });
  it("a second paste at the same spot steps aside", () => {
    const clip = copyClip(src, ["c", "l1"], at);
    const into: Diagram = { version: 2, dt: 0.1, blocks: [{ id: "x", type: "gain", at: [200, 0] }, { id: "y", type: "gain", at: [30, 30] }], wires: [] };
    expect(pasteOps(clip, into, [0, 0]).map((o) => o.op === "add_block" && o.at)).toEqual([[60, 60], [260, 60]]);
  });
  it("a later edit of the source does not change the clipboard", () => {
    const d = structuredClone(src);
    const clip = copyClip(d, ["c"], at);
    d.blocks[0]!.params!.value = 9;
    expect(clip.blocks[0]!.params).toEqual({ value: 1 });
  });
  it("shortcut takes Ctrl or Cmd with C or V, never in a text field, on selected text or under a dialog", () => {
    const ev = (key: string, over: KeyboardEventInit = { ctrlKey: true }, target: Element = document.body) => {
      const e = new KeyboardEvent("keydown", { key, ...over });
      Object.defineProperty(e, "target", { value: target });
      return e;
    };
    expect(shortcut(ev("c"))).toBe("copy");
    expect(shortcut(ev("V", { metaKey: true }))).toBe("paste");
    expect(shortcut(ev("c", {}))).toBeUndefined();
    expect(shortcut(ev("x"))).toBeUndefined();
    expect(shortcut(ev("v", { ctrlKey: true, shiftKey: true }))).toBeUndefined();
    expect(shortcut(ev("c", { ctrlKey: true }, document.createElement("input")))).toBeUndefined();
    const select = vi.spyOn(window, "getSelection").mockReturnValue({ toString: () => "picked" } as Selection);
    expect(shortcut(ev("c"))).toBeUndefined();
    select.mockRestore();
    const dialog = document.createElement("div");
    dialog.setAttribute("role", "dialog");
    document.body.append(dialog);
    expect(shortcut(ev("v"))).toBeUndefined();
    dialog.remove();
  });
});
