import { describe, expect, it } from "vitest";
import type { BlockType, Diagram, PortInfo, Ports } from "./api";
import { canConnect, connectOp, fitFirst, fits, groupColor, nextId, paramOp, removeOps, size, toFlow, undoOps, withBars } from "./graph";

const d: Diagram = {
  version: 2,
  dt: 0.1,
  blocks: [
    { id: "a", type: "constant", at: [10, 20] },
    { id: "b", type: "gain" },
    { id: "bus", type: "bus" },
  ],
  wires: [
    { from: "a.out", to: "b.in" },
    { from: "bus.t", to: "gen.t" },
  ],
};
const ports: Ports = {
  a: [{ name: "out", dir: "Out", kind: "Signal", optional: false }],
  b: [{ name: "in", dir: "In", kind: "Signal", optional: false }],
  bus: [{ name: "t", dir: "Terminal", kind: "Electrical", optional: false }],
  gen: [{ name: "t", dir: "Terminal", kind: "Electrical", optional: false }],
};

const fluid = (name: string) => ({ name, dir: "Terminal" as const, kind: "Fluid" as const, optional: false });
const wet: Ports = { tank: [fluid("w")], valve: [fluid("a")], ...ports };

describe("canConnect", () => {
  const c = (a: string, pa: string, b: string, pb: string) => ({ source: a, sourceHandle: pa, target: b, targetHandle: pb });
  it("joins like kinds only", () => {
    expect(canConnect(c("tank", "w", "valve", "a"), wet)).toBe(true);
    expect(canConnect(c("a", "out", "b", "in"), wet)).toBe(true);
    expect(canConnect(c("bus", "t", "gen", "t"), wet)).toBe(true);
    expect(canConnect(c("tank", "w", "bus", "t"), wet)).toBe(false);
    expect(canConnect(c("tank", "w", "b", "in"), wet)).toBe(false);
    expect(canConnect(c("a", "out", "valve", "a"), wet)).toBe(false);
  });
  it("lets the server judge a handle it does not know", () => {
    expect(canConnect(c("tank", "w", "ghost", "x"), wet)).toBe(true);
  });
  it("draws fluid wires apart and gives water a stripe", () => {
    const f = toFlow({ ...d, wires: [{ from: "tank.w", to: "valve.a" }] }, wet, []);
    expect(f.edges[0]!.className).toBe("fluid");
    expect(groupColor("water")).toBe("#0284c7");
  });
  it("gives industrial a named stripe colour, not the hashed fallback", () => {
    const others = ["power", "frequency", "ibr", "control", "signal", "water"].map(groupColor);
    expect(groupColor("industrial")).toBe("#a21caf");
    expect(others).not.toContain(groupColor("industrial"));
  });
  it("gives ibr its own stripe colour", () => {
    const others = ["power", "frequency", "control", "signal", "water"].map(groupColor);
    expect(groupColor("ibr")).toBe("#16a34a");
    expect(others).not.toContain(groupColor("ibr"));
  });
});

describe("toFlow with a dangling wire", () => {
  it("draws a bus wired to a block the diagram lacks", () => {
    const reg = [{ name: "bus", group: "electrical", doc: "", ports: [], params: [], shape: "bar" as const }];
    const f = toFlow({ ...d, wires: [{ from: "bus.t", to: "ghost.t" }] }, ports, [], undefined, reg);
    expect(f.edges).toHaveLength(1);
    expect(f.nodes.find((n) => n.id === "bus")!.data.bar).toBe(160);
  });
});

describe("graph", () => {
  it("toFlow makes a node per block and an edge per wire", () => {
    const f = toFlow(d, ports, [], "b");
    expect(f.nodes.map((n) => [n.id, n.position, n.selected])).toEqual([
      ["a", { x: 10, y: 20 }, false],
      ["b", { x: 200, y: 0 }, true], // no stored position: the grid
      ["bus", { x: 400, y: 0 }, false],
    ]);
    expect(f.edges.map((e) => [e.id, e.source, e.sourceHandle, e.target, e.targetHandle, e.type])).toEqual([
      ["a.out->b.in", "a", "out", "b", "in", "default"],
      ["bus.t->gen.t", "bus", "t", "gen", "t", "smoothstep"],
    ]);
  });

  it("variadic ports come from the ports map", () => {
    const sum: Ports = {
      s: [1, 2, 3].map((i) => ({ name: `in${i}`, dir: "In", kind: "Signal", optional: false })),
    };
    const f = toFlow({ ...d, blocks: [{ id: "s", type: "sum" }], wires: [] }, sum, []);
    expect(f.nodes[0]!.data.ports.map((p) => p.name)).toEqual(["in1", "in2", "in3"]);
    expect(toFlow(d, {}, []).nodes[0]!.data.ports).toEqual([]);
  });

  it("issues mark node and handle", () => {
    const f = toFlow(d, ports, [
      { block: "b", port: "in", message: 'input "in" is not wired' },
      { block: "a", port: null, message: "bad" },
      { block: null, port: null, message: "global" },
    ]);
    expect(f.nodes[1]!.data).toMatchObject({ messages: ['input "in" is not wired'], badPorts: ["in"] });
    expect(f.nodes[0]!.data).toMatchObject({ messages: ["bad"], badPorts: [] });
    expect(f.nodes[2]!.data.messages).toEqual([]);
  });

  it("connectOp orients out→in even when drawn backwards", () => {
    const fwd = { source: "a", sourceHandle: "out", target: "b", targetHandle: "in" };
    const back = { source: "b", sourceHandle: "in", target: "a", targetHandle: "out" };
    const want = { op: "connect", from: "a.out", to: "b.in" };
    expect(connectOp(fwd, ports)).toEqual(want);
    expect(connectOp(back, ports)).toEqual(want);
    // a terminal pair stays as drawn
    expect(connectOp({ source: "gen", sourceHandle: "t", target: "bus", targetHandle: "t" }, ports)).toEqual({
      op: "connect",
      from: "gen.t",
      to: "bus.t",
    });
  });

  it("removeOps drops a block's wires with it and disconnects only the others", () => {
    const e = (s: string, t: string) => ({ source: s, sourceHandle: "out", target: t, targetHandle: "in" });
    expect(removeOps([{ id: "a" }], [e("a", "b"), e("c", "d")])).toEqual([
      { op: "remove_block", id: "a" },
      { op: "disconnect", from: "c.out", to: "d.in" },
    ]);
  });

  it("nextId skips used ids", () => {
    expect(nextId(d, "gain")).toBe("gain_1");
    expect(nextId({ ...d, blocks: [{ id: "gain_1", type: "gain" }, { id: "gain_3", type: "gain" }] }, "gain")).toBe("gain_2");
  });

  it("paramOp parses numbers, keeps expressions, empties to null", () => {
    const set = (v: unknown) => ({ op: "set_params", id: "b", params: { k: v } });
    expect(paramOp("b", "k", " 2.5 ")).toEqual(set(2.5));
    expect(paramOp("b", "k", "a + b*2")).toEqual(set("a + b*2"));
    expect(paramOp("b", "k", "Infinity")).toEqual(set("Infinity"));
    expect(paramOp("b", "k", "  ")).toEqual(set(null));
    expect(paramOp("b", "k", "1, 2,3", true)).toEqual(set([1, 2, 3]));
    expect(paramOp("b", "k", "5", true)).toEqual(set([5]));
    expect(paramOp("b", "k", "1, x", true)).toEqual(set("1, x"));
  });
});

const registry = [{ name: "bus", group: "power", doc: "", ports: [], params: [], shape: "bar" as const }];
const wired = (n: number): Diagram => ({
  version: 2,
  dt: 0.1,
  blocks: [{ id: "bus", type: "bus" }, { id: "g", type: "gain" }],
  wires: Array.from({ length: n }, (_, i) => ({ from: "bus.t", to: `x${i}.t` })),
});

describe("arrange drawing", () => {
  it("size_matches_rust", () => {
    expect(size(wired(3), wired(3).blocks[0]!, registry)).toEqual([360, 24]);
    expect(size(wired(0), wired(0).blocks[0]!, registry)).toEqual([160, 24]);
    expect(size(wired(1), wired(1).blocks[0]!, registry)).toEqual([160, 24]);
    expect(size(wired(3), wired(3).blocks[1]!, registry)).toEqual([160, 64]);
    expect(size(wired(3), wired(3).blocks[0]!, [])).toEqual([160, 64]); // no hint, no bar
  });

  it("bar_wire_uses_bottom_handle_when_below", () => {
    const at = (gy: number): Diagram => ({
      ...d,
      blocks: [{ id: "bus", type: "bus", at: [0, 100] }, { id: "gen", type: "generator", at: [0, gy] }],
      wires: [{ from: "bus.t", to: "gen.t" }],
    });
    const below = toFlow(at(300), ports, [], undefined, registry).edges[0]!;
    expect([below.sourceHandle, below.targetHandle]).toEqual(["t#b", "t"]);
    const above = toFlow(at(-100), ports, [], undefined, registry).edges[0]!;
    expect([above.sourceHandle, above.targetHandle]).toEqual(["t", "t"]);
    // the wire the server stores stays `bus.t`
    expect(removeOps([], [below])).toEqual([{ op: "disconnect", from: "bus.t", to: "gen.t" }]);
    // a wire into the bar picks the same way
    const into = toFlow({ ...at(300), wires: [{ from: "gen.t", to: "bus.t" }] }, ports, [], undefined, registry).edges[0]!;
    expect([into.sourceHandle, into.targetHandle]).toEqual(["t", "t#b"]);
    expect(toFlow(at(300), ports, [], undefined, registry).nodes[0]!.data.bar).toBe(160);
  });

  it("a coloured line or generator is shown with the bus it hangs on, and not with its controls", () => {
    const f = toFlow({ ...d, blocks: [...d.blocks, { id: "gen", type: "generator" }], wires: [{ from: "bus.t", to: "gen.t" }, { from: "a.out", to: "gen.p" }] }, ports, [], undefined, registry);
    expect(withBars(["gen"], f.nodes, f.edges)).toEqual(["gen", "bus"]);
    expect(withBars(["a"], f.nodes, f.edges)).toEqual(["a"]);
    expect(withBars([], f.nodes, f.edges)).toEqual([]);
  });

  it("undoOps puts a moved block back, and one that had no position on its drawn spot", () => {
    const dg: Diagram = { ...d, blocks: [{ id: "a", type: "gain", at: [10, 20] }, { id: "b", type: "gain" }], wires: [] };
    expect(
      undoOps(dg, [
        { id: "a", from: [10, 20], to: [0, 0] },
        { id: "b", from: null, to: [40, 40] },
      ]),
    ).toEqual([
      { op: "move", id: "a", at: [10, 20] },
      { op: "move", id: "b", at: [200, 0] },
    ]);
  });
});

it("toFlow_carries_check_marks_into_node_data", () => {
  const f = toFlow(d, ports, [], undefined, [], { a: "ok", b: "fail" });
  expect(f.nodes.map((n) => n.data.mark)).toEqual(["ok", "fail", undefined]);
  expect(toFlow(d, ports, []).nodes.every((n) => !("mark" in n.data))).toBe(true);
});

describe("fits", () => {
  const cand = (ports: PortInfo[]): BlockType => ({ name: "x", group: "g", doc: "", ports, params: [] });
  const sig = { name: "in", dir: "In" as const, kind: "Signal" as const, optional: false };
  const flu = { name: "w", dir: "Terminal" as const, kind: "Fluid" as const, optional: false };
  it("accepts same kind and unknown ports", () => {
    expect(fits({ block: "a" }, wet, cand([sig]))).toBe(true);
    expect(fits({ block: "a" }, wet, cand([flu]))).toBe(false);
    expect(fits({ block: "tank", port: "w" }, wet, cand([flu]))).toBe(true);
    expect(fits({ block: "tank", port: "w" }, wet, cand([sig]))).toBe(false);
    expect(fits({ block: "ghost" }, wet, cand([flu]))).toBe(true);
  });
  it("palette sort puts fitting first and is stable", () => {
    expect(fitFirst([1, 2, 3, 4, 5, 6], (n) => n % 3 === 0)).toEqual([3, 6, 1, 2, 4, 5]);
    expect(fitFirst([1, 2], () => false)).toEqual([1, 2]);
  });
});

describe("toFlow with a disabled block", () => {
  it("marks the block and every wire that touches it", () => {
    const off: Diagram = { ...d, blocks: [{ ...d.blocks[0]!, disabled: true }, ...d.blocks.slice(1)] };
    const f = toFlow(off, ports, []);
    expect(f.nodes.map((n) => n.data.disabled)).toEqual([true, undefined, undefined]);
    expect(f.edges.map((e) => e.className)).toEqual(["sig off", "elec"]);
  });
});
