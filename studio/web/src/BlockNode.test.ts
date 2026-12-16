import { ReactFlowProvider, type NodeProps } from "@xyflow/react";
import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { BlockNode } from "./BlockNode";
import { LadderContext } from "./BlockMenu";
import type { BlockNode as BlockNodeT } from "./graph";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

vi.mock("./store", () => ({ useStore: () => ({ state: { registry: [], run: undefined, open: undefined } }) }));

let root: ReturnType<typeof createRoot> | undefined;
afterEach(async () => {
  await act(async () => root?.unmount());
  root = undefined;
});

// the node needs React Flow's provider, which only the canvas supplies, so a unit test supplies its own
async function draw(type: string, open: (id: string) => void) {
  const host = document.createElement("div");
  root = createRoot(host);
  const props = { id: "plc1", data: { type, ports: [], messages: [], badPorts: [] }, selected: false } as unknown as NodeProps<BlockNodeT>;
  await act(async () => root!.render(createElement(ReactFlowProvider, null, createElement(LadderContext.Provider, { value: open }, createElement(BlockNode, props)))));
  return host;
}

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
