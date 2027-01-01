// Subsystems: which blocks are in which box, and what one canvas shows. A box is a label on its blocks; ids, tags and wires
// know nothing of it (src/model/diagram/boxes.rs is the same view for the layouts).
import type { Diagram, PortInfo, Ports, Subsystem, Wire } from "./api";

/** The handle of a box that a wire to a port not on the box yet starts from. */
export const ANY = "+";

export const boxOf = (d: Diagram, id: string | undefined): Subsystem | undefined => d.subsystems?.find((s) => s.id === id);
export const nameOf = (s: Subsystem) => s.title ?? s.id;

/** The boxes around something that is `in` a box, the innermost first. A label that leads nowhere, or round in a circle, is no label. */
export function around(d: Diagram, within: string | undefined): Subsystem[] {
  const out: Subsystem[] = [];
  while (within !== undefined) {
    const s = boxOf(d, within);
    if (!s || out.includes(s)) return [];
    out.push(s);
    within = s.in;
  }
  return out;
}

/** The box whose canvas a block or box is on; undefined for the outer canvas. */
export const homeOf = (d: Diagram, id: string): string | undefined => around(d, (d.blocks.find((b) => b.id === id) ?? boxOf(d, id))?.in)[0]?.id;

/** The ids of the blocks in box `id`, at any depth; none for anything but a box. */
export const insideOf = (d: Diagram, id: string): string[] =>
  boxOf(d, id) ? d.blocks.filter((b) => around(d, b.in).some((s) => s.id === id)).map((b) => b.id) : [];

/** What stands for block `id` on the canvas of `scope`: itself, the box it is in, or nothing when it is not in `scope`. */
export function standIn(d: Diagram, id: string, scope?: string): string | undefined {
  const chain = around(d, d.blocks.find((b) => b.id === id)?.in);
  const n = scope === undefined ? chain.length : chain.findIndex((s) => s.id === scope);
  return n < 0 ? undefined : n === 0 ? id : chain[n - 1]!.id;
}

/** `block.port` -> [block, port]; the port is everything after the first dot. */
export const split = (end: string): [string, string] => {
  const i = end.indexOf(".");
  return i < 0 ? [end, ""] : [end.slice(0, i), end.slice(i + 1)];
};
/** The end a handle of a node means. A handle with a dot is the whole end of a port that is somewhere else: in the box, or outside it. */
export const endOf = (node: string, handle: string): string => (handle.includes(".") ? handle : `${node}.${handle}`);

type Side = "left" | "right";
/** The ports that wires make on the edge of a box: inputs on the left, outputs on the right, and terminals, which a wire leaves on either side. The name of one is the whole end, such as `pump.flow`. */
export type Edging = Record<"left" | "right" | "both", PortInfo[]>;
const SIDE = { In: "left", Out: "right", Terminal: "both" } as const;
export interface View {
  blocks: Diagram["blocks"];
  boxes: (Subsystem & Edging)[];
  /** the ends outside that a wire of this canvas goes to: `at` is the block here that it is wired to */
  outside: { id: string; end: string; side: Side; at: string; port: PortInfo }[];
  wires: { wire: Wire; from: [string, string]; to: [string, string] }[];
}

/** The canvas of box `scope`, or the outer one: its blocks and boxes, and the wires as drawn there. */
export function viewOf(d: Diagram, ports: Ports, scope?: string): View {
  const chains = new Map(d.blocks.map((b) => [b.id, standIn(d, b.id, scope)]));
  const boxes = (d.subsystems ?? []).filter((s) => homeOf(d, s.id) === scope).map((s) => ({ ...s, left: [] as PortInfo[], right: [] as PortInfo[], both: [] as PortInfo[] }));
  const info = (end: string): PortInfo => ({ ...(ports[split(end)[0]]?.find((p) => p.name === split(end)[1]) ?? { dir: "Terminal", kind: "Signal", optional: true }), name: end });
  const outside: View["outside"] = [];
  const wires: View["wires"] = [];
  // `side` is where a port outside goes when the wire has this end there
  const place = (end: string, side: Side, other: string): [string, string] => {
    const [id, port] = split(end);
    const at = chains.get(id);
    if (at === id || (at === undefined && scope === undefined)) return [id, port];
    const box = boxes.find((b) => b.id === at);
    if (box) {
      const at = box[SIDE[info(end).dir]];
      if (!at.some((p) => p.name === end)) at.push(info(end));
      return [box.id, end];
    }
    if (!outside.some((o) => o.end === end)) outside.push({ id: `outside:${end}`, end, side, at: other, port: info(end) });
    return [`outside:${end}`, end];
  };
  for (const wire of d.wires) {
    const [a, b] = [chains.get(split(wire.from)[0]), chains.get(split(wire.to)[0])];
    // not on this canvas: both ends outside, or both in one box
    if (scope !== undefined && a === undefined && b === undefined) continue;
    if (a !== undefined && a === b && boxes.some((x) => x.id === a)) continue;
    wires.push({ wire, from: place(wire.from, "left", b ?? ""), to: place(wire.to, "right", a ?? "") });
  }
  return { blocks: d.blocks.filter((b) => chains.get(b.id) === b.id), boxes, outside, wires };
}

/** What is on the canvas of `scope`, in the order it is drawn. */
export const drawn = (d: Diagram, scope?: string): { id: string; at?: [number, number] }[] => {
  const v = viewOf(d, {}, scope);
  return [...v.blocks, ...v.boxes];
};

/** The ports in box `box` that a wire from `other` can go to: of its kind, not two sources or two readers, and not a reader that has its wire. `other` is the box itself or another one while its port is not known. */
export function freePorts(d: Diagram, ports: Ports, box: string, other: string): { end: string; dir: PortInfo["dir"] }[] {
  const [id, name] = split(other);
  const from = ports[id]?.find((p) => p.name === name);
  const read = new Set(d.wires.map((w) => w.to));
  return insideOf(d, box).flatMap((b) =>
    (ports[b] ?? [])
      .filter((p) => (!from || (p.kind === from.kind && (p.dir === "Terminal" || p.dir !== from.dir))) && !(p.dir === "In" && read.has(`${b}.${p.name}`)))
      .map((p) => ({ end: `${b}.${p.name}`, dir: p.dir })),
  );
}

/** An id for a box that people call `title`: its words, or `subsystem`, with a number when it is taken. */
export function boxId(d: Diagram, title: string): string {
  const used = new Set([...d.blocks, ...(d.subsystems ?? [])].map((b) => b.id));
  const words = title.toLowerCase().replace(/[^a-z0-9]+/g, "_").replace(/^[^a-z]+|_+$/g, "");
  if (words && !used.has(words)) return words;
  const base = words || "subsystem";
  let n = 1;
  while (used.has(`${base}_${n}`)) n++;
  return `${base}_${n}`;
}
