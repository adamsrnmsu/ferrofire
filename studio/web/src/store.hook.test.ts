import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiError, type Diagram } from "./api";
import { useRange } from "./rangeStore";
import { useStore, StoreProvider } from "./store";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const h = vi.hoisted(() => ({ api: vi.fn(), conn: [] as unknown[] }));
vi.mock("./api", async (orig) => ({ ...(await orig<typeof import("./api")>()), api: h.api }));
vi.mock("./events", () => ({
  connect: (...a: unknown[]) => ((h.conn = a), () => {}),
}));

const NAME = "lesson-x";
let server: { rev: number; diagram: Diagram };
let putStatus: number;
let store: ReturnType<typeof useStore>;
let root: ReturnType<typeof createRoot>;
const Probe = () => ((store = useStore()), null);
const ids = (ds: Diagram[]) => ds.map((d) => d.blocks.length);

beforeEach(async () => {
  vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));
  server = { rev: 1, diagram: { version: 2, dt: 0.1, blocks: [], wires: [] } };
  putStatus = 200;
  h.api.mockReset();
  h.api.mockImplementation(async (m: string, p: string, body?: { ops?: unknown[]; diagram?: Diagram }) => {
    if (p === "/api/blocks" || p === "/api/diagrams") return [];
    if (p.endsWith("/validate")) return { issues: [] };
    if (p === "/api/runs") return [];
    if (m === "POST" && p.endsWith("/ops")) {
      await new Promise((r) => setTimeout(r, 5));
      server = { rev: server.rev + 1, diagram: { ...server.diagram, blocks: [...server.diagram.blocks, { id: `b${server.rev}`, type: "gain" }] } };
      return { rev: server.rev };
    }
    if (m === "PUT") {
      if (putStatus === 409) throw new ApiError(409, "conflict");
      server = { rev: server.rev + 1, diagram: body!.diagram! };
      return { rev: server.rev };
    }
    return { kind: "diagram", diagram: server.diagram, rev: server.rev, ports: {} };
  });
  root = createRoot(document.createElement("div"));
  await act(async () => root.render(createElement(StoreProvider, null, createElement(Probe))));
  await act(() => store.open(NAME));
});
afterEach(async () => {
  await act(() => root.unmount());
  vi.unstubAllGlobals();
});

describe("lesson undo in the store", () => {
  it("two_queued_edits_snapshot_each_diagram_before_its_own_edit", async () => {
    // outside act, so React renders between the macrotasks as it does in a browser
    (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = false;
    try {
      await Promise.all([store.edit([{ op: "add_block", id: "g", type: "gain" }]), store.edit([{ op: "add_block", id: "g", type: "gain" }])]);
      await vi.waitFor(() => expect(store.state.open!.rev).toBe(3));
    } finally {
      (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
    }
    expect(ids(store.state.undoStack.stack)).toEqual([0, 1]);
    expect(store.state.open!.diagram.blocks).toHaveLength(2);
  });

  it("a_stale_undo_keeps_the_stack_and_raises_a_toast", async () => {
    await act(() => store.edit([{ op: "add_block", id: "g", type: "gain" }]));
    const before = store.state.undoStack.stack;
    putStatus = 409;
    await act(() => store.step("undo"));
    expect(store.state.undoStack.stack).toEqual(before);
    expect(store.state.toasts.map((t) => t.text)).toEqual(["Can't undo: the diagram changed elsewhere since"]);
  });

  it("undo_pops_one_snapshot_and_restores_it", async () => {
    await act(() => store.edit([{ op: "add_block", id: "g", type: "gain" }]));
    await act(() => store.step("undo"));
    expect(store.state.undoStack.stack).toHaveLength(0);
    expect(store.state.open!.diagram.blocks).toHaveLength(0);
  });
});

describe("undo and redo of any diagram", () => {
  const add = () => act(() => store.edit([{ op: "add_block", id: "g", type: "gain" }]));
  const shown = () => store.state.open!.diagram.blocks.length;
  beforeEach(() => act(() => store.open("plant")));

  it("steps back and forward, one edit at a time", async () => {
    await add();
    await add();
    await act(() => store.step("undo"));
    expect(shown()).toBe(1);
    await act(() => store.step("undo"));
    expect(shown()).toBe(0);
    await act(() => store.step("undo")); // nothing left
    expect(store.state.open!.rev).toBe(5);
    await act(() => store.step("redo"));
    await act(() => store.step("redo"));
    expect(shown()).toBe(2);
    expect(store.state.undoStack.redo).toHaveLength(0);
  });

  it("leaves an edit from elsewhere alone", async () => {
    await add();
    server = { rev: 3, diagram: { ...server.diagram, blocks: [...server.diagram.blocks, { id: "agent", type: "gain" }] } };
    await act(() => store.open("plant"));
    await act(() => store.step("undo"));
    expect(server.rev).toBe(3);
    expect(shown()).toBe(2);
  });
});

describe("the event stream and the range view", () => {
  it("a dropped stream marks the range view stale", async () => {
    let r: ReturnType<typeof useRange>;
    const Q = () => ((r = useRange()), null);
    h.api.mockResolvedValue(null); // no range: the load ends at once
    await act(async () => root.render(createElement(Q)));
    expect(r!.state.stale).toBe(false);
    await act(async () => (h.conn[2] as () => void)());
    expect(r!.state.stale).toBe(true);
  });
});
