import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { BlockMenu, duplicateOps, freshId, menuPosition, plcWithProgram } from "./BlockMenu";
import type { Block } from "./api";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let host: HTMLElement;
let root: ReturnType<typeof createRoot>;
const f = { close: vi.fn(), edit: vi.fn(), ladder: vi.fn(), dup: vi.fn(), del: vi.fn() };
const mount = (ids: string[], types: string[], x = 10, y = 10) =>
  act(async () => {
    host = document.createElement("div");
    document.body.append(host);
    root = createRoot(host);
    root.render(createElement(BlockMenu, { x, y, ids, types, onClose: f.close, onEdit: f.edit, onLadder: f.ladder, onDuplicate: f.dup, onDelete: f.del }));
  });
const items = () => [...host.querySelectorAll<HTMLElement>("[role=menuitem]")];
const labels = () => items().map((b) => b.textContent);
const key = (k: string) => act(async () => void document.activeElement!.dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true })));

beforeEach(() => Object.values(f).forEach((m) => m.mockReset()));
afterEach(async () => {
  await act(() => root.unmount());
  host.remove();
});

describe("BlockMenu items", () => {
  it("a plain block has no ladder item", async () => {
    await mount(["g"], ["gain"]);
    expect(labels()).toEqual(["Edit parameters", "Duplicate", "Copy id", "DeleteDel"]);
  });
  it("a plc adds Edit ladder", async () => {
    await mount(["p"], ["plc"]);
    expect(labels()).toEqual(["Edit parameters", "Edit ladder", "Duplicate", "Copy id", "DeleteDel"]);
  });
  it("several blocks show only Duplicate and Delete", async () => {
    await mount(["p", "q"], ["plc", "gain"]);
    expect(labels()).toEqual(["Duplicate", "DeleteDel"]);
  });
  it("the first item is focused and the arrows, Home and End rove", async () => {
    await mount(["p"], ["plc"]);
    expect(document.activeElement).toBe(items()[0]);
    await key("ArrowDown");
    expect(document.activeElement).toBe(items()[1]);
    await key("End");
    expect(document.activeElement).toBe(items()[4]);
    await key("ArrowDown");
    expect(document.activeElement).toBe(items()[0]);
    await key("ArrowUp");
    expect(document.activeElement).toBe(items()[4]);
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
    await act(async () => items()[1]!.click());
    expect(f.close).toHaveBeenCalledWith(false);
    expect(f.ladder).toHaveBeenCalledOnce();
    await act(async () => items()[3]!.click());
    expect(f.dup).not.toHaveBeenCalled();
    await act(async () => items()[2]!.click());
    expect(f.dup).toHaveBeenCalledOnce();
  });
  it("Delete and Edit parameters call their handlers", async () => {
    await mount(["g"], ["gain"]);
    await act(async () => items()[0]!.click());
    await act(async () => items()[3]!.click());
    expect([f.edit.mock.calls.length, f.del.mock.calls.length]).toEqual([1, 1]);
  });
  it("Copy id writes the id to the clipboard", async () => {
    const write = vi.fn();
    vi.stubGlobal("navigator", { clipboard: { writeText: write } });
    await mount(["g"], ["gain"]);
    await act(async () => items()[2]!.click());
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
