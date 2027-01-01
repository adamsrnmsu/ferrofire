// The inside of a feeder block: what the server says is in the file, where each part goes in the picture, and what the
// tags of a run say about it. The drawing is in FeederView.tsx.

export type PartKind = "line" | "switch" | "transformer" | "regulator" | "reactor" | "capacitor" | "load";
/** Its tags are `bus_<name>.voltage_mag_p1` and on, one per entry of `phases`. `kv` is line to neutral. */
export interface Bus { name: string; kv: number; phases: number[] }
/** An element between two buses (indices). `device` is the first part of its tags; `winding` is the one with a regulator's tap. */
export interface Link { kind: PartKind; device: string; from: number; to: number; phases: number[]; on: boolean; winding: number | null }
/** A load or a capacitor on a bus, with the power the file gives it. */
export interface Hung { kind: PartKind; device: string; bus: number; kw: number; kvar: number; on: boolean }
/** The reply of `GET /api/diagrams/{name}/feeder`. */
export interface Feeder { name: string; vmin: number; vmax: number; source: number | null; buses: Bus[]; links: Link[]; hung: Hung[] }
export type Values = Record<string, number> | undefined;

/** The most buses one picture has. A bigger feeder is shown in parts: the buses nearest the one that is looked for. */
export const MOST = 300;

/** The buses as a tree from the source. A switch that the file has open does not decide where a bus is. */
export interface Tree { parent: number[]; kids: number[][]; order: number[]; size: number[] }
export function tree(f: Feeder): Tree {
  const n = f.buses.length;
  const next: number[][] = f.buses.map(() => []);
  for (const l of f.links) if (l.on) (next[l.from]!.push(l.to), next[l.to]!.push(l.from));
  const parent = new Array<number>(n).fill(-1);
  const kids: number[][] = f.buses.map(() => []);
  const seen = new Set<number>();
  // the source first, then what it does not reach
  for (const root of [f.source ?? 0, ...f.buses.keys()]) {
    if (seen.has(root) || root >= n) continue;
    const line = [root];
    seen.add(root);
    for (const at of line)
      for (const to of next[at]!)
        if (!seen.has(to)) {
          seen.add(to);
          parent[to] = at;
          kids[at]!.push(to);
          line.push(to);
        }
  }
  const order = [...seen];
  const size = new Array<number>(n).fill(1);
  for (const at of [...order].reverse()) if (parent[at]! >= 0) size[parent[at]!]! += size[at]!;
  return { parent, kids, order, size };
}

/** The buses to draw: all of a small feeder, else the `most` nearest `focus`. */
export function near(t: Tree, focus: number, most = MOST): Set<number> {
  if (t.order.length <= most) return new Set(t.order);
  const out = new Set([focus]);
  for (const at of out) {
    for (const to of [t.parent[at]!, ...t.kids[at]!]) {
      if (out.size >= most) return out;
      if (to >= 0) out.add(to);
    }
  }
  return out;
}

/** Where a bus goes, in columns from the source and rows from the top. */
export interface Place { col: number; row: number }
/** The feeder goes on at bus `at`, toward bus `to`: `count` buses are not drawn. `up` is toward the source. */
export interface Cut extends Place { at: number; to: number; count: number; up: boolean }

/** A tidy tree from left to right: the biggest branch goes straight on, the others go below it, and no line crosses another. */
export function places(t: Tree, shown: Set<number>): { at: Map<number, Place>; cuts: Cut[] } {
  const order = t.order.filter((b) => shown.has(b));
  const n = t.parent.length;
  // what goes on out of the picture is one more leaf of its bus, with a number past the buses
  const kids = new Map(order.map((b) => [b, [...t.kids[b]!.filter((k) => shown.has(k)), ...(t.kids[b]!.some((k) => !shown.has(k)) ? [n + b] : [])]]));
  const weight = new Map<number, number>();
  // per bus, the highest and the lowest row at each column to the right of it, from its own row
  const shape = new Map<number, { high: number[]; low: number[] }>();
  const below = new Map<number, number>();
  for (const b of [...order].reverse()) {
    const w = (k: number) => weight.get(k) ?? 0;
    const [main, ...rest] = [...kids.get(b)!].sort((x, y) => w(y) - w(x));
    weight.set(b, 1 + kids.get(b)!.reduce((s, k) => s + w(k), 0));
    const mine = { high: [0], low: [0] };
    for (const k of main === undefined ? [] : [main, ...rest.reverse()]) {
      const s = shape.get(k) ?? { high: [0], low: [0] };
      const d = Math.max(0, ...s.high.map((h, j) => (mine.low[j + 1] === undefined ? 0 : mine.low[j + 1]! - h + 1)));
      below.set(k, d);
      s.low.forEach((l, j) => {
        mine.low[j + 1] = Math.max(mine.low[j + 1] ?? -Infinity, l + d);
        mine.high[j + 1] = Math.min(mine.high[j + 1] ?? Infinity, s.high[j]! + d);
      });
      // the line down to the last branch takes the column of the bus itself
      mine.low[0] = Math.max(mine.low[0]!, d);
    }
    shape.set(b, mine);
  }
  const at = new Map<number, Place>();
  const cuts: Cut[] = [];
  let top = 0;
  for (const b of order) {
    const up = t.parent[b]!;
    if (!at.has(b)) {
      // the first bus of the picture, or of a part that nothing joins to the source
      at.set(b, { col: 0, row: top });
      top += Math.max(...shape.get(b)!.low) + 1;
      if (up >= 0) cuts.push({ at: b, to: up, count: t.order.length - t.size[b]!, up: true, col: -1, row: at.get(b)!.row });
    }
    const { col, row } = at.get(b)!;
    for (const k of kids.get(b)!) {
      const p = { col: col + 1, row: row + below.get(k)! };
      if (k < n) at.set(k, p);
      else {
        const gone = t.kids[b]!.filter((x) => !shown.has(x)).sort((x, y) => t.size[y]! - t.size[x]!);
        cuts.push({ at: b, to: gone[0]!, count: gone.reduce((s, x) => s + t.size[x]!, 0), up: false, ...p });
      }
    }
  }
  return { at, cuts };
}

/** The links that are drawn as one: the same kind between the same two buses (a regulator per phase). */
export function grouped(f: Feeder, shown: Set<number>): Link[][] {
  const by = new Map<string, Link[]>();
  for (const l of f.links) {
    if (!shown.has(l.from) || !shown.has(l.to)) continue;
    const key = `${Math.min(l.from, l.to)}-${Math.max(l.from, l.to)} ${l.kind}`;
    by.set(key, [...(by.get(key) ?? []), l]);
  }
  return [...by.values()];
}

/** The voltage of each phase of a bus, per unit, in the order of its `phases`. Empty without a run. */
export const volts = (b: Bus, v: Values): number[] =>
  v ? b.phases.slice(0, 3).flatMap((_, k) => v[`bus_${b.name}.voltage_mag_p${k + 1}`] ?? []) : [];

/** What a bus shows: the voltage of the phase that is furthest from the middle of the limits, its colour and, when it is wrong, the word. */
export interface Level { pu: number; tone: string; word?: "low" | "high" | "dark" }
export function level(b: Bus, f: Pick<Feeder, "vmin" | "vmax">, v: Values): Level | undefined {
  const all = volts(b, v);
  if (all.length === 0) return undefined;
  const mid = (f.vmin + f.vmax) / 2;
  const off = (x: number) => (x - mid) / ((f.vmax - f.vmin) / 2);
  const alive = all.filter((x) => x > 0.01);
  if (alive.length === 0) return { pu: 0, tone: "dark", word: "dark" };
  const pu = alive.reduce((a, x) => (Math.abs(off(x)) > Math.abs(off(a)) ? x : a));
  const o = off(pu);
  if (pu < f.vmin) return { pu, tone: "cool4", word: "low" };
  if (pu > f.vmax) return { pu, tone: "warm4", word: "high" };
  return { pu, tone: Math.abs(o) < 0.2 ? "even" : `${o < 0 ? "cool" : "warm"}${Math.abs(o) < 0.6 ? 0 : 1}` };
}

/** Whether a link carries current: a switch can have some of its phases open. */
export function linkState(l: Link, v: Values): "closed" | "open" | "partly open" {
  const main = v?.[`${l.device}.active`];
  if (!(main === undefined ? l.on : main === 1)) return "open";
  const shut = l.phases.map((p) => v?.[`${l.device}.active_p${p}`] !== 0);
  return shut.every(Boolean) ? "closed" : shut.some(Boolean) ? "partly open" : "open";
}

/** The state of the links that are drawn as one. */
export function groupState(ls: Link[], v: Values): ReturnType<typeof linkState> {
  const all = new Set(ls.map((l) => linkState(l, v)));
  return all.size === 1 ? [...all][0]! : "partly open";
}

const LETTER = ["A", "B", "C"];
export const phaseNames = (p: number[]) => p.map((n) => LETTER[n - 1] ?? "N");
/** `branch_671692` without its class: the name in the file. */
export const partName = (device: string) => device.replace(/^[^_]*_/, "");

/** The current of each phase of a link, in amperes. */
export function amps(l: Link, v: Values): number[] {
  const field = l.kind === "line" || l.kind === "switch" ? "current_mag_src" : "current_mag_wdg1";
  return v ? l.phases.flatMap((p) => v[`${l.device}.${field}_p${p}`] ?? []) : [];
}
/** The tap of a regulator, per unit. */
export const tap = (l: Link, v: Values): number | undefined => (l.winding === null ? undefined : v?.[`${l.device}.tap_setting_wdg${l.winding}`]);
/** The power of a load (kW) or a capacitor (kvar): of the run, or of the file without one. */
export function power(h: Hung, v: Values): number {
  const field = h.kind === "load" ? "real_power" : "reactive_power";
  const all = ["p1", "p2", "p3", "pn"].flatMap((p) => v?.[`${h.device}.${field}_${p}`] ?? []);
  return Math.abs(all.length ? all.reduce((a, x) => a + x, 0) : h.kind === "load" ? h.kw : h.kvar);
}

/** The bus that a search means: the name itself, else the first that starts with it, else the first that has it in it. */
export function findBus(f: Feeder, text: string): number | undefined {
  const q = text.trim().toLowerCase();
  if (!q) return undefined;
  const names = f.buses.map((b) => b.name.toLowerCase());
  for (const ok of [(n: string) => n === q, (n: string) => n.startsWith(q), (n: string) => n.includes(q)]) {
    const i = names.findIndex(ok);
    if (i >= 0) return i;
  }
  return undefined;
}

const PLURAL: Record<string, string> = { bus: "buses", switch: "switches" };
/** `16 buses, 11 lines, 1 switch, …`: what is in the file, most of it first. */
export function counts(f: Feeder): string {
  const n = new Map<string, number>();
  for (const p of [...f.links, ...f.hung]) n.set(p.kind, (n.get(p.kind) ?? 0) + 1);
  const say = ([k, c]: [string, number]) => `${c.toLocaleString("en-US")} ${c === 1 ? k : (PLURAL[k] ?? `${k}s`)}`;
  return [["bus", f.buses.length] as [string, number], ...[...n].sort((a, b) => b[1] - a[1])].map(say).join(", ");
}
