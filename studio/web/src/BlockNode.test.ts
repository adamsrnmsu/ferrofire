import { ReactFlowProvider, type NodeProps } from "@xyflow/react";
import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { BlockNode } from "./BlockNode";
import { OpenContext } from "./BlockMenu";
import type { BlockNode as BlockNodeT } from "./graph";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const h = vi.hoisted(() => ({ run: undefined as unknown, paint: undefined as unknown, measure: vi.fn() }));
vi.mock("@xyflow/react", async (orig) => ({ ...(await orig<typeof import("@xyflow/react")>()), useUpdateNodeInternals: () => h.measure }));
vi.mock("./store", async (orig) => ({ ...(await orig<typeof import("./store")>()), useStore: () => ({ state: { registry: [], run: h.run, paint: h.paint, open: undefined } }) }));

let root: ReturnType<typeof createRoot> | undefined;
let host: HTMLElement;
afterEach(async () => {
  await act(async () => root?.unmount());
  root = undefined;
  h.run = undefined;
  h.paint = undefined;
});

// the node needs React Flow's provider, which only the canvas supplies, so a unit test supplies its own
async function draw(type: string, open: (id: string) => void, ports: unknown[] = []) {
  if (!root) root = createRoot((host = document.createElement("div")));
  const props = { id: "plc1", data: { type, ports, messages: [], badPorts: [] }, selected: false } as unknown as NodeProps<BlockNodeT>;
  await act(async () => root!.render(createElement(ReactFlowProvider, null, createElement(OpenContext.Provider, { value: open }, createElement(BlockNode, props)))));
  return host;
}

describe("BlockNode open button", () => {
  it("a feeder has an Open button that opens its own inside", async () => {
    const open = vi.fn();
    const b = (await draw("feeder", open)).querySelector<HTMLButtonElement>('button[aria-label="Look inside plc1"]')!;
    expect(b.textContent).toBe("Open");
    await act(async () => b.click());
    expect(open).toHaveBeenCalledExactlyOnceWith("plc1");
  });
});

describe("BlockNode ladder button", () => {
  it("a plc node has a ladder button that opens its own ladder", async () => {
    const open = vi.fn();
    const host = await draw("plc", open);
    const b = host.querySelector<HTMLButtonElement>('button[aria-label="Edit ladder plc1"]')!;
    await act(async () => b.click());
    expect(open).toHaveBeenCalledExactlyOnceWith("plc1");
  });

  it("another block has no ladder button", async () => {
    const host = await draw("gain", vi.fn());
    expect(host.querySelector("button")).toBeNull();
  });
});

describe("what a write did, on the canvas", () => {
  const after = async (cause: string[], effect: string[], type = "gain") => {
    h.run = { values: {}, ports: {}, ripple: { tags: ["x.close"], cause, effect } };
    const n = (await draw(type, vi.fn())).querySelector(".node")!;
    return [n.classList.contains("switched"), n.classList.contains("changed"), n.querySelector(".hitword")?.textContent];
  };
  it("marks the switched block and a block that changed because of it, each with its word", async () => {
    expect(await after(["plc1"], ["b"])).toEqual([true, false, "switched"]);
    expect(await after(["a"], ["plc1"])).toEqual([false, true, "changed"]);
    expect(await after(["a"], ["b"])).toEqual([false, false, undefined]);
  });
  it("has no mark without a write", async () => {
    h.run = { values: {}, ports: {} };
    expect((await draw("gain", vi.fn())).querySelector(".hitword")).toBeNull();
  });
});

it("a block is measured again when it gains a port, and not when it is drawn first: on a large diagram that froze the page for seconds", async () => {
  h.measure.mockClear();
  const port = (name: string) => ({ name, dir: "In", kind: "Signal", optional: false });
  await draw("sum", vi.fn(), [port("in1")]);
  await draw("sum", vi.fn(), [port("in1")]);
  expect(h.measure).not.toHaveBeenCalled();
  await draw("sum", vi.fn(), [port("in1"), port("in2")]);
  expect(h.measure).toHaveBeenCalledExactlyOnceWith("plc1");
});

describe("a result on the block", () => {
  it("has the colour of its step, the value in words, and a ring with a word when it is bad", async () => {
    h.paint = { scales: [], blocks: { plc1: { hue: "warm", step: 4, text: "153 %", mark: "over its rating" } } };
    const n = (await draw("line", vi.fn())).querySelector(".node")!;
    expect(["paint", "warm4", "alert"].every((c) => n.classList.contains(c))).toBe(true);
    expect([n.querySelector(".spot")!.textContent, n.querySelector(".spotmark")!.textContent]).toEqual(["153 %", "over its rating"]);
  });
  it("a block with no value in the result has none of it", async () => {
    h.paint = { scales: [], blocks: { other: { text: "1" } } };
    const n = (await draw("line", vi.fn())).querySelector(".node")!;
    expect(n.classList.contains("paint")).toBe(false);
    expect(n.querySelector(".spot")).toBeNull();
  });
});
