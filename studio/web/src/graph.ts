// Diagram <-> React Flow, and the op builders. Ports, issues and directions all come from the API; nothing here
// knows what a block is.
import type { Edge, Node } from "@xyflow/react";
import { drawn, endOf, insideOf, nameOf, split, viewOf, type Edging, type View } from "./boxes";
import type { Block, BlockType, Diagram, Issue, Moved, Op, Param, PortInfo, Ports } from "./api";

export interface BlockData extends Record<string, unknown> {
  type: string;
  ports: PortInfo[];
  /** issue messages shown under the block */
  messages: string[];
  /** ports an issue names, drawn red */
  badPorts: string[];
  /** green or red from a lesson check, beside the issue outline */
  mark?: "ok" | "fail";
  /** left out of the compiled model */
  disabled?: boolean;
  /** the width of a bus drawn as a bar; absent for a box */
  bar?: number;
  /** a subsystem: its name, how many blocks it holds, and the ports its wires make on each side */
  box?: Edging & { title: string; count: number };
  /** an end outside the box on show: the edge of the canvas it is on */
  side?: "left" | "right";
}
/** A block, a box that holds blocks, or the name of a port that is outside the box on show. */
export type BlockNode = Node<BlockData, "block" | "box" | "outside">;

/** A block without a stored position goes on a grid, in diagram order. */
export const spot = (i: number): [number, number] => [(i % 6) * 200, Math.floor(i / 6) * 110];

/** Sizes as the layouts assume (src/model/diagram/layout.rs): a box is 160 x 64; a block the registry draws as a bar
 *  is 24 high and `max(160, 120 * wires on its terminal)` wide. */
export function size(d: Diagram, b: Block, registry: BlockType[]): [number, number] {
  if (registry.find((t) => t.name === b.type)?.shape !== "bar") return [160, 64];
  const t = `${b.id}.t`;
  return [Math.max(160, 120 * d.wires.filter((w) => w.from === t || w.to === t).length), 24];
}

/** A bar has two handles for its terminal, and a box for each of its terminals; the lower or right one is named `t#b` and means the same port. */
export const OTHER = "#b";
export const portName = (handle: string | null | undefined): string => (handle ?? "").replace(OTHER, "");

const BOX: [number, number] = [200, 60];
/** A box is 200 wide and has a row for each input and output beside it, then one for each terminal, as src/model/diagram/layout.rs has it. */
export const boxSize = (b: Edging): [number, number] => [BOX[0], BOX[1] + 20 * (Math.max(b.left.length, b.right.length) + b.both.length)];
const OUTSIDE: [number, number] = [160, 28];

/** Where the ends outside go: beside the block they are wired to, on the edge of the canvas, one under the other. */
function outsideSpots(outside: View["outside"], pos: Map<string, [number, number]>, box: Map<string, [number, number]>): [number, number][] {
  const lefts = [...pos].map(([, p]) => p[0]);
  const rights = [...pos].map(([id, p]) => p[0] + box.get(id)![0]);
  const x = { left: Math.min(...lefts) - OUTSIDE[0] - 80, right: Math.max(...rights) + 80 };
  const next = { left: -Infinity, right: -Infinity };
  const order = outside.map((o, i) => ({ o, i, y: pos.get(o.at)?.[1] ?? 0 })).sort((a, b) => a.y - b.y || a.i - b.i);
  const out: [number, number][] = [];
  for (const { o, i, y } of order) {
    const at = Math.max(y + 18, next[o.side]);
    next[o.side] = at + OUTSIDE[1] + 12;
    out[i] = [x[o.side], at];
  }
  return out;
}

/** The canvas of box `scope`, or the outer one. */
export function toFlow(d: Diagram, ports: Ports, issues: Issue[], selected?: string, registry: BlockType[] = [], marks: Record<string, "ok" | "fail"> = {}, scope?: string): { nodes: BlockNode[]; edges: Edge[] } {
  const v = viewOf(d, ports, scope);
  const pos = new Map([...v.blocks, ...v.boxes].map((b, i) => [b.id, b.at ?? spot(i)]));
  const box = new Map([...v.blocks.map((b) => [b.id, size(d, b, registry)] as const), ...v.boxes.map((b) => [b.id, boxSize(b)] as const)]);
  const bar = (id: string) => registry.find((t) => t.name === d.blocks.find((b) => b.id === id)?.type)?.shape === "bar";
  const node = (id: string) => ({ id, position: { x: pos.get(id)![0], y: pos.get(id)![1] }, selected: id === selected });
  const nodes = v.blocks.map((b): BlockNode => {
    const mine = issues.filter((x) => x.block === b.id);
    return {
      ...node(b.id),
      type: "block",
      data: {
        type: b.type,
        ports: ports[b.id] ?? [],
        messages: mine.map((x) => x.message),
        badPorts: mine.flatMap((x) => (x.port ? [x.port] : [])),
        ...(marks[b.id] ? { mark: marks[b.id] } : {}),
        ...(b.disabled ? { disabled: true } : {}),
        ...(bar(b.id) ? { bar: box.get(b.id)![0] } : {}),
      },
    };
  });
  const boxes = v.boxes.map((b): BlockNode => {
    const inside = insideOf(d, b.id);
    const mine = issues.filter((x) => x.block !== null && inside.includes(x.block));
    const marked = inside.flatMap((id) => marks[id] ?? []);
    return {
      ...node(b.id),
      type: "box",
      data: {
        type: "subsystem",
        ports: [...b.left, ...b.right, ...b.both],
        messages: mine.map((x) => `${x.block}: ${x.message}`),
        badPorts: mine.flatMap((x) => (x.port ? [`${x.block}.${x.port}`] : [])),
        ...(marked.length ? { mark: marked.includes("fail") ? "fail" : "ok" } : {}),
        ...(inside.length && inside.every((id) => d.blocks.find((x) => x.id === id)!.disabled) ? { disabled: true } : {}),
        box: { title: nameOf(b), count: inside.length, left: b.left, right: b.right, both: b.both },
      },
    };
  });
  const spots = outsideSpots(v.outside, pos, box);
  const outside = v.outside.map((o, i): BlockNode => {
    pos.set(o.id, spots[i]!);
    box.set(o.id, OUTSIDE);
    return {
      ...node(o.id),
      type: "outside",
      draggable: false,
      selectable: false,
      deletable: false,
      focusable: false,
      data: { type: "outside", ports: [o.port], messages: [], badPorts: [], side: o.side },
    };
  });
  const off = new Set(d.blocks.filter((b) => b.disabled).map((b) => b.id));
  const edges = v.wires.map(({ wire: w, from: [source, sourceHandle], to: [target, targetHandle] }): Edge => {
    const kind = kindOf(ports, w.from) ?? "Signal";
    // a wire to a bar leaves by the bottom handle when the other end sits below the bar
    const lower = (id: string, other: string) => {
      const [, y] = pos.get(id) ?? [0, 0];
      const [, oy] = pos.get(other) ?? [0, 0];
      // a wire to a block the diagram lacks is the server's to judge: size it as a box
      return bar(id) && oy + (box.get(other)?.[1] ?? 64) / 2 > y + box.get(id)![1] / 2;
    };
    // and one to a terminal of a box by the side that the other end is on
    const mid = (id: string) => (pos.get(id)?.[0] ?? 0) + (box.get(id)?.[0] ?? 160) / 2;
    const right = (id: string, other: string, h: string) => mid(other) > mid(id) && !!v.boxes.find((b) => b.id === id)?.both.some((p) => p.name === h);
    const side = (id: string, other: string, h: string) => ((lower(id, other) && h === "t") || right(id, other, h) ? h + OTHER : h);
    return {
      id: `${w.from}->${w.to}`,
      source,
      sourceHandle: side(source, target, sourceHandle),
      target,
      targetHandle: side(target, source, targetHandle),
      type: { Signal: "default", Electrical: "smoothstep", Fluid: "straight" }[kind],
      className: { Signal: "sig", Electrical: "elec", Fluid: "fluid" }[kind] + (off.has(split(w.from)[0]) || off.has(split(w.to)[0]) ? " off" : ""),
    };
  });
  return { nodes: [...nodes, ...boxes, ...outside], edges };
}

/** `ids`, and the buses that they are wired to. */
export function withBars(ids: string[], nodes: BlockNode[], edges: Edge[]): string[] {
  const [mine, bars] = [new Set(ids), new Set(nodes.filter((n) => n.data.bar).map((n) => n.id))];
  const ends = edges.flatMap((e) => (mine.has(e.source) ? [e.target] : mine.has(e.target) ? [e.source] : []));
  return [...new Set([...ids, ...ends.filter((id) => bars.has(id))])];
}

/** `<type>_<n>`, the lowest n >= 1 not used as a block id. */
export function nextId(d: Diagram, type: string): string {
  const used = new Set([...d.blocks, ...(d.subsystems ?? [])].map((b) => b.id));
  let n = 1;
  while (used.has(`${type}_${n}`)) n++;
  return `${type}_${n}`;
}

export const addOp = (d: Diagram, type: string, at: [number, number], scope?: string): Op => ({ op: "add_block", id: nextId(d, type), type, at, ...(scope === undefined ? {} : { in: scope }) });
export const moveOp = (id: string, at: [number, number]): Op => ({ op: "move", id, at });

interface Conn { source: string; sourceHandle: string | null; target: string; targetHandle: string | null }
const portOf = (ports: Ports, end: string) => ports[split(end)[0]]?.find((p) => p.name === split(end)[1]);
const kindOf = (ports: Ports, end: string) => portOf(ports, end)?.kind;
const dirOf = (ports: Ports, end: string) => portOf(ports, end)?.dir;

/** Wires join ports of one kind (read from the API, never from the block type). A handle the ports map does not
 *  know is left to the server to judge. */
export function canConnect(c: Conn, ports: Ports): boolean {
  const a = kindOf(ports, endOf(c.source, portName(c.sourceHandle)));
  const b = kindOf(ports, endOf(c.target, portName(c.targetHandle)));
  return a === undefined || b === undefined || a === b;
}

const CAND = "\0candidate";
/** Could a block of type `cand` be wired to `sel` (a block, or one of its ports)? Same rule as a dragged wire; a block
 *  the ports map does not know is left to the server, so it fits. */
export function fits(sel: { block: string; port?: string }, ports: Ports, cand: BlockType): boolean {
  const mine = (ports[sel.block] ?? []).filter((p) => sel.port === undefined || p.name === sel.port);
  if (mine.length === 0) return true;
  const all = { ...ports, [CAND]: cand.ports };
  return mine.some((m) => cand.ports.some((c) => canConnect({ source: sel.block, sourceHandle: m.name, target: CAND, targetHandle: c.name }, all)));
}

/** The ones for which `fit` holds first; each side keeps its order. */
export const fitFirst = <T,>(xs: T[], fit: (x: T) => boolean): T[] => [...xs.filter(fit), ...xs.filter((x) => !fit(x))];

/** An In or Out handle fixes the direction whichever way it was drawn; a terminal pair stays as drawn. */
export function connectOp(c: Conn, ports: Ports): Op {
  const a = endOf(c.source, portName(c.sourceHandle));
  const b = endOf(c.target, portName(c.targetHandle));
  const back = dirOf(ports, a) === "In" || dirOf(ports, b) === "Out";
  return back ? { op: "connect", from: b, to: a } : { op: "connect", from: a, to: b };
}

type EdgeEnds = Pick<Edge, "source" | "sourceHandle" | "target" | "targetHandle">;
export const disconnectOp = (e: EdgeEnds): Op => ({
  op: "disconnect",
  from: endOf(e.source, portName(e.sourceHandle)),
  to: endOf(e.target, portName(e.targetHandle)),
});

/** The ops that put an arrange's blocks back: a block that had no position goes to the spot the canvas drew for it. */
export function undoOps(d: Diagram, moved: Moved[], scope?: string): Op[] {
  const order = drawn(d, scope);
  return moved.map((m) => moveOp(m.id, m.from ?? spot(Math.max(0, order.findIndex((b) => b.id === m.id)))));
}

/** Give what has no position on the canvas of `scope` the one it is drawn at: a change of what is on the canvas would move it. */
const pinOps = (d: Diagram, scope?: string): Op[] => drawn(d, scope).flatMap((b, i) => (b.at ? [] : [moveOp(b.id, spot(i))]));

/** Put `ids`, all on the canvas of `scope`, in a new box. */
export const groupOps = (d: Diagram, ids: string[], id: string, title: string, scope?: string): Op[] => [
  ...pinOps(d, scope),
  { op: "make_subsystem", id, ...(title.trim() ? { title: title.trim() } : {}), ids },
];

/** Take box `id`, on the canvas of `scope`, away. */
export const ungroupOps = (d: Diagram, id: string, scope?: string): Op[] => [...pinOps(d, scope), ...pinOps(d, id), { op: "dissolve_subsystem", id }];

/** A deleted block takes its wires with it, so only the wires of surviving blocks need their own op. */
export function removeOps(nodes: { id: string }[], edges: EdgeEnds[]): Op[] {
  const gone = new Set(nodes.map((n) => n.id));
  return [
    ...nodes.map((n): Op => ({ op: "remove_block", id: n.id })),
    ...edges.filter((e) => !gone.has(e.source) && !gone.has(e.target)).map(disconnectOp),
  ];
}

/** A finite number stays a number, anything else is kept as text (an expression, a mode name); empty clears. A
 *  list parameter takes comma-separated numbers. */
export function paramOp(id: string, name: string, text: string, list = false): Op {
  const t = text.trim();
  const xs = t.split(",").map((x) => Number(x.trim()));
  const v: Param | null = t === "" ? null : list && xs.every(Number.isFinite) ? xs : Number.isFinite(Number(t)) ? Number(t) : t;
  return { op: "set_params", id, params: { [name]: v } };
}

const GROUPS: Record<string, string> = { power: "#0d9488", frequency: "#d97706", ibr: "#16a34a", control: "#4f46e5", signal: "#64748b", water: "#0284c7", industrial: "#a21caf" };
const SPARE = ["#db2777", "#0284c7", "#65a30d", "#9333ea", "#ea580c"];
/** The stripe colour of a group; a group the editor has not met gets a stable colour from its name. */
export function groupColor(group: string): string {
  const known = GROUPS[group];
  if (known) return known;
  let h = 0;
  for (const c of group) h = (h * 31 + c.charCodeAt(0)) >>> 0;
  return SPARE[h % SPARE.length]!;
}
