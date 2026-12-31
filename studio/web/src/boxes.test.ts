import { describe, expect, it } from "vitest";
import type { Diagram, Issue, PortInfo, Ports, RunEvent } from "./api";
import { copyClip, duplicateOps, pasteOps } from "./BlockMenu";
import { around, boxId, freePorts, homeOf, insideOf, standIn, viewOf } from "./boxes";
import { addOp, boxSize, canConnect, connectOp, disconnectOp, groupOps, nextId, toFlow, undoOps, ungroupOps } from "./graph";
import { boxBadge } from "./live";
import { initial, rippleOf, type State } from "./store";

const sig = (name: string, dir: PortInfo["dir"]): PortInfo => ({ name, dir, kind: "Signal", optional: false });
const water: PortInfo = { name: "w", dir: "Terminal", kind: "Fluid", optional: false };
const ports: Ports = {
  speed: [sig("out", "Out")],
  k: [sig("in", "In"), sig("out", "Out")],
  sum: [sig("in1", "In"), sig("in2", "In"), sig("out", "Out")],
  out: [sig("in", "In")],
  tank: [water],
};
/** `k` and `sum` in Pump house, which is in outer with `speed`; `out` and `tank` in no box. */
const d: Diagram = {
  version: 2,
  dt: 0.1,
  subsystems: [
    { id: "inner", title: "Pump house", in: "outer", at: [200, 20] },
    { id: "outer", at: [50, 60] },
  ],
  blocks: [
    { id: "speed", type: "constant", at: [0, 0], in: "outer" },
    { id: "k", type: "gain", at: [0, 20], in: "inner" },
    { id: "sum", type: "sum", at: [200, 0], in: "inner" },
    { id: "out", type: "output", at: [600, 20] },
    { id: "tank", type: "tank" },
  ],
  wires: [
    { from: "speed.out", to: "k.in" },
    { from: "k.out", to: "sum.in1" },
    { from: "sum.out", to: "out.in" },
  ],
};
const flow = (scope?: string, issues: Issue[] = []) => toFlow(d, ports, issues, undefined, [], {}, scope);
const ids = (scope?: string) => flow(scope).nodes.map((n) => n.id);

describe("what is in which box", () => {
  it("finds the home, the inside at any depth, and what stands for a block", () => {
    expect([homeOf(d, "k"), homeOf(d, "inner"), homeOf(d, "outer"), homeOf(d, "out")]).toEqual(["inner", "outer", undefined, undefined]);
    expect(insideOf(d, "outer")).toEqual(["speed", "k", "sum"]);
    expect(insideOf(d, "k")).toEqual([]);
    expect(["k", "speed", "out"].map((id) => standIn(d, id))).toEqual(["outer", "outer", "out"]);
    expect(["k", "speed", "out"].map((id) => standIn(d, id, "outer"))).toEqual(["inner", "speed", undefined]);
  });
  it("a label that leads nowhere or in a circle is no label, so the block is still on a canvas", () => {
    const bad: Diagram = { ...d, subsystems: [{ id: "a", in: "b" }, { id: "b", in: "a" }], blocks: [{ id: "x", type: "gain", in: "a" }, { id: "y", type: "gain", in: "zz" }], wires: [] };
    expect(around(bad, "a")).toEqual([]);
    expect(viewOf(bad, {}).blocks.map((b) => b.id)).toEqual(["x", "y"]);
    expect(viewOf(bad, {}).boxes.map((b) => b.id)).toEqual(["a", "b"]);
  });
});

describe("one canvas", () => {
  it("the outer canvas has the box, with a port for each wire over its edge", () => {
    expect(ids()).toEqual(["out", "tank", "outer"]);
    const f = flow();
    expect(f.edges.map((e) => [e.source, e.sourceHandle, e.target, e.targetHandle])).toEqual([["outer", "sum.out", "out", "in"]]);
    const box = f.nodes[2]!.data.box!;
    expect([box.title, box.count, box.left.length, box.right.map((p) => p.name)]).toEqual(["outer", 3, 0, ["sum.out"]]);
    expect(boxSize(box)).toEqual([200, 80]);
  });
  it("a terminal of a box has its own row, and a wire leaves by the side that the other end is on", () => {
    const wet = (x: number): Diagram => ({ ...d, subsystems: [{ id: "b", at: [300, 0] }], blocks: [{ id: "tank", type: "tank", in: "b" }, { id: "v", type: "valve", at: [x, 0] }], wires: [{ from: "v.a", to: "tank.w" }] });
    const p = { ...ports, v: [{ ...water, name: "a" }] };
    const [near, far] = [toFlow(wet(0), p, []), toFlow(wet(900), p, [])];
    expect([near.edges[0]!.targetHandle, far.edges[0]!.targetHandle]).toEqual(["tank.w", "tank.w#b"]);
    expect(boxSize(near.nodes[1]!.data.box!)).toEqual([200, 80]);
    expect(disconnectOp(far.edges[0]!)).toEqual({ op: "disconnect", from: "v.a", to: "tank.w" });
  });
  it("inside a box, a wire that leaves ends at the name of the port outside", () => {
    expect(ids("outer")).toEqual(["speed", "inner", "outside:out.in"]);
    expect(ids("inner")).toEqual(["k", "sum", "outside:speed.out", "outside:out.in"]);
    const [left, right] = flow("inner").nodes.slice(2);
    expect([left!.data.side, right!.data.side]).toEqual(["left", "right"]);
    expect(left!.position.x).toBeLessThan(0);
    expect(right!.position.x).toBeGreaterThan(360);
    expect(left!.draggable || left!.selectable || left!.deletable).toBe(false);
  });
  it("two outside ports on one side do not cover each other", () => {
    const two: Diagram = { ...d, blocks: [...d.blocks, { id: "s2", type: "constant" }], wires: [...d.wires, { from: "s2.out", to: "k.in2" }] };
    const [a, b] = toFlow(two, ports, [], undefined, [], {}, "inner").nodes.filter((n) => n.data.side === "left").map((n) => n.position.y);
    expect(Math.abs(a! - b!)).toBeGreaterThanOrEqual(28);
  });
  it("a diagram with no box is drawn as it was", () => {
    const plain: Diagram = { ...d, subsystems: undefined, blocks: d.blocks.map(({ in: _, ...b }) => b) };
    const f = toFlow(plain, ports, []);
    expect(f.nodes.map((n) => [n.id, n.type])).toEqual(["speed", "k", "sum", "out", "tank"].map((id) => [id, "block"]));
    expect(f.edges).toHaveLength(3);
  });
  it("an issue inside a box shows on the box and names the block", () => {
    const f = flow(undefined, [{ block: "sum", port: "out", message: "bad" }]);
    expect(f.nodes[2]!.data.messages).toEqual(["sum: bad"]);
    expect(f.nodes[2]!.data.badPorts).toEqual(["sum.out"]);
  });
});

describe("wires and boxes", () => {
  it("an edit of a drawn wire names the real ends", () => {
    expect(disconnectOp(flow().edges[0]!)).toEqual({ op: "disconnect", from: "sum.out", to: "out.in" });
    expect(disconnectOp(flow("inner").edges[0]!)).toEqual({ op: "disconnect", from: "speed.out", to: "k.in" });
    const c = { source: "out", sourceHandle: "in", target: "outer", targetHandle: "sum.out" };
    expect(connectOp(c, ports)).toEqual({ op: "connect", from: "sum.out", to: "out.in" });
    expect(canConnect({ ...c, source: "tank", sourceHandle: "w" }, ports)).toBe(false);
  });
  it("offers the ports that fit: the kind, the direction, and an input that is free", () => {
    const names = (other: string) => freePorts(d, ports, "outer", other).map((p) => p.end);
    expect(names("out.in")).toEqual(["speed.out", "k.out", "sum.out"]);
    expect(names("speed.out")).toEqual(["sum.in2"]);
    expect(names("tank.w")).toEqual([]);
    // the other end is a box too: everything free
    expect(names("inner")).toEqual(["speed.out", "k.out", "sum.in2", "sum.out"]);
  });
});

describe("the edits", () => {
  it("makes an id from the name", () => {
    expect(["Pump house", "42 Pumps!", "", "outer", "K"].map((t) => boxId(d, t))).toEqual(["pump_house", "pumps", "subsystem_1", "outer_1", "k_1"]);
    expect(nextId({ ...d, subsystems: [{ id: "gain_1" }] }, "gain")).toBe("gain_2");
    expect(addOp(d, "gain", [1, 2], "inner")).toEqual({ op: "add_block", id: "gain_1", type: "gain", at: [1, 2], in: "inner" });
  });
  it("gives a block with no position the one it is drawn at, before the canvas changes", () => {
    expect(groupOps(d, ["out", "tank"], "ends", " Ends ")).toEqual([
      { op: "move", id: "tank", at: [200, 0] },
      { op: "make_subsystem", id: "ends", title: "Ends", ids: ["out", "tank"] },
    ]);
    expect(ungroupOps(d, "inner", "outer")).toEqual([{ op: "dissolve_subsystem", id: "inner" }]);
    expect(undoOps(d, [{ id: "outer", from: null, to: [0, 0] }])).toEqual([{ op: "move", id: "outer", at: [400, 0] }]);
  });
  it("copies a box with all that is in it, under fresh ids", () => {
    const clip = copyClip(d, ["inner"], () => [200, 20]);
    expect(clip.wires).toEqual([{ from: "k.out", to: "sum.in1" }]);
    expect(pasteOps(clip, d, [0, 300])).toEqual([
      { op: "make_subsystem", id: "inner1", title: "Pump house 2", ids: [], at: [0, 300] },
      { op: "add_block", id: "k1", type: "gain", in: "inner1", at: [0, 20] },
      { op: "add_block", id: "sum1", type: "sum", in: "inner1", at: [200, 0] },
      { op: "connect", from: "k1.out", to: "sum1.in1" },
    ]);
    // a box in a box comes after the one it is in, and a paste inside a box goes in there
    const made = pasteOps(copyClip(d, ["outer"], () => [0, 0]), d, [10, 10], "inner").filter((o) => o.op === "make_subsystem");
    expect(made.map((o) => [o.id, o.in, o.title])).toEqual([["outer1", "inner", undefined], ["inner1", "outer1", "Pump house 2"]]);
  });
  it("a duplicate stays in the box it is made in", () => {
    expect(duplicateOps(d.blocks, ["k"], () => [0, 20], 10, {}, d, undefined, undefined, "inner")).toEqual([{ op: "add_block", id: "k1", type: "gain", in: "inner", at: [10, 30] }]);
  });
});

describe("a box in a run", () => {
  const plant: Diagram = { ...d, blocks: [{ id: "br1", type: "breaker", in: "inner" }, { id: "p1", type: "pump", in: "outer" }, { id: "plc", type: "plc", in: "outer" }], wires: [] };
  const tags = [{ tag: "p1.fault", kind: "analog" as const, writable: true, min: 0, max: 1, refused: null, modes: ["ok", "stuck"] }];
  const badge = (values: Record<string, number>, closed = 1, id = "outer") => boxBadge(plant, tags, { values, ports: { "br1.closed": closed } }, id);
  it("shows the worst state inside: a fault, then an open breaker, then a forced value", () => {
    expect(badge({ "p1.fault": 0 })).toBeUndefined();
    const forced = { "plc.force.run": 1, "plc.forceval.run": 0 };
    expect(badge(forced)).toBe("plc.run forced");
    expect(badge(forced, 0)).toBe("br1 open (and 1 more)");
    expect(badge({ ...forced, "p1.fault": 1 }, 0)).toBe("p1: stuck (and 2 more)");
    expect(badge({ "p1.fault": 1 }, 1, "inner")).toBeUndefined();
  });
  it("is marked when a block inside was switched or changed", () => {
    const s = { ...initial, open: { name: "a", rev: 1, diagram: d, ports, issues: [] }, run: { ripple: { tags: [], cause: ["k"], effect: ["speed", "out"] } } as unknown as RunEvent } as State;
    expect(["inner", "outer", "speed", "out", "tank"].map((id) => rippleOf(s, id))).toEqual(["switched", "switched", "changed", "changed", undefined]);
  });
});
