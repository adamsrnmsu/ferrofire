// The pure parts of the live run view, and the three calls the view makes.
import { useEffect, useState } from "react";
import { api, ApiError, type Diagram, type HwCheck, type Issue, type RunEvent, type RunHistory, type TagInfo } from "./api";
import { insideOf } from "./boxes";
import { forcedTags } from "./ladder";
import type { Line } from "./PlotChart";

export type Control =
  | { tag: string; kind: "switch" }
  | { tag: string; kind: "mode"; modes: string[] }
  | { tag: string; kind: "number"; min: number | null; max: number | null };

/** The name of the mode a value selects, the nearest index like the engine's `floor(v + 0.5)`; undefined out of range. */
export const modeName = (t: Pick<TagInfo, "modes">, value: number): string | undefined => t.modes?.[Math.floor(value + 0.5)];

/** A writable binary tag gets a switch, a tag with named modes a select, any other analog tag a number input; a read-only tag gets nothing. */
export const controls = (tags: TagInfo[]): Control[] =>
  tags
    .filter((t) => t.writable)
    .map((t): Control =>
      t.kind === "binary" ? { tag: t.tag, kind: "switch" } : t.modes?.length ? { tag: t.tag, kind: "mode", modes: t.modes } : { tag: t.tag, kind: "number", min: t.min, max: t.max },
    );

export const sig = (v: number, digits = 4) => String(Number(v.toPrecision(digits)));

/** At most two `port=value` lines for the block's own `id.*` entries, in port order. */
export function blockLabel(ports: Record<string, number>, id: string, order: string[] = []): string[] {
  const own = `${id}.`;
  // the wire lists ports alphabetically; the block's own order puts its main outputs first
  const rank = (k: string) => (order.includes(k.slice(own.length)) ? order.indexOf(k.slice(own.length)) : order.length);
  return Object.entries(ports)
    .filter(([k]) => k.startsWith(own))
    .sort(([a], [b]) => rank(a) - rank(b))
    .slice(0, 2)
    .map(([k, v]) => `${k.slice(own.length)}=${sig(v)}`);
}

/** A faulted device's badge text: the mode name of `<id>.fault` when it is not the first (healthy) one. */
export function faultBadge(tags: TagInfo[], values: Record<string, number>, id: string): string | undefined {
  const t = tags.find((x) => x.tag === `${id}.fault`);
  const v = values[`${id}.fault`];
  if (!t || v === undefined) return undefined;
  const k = Math.floor(v + 0.5);
  // a non-zero value with no mode name (out of range, NaN) still shows, as the number
  return k === 0 ? undefined : modeName(t, v) ?? `? (${sig(v)})`;
}

/** What is wrong in a box, the worst first: a faulted device, an open breaker, a forced value. */
export function boxBadge(d: Diagram, tags: TagInfo[], run: Pick<RunEvent, "values" | "ports">, id: string): string | undefined {
  const inside = insideOf(d, id);
  const faults = inside.flatMap((b) => faultBadge(tags, run.values, b)?.replace(/^/, `${b}: `) ?? []);
  const open = inside.filter((b) => run.ports[`${b}.closed`] === 0 && d.blocks.find((x) => x.id === b)?.type === "breaker").map((b) => `${b} open`);
  const forced = forcedTags(run.values).filter((t) => inside.includes(t.split(".")[0]!)).map((t) => `${t.replace(".force.", ".")} forced`);
  const all = [...faults, ...open, ...forced];
  return all.length > 1 ? `${all[0]} (and ${all.length - 1} more)` : all[0];
}

export interface Sample { t: number; v: Record<string, number> }

/** The samples of the last `seconds` up to `t`. */
export const window = (h: Sample[], t: number, seconds = 120): Sample[] => h.filter((s) => s.t >= t - seconds);

/** As far back as a run can go. */
export const PAST = 600;
const FINE = 1200;

/** `e` added to the history: the newest samples, and one a second of those before. What came after `e` is gone, for the run went back. */
export function push(h: Sample[], e: RunEvent): Sample[] {
  const last = h[h.length - 1];
  if (last && e.t === last.t) return h;
  const base = last && e.t < last.t ? h.filter((s) => s.t < e.t) : h;
  const fine = base.length - FINE;
  const thin = base.filter((s, i) => i >= fine || Math.floor(s.t) !== Math.floor(base[i - 1]?.t ?? -1));
  return window([...thin, { t: e.t, v: e.values }], e.t, PAST);
}

/** The server's record of the run, then what this page has seen after it: a page that opens on a run in progress goes on with its plot. */
export function resume(h: RunHistory, seen: Sample[]): Sample[] {
  const end = h.t[h.t.length - 1];
  if (end === undefined) return seen;
  const old = h.t.map((t, i) => ({ t, v: Object.fromEntries(h.tags.map((tag, k) => [tag, h.rows[i]![k] ?? NaN])) }));
  return [...old, ...seen.filter((s) => s.t > end)];
}

/** The state of a switch in words: a `.closed` or `.close` tag is a breaker, which is closed or open. */
export const switchWord = (tag: string, on: boolean): string => (/\.closed?$/.test(tag) ? (on ? "closed" : "open") : on ? "on" : "off");

/** The mode of a sensor that is off or taken out: what its input reads then is no reading. */
const NO_READING = "no_reading";
/** The fault tag of the sensor whose reading an output block publishes as `tag`. */
export function sensorFault(d: Pick<Diagram, "blocks" | "wires">, tag: string): string | undefined {
  const o = d.blocks.find((b) => b.type === "output" && b.params?.tag === tag);
  const from = o && d.wires.find((w) => w.to === `${o.id}.in`)?.from;
  const id = from?.endsWith(".out") ? from.slice(0, -4) : undefined;
  return d.blocks.some((b) => b.id === id && b.type === "sensor") ? `${id}.fault` : undefined;
}
/** The plot line of `tag`, with a gap while its sensor gives no reading. `series` gives the samples of another tag, if there are any. */
export function readings(d: Pick<Diagram, "blocks" | "wires">, tags: TagInfo[], tag: string, y: number[], series: (tag: string) => number[] | undefined): Line {
  const f = sensorFault(d, tag);
  const info = tags.find((t) => t.tag === f);
  const mode = f && series(f);
  if (!info || !mode) return { name: tag, y };
  return { name: tag, y: y.map((v, i) => (modeName(info, mode[i]!) === NO_READING ? NaN : v)), gap: "no reading" };
}

const inflight = new Map<string, Promise<{ tags: TagInfo[] }>>();
/** One GET of a diagram's tags shared by every caller while it is in flight (a node badge per device would otherwise ask once each). */
const fetchTags = (name: string, rev: number) => {
  const key = `${name}@${rev}`;
  let p = inflight.get(key);
  if (!p) {
    p = api<{ tags: TagInfo[] }>("GET", `/api/diagrams/${encodeURIComponent(name)}/tags`).finally(() => inflight.delete(key));
    inflight.set(key, p);
  }
  return p;
};

/** The tags of the open diagram. A diagram that does not load has none; its issues say why. */
export function useTags(name: string, rev: number): TagInfo[] {
  const [tags, setTags] = useState<TagInfo[]>([]);
  useEffect(() => {
    let live = true;
    if (!name) return; // no diagram asked for
    fetchTags(name, rev)
      .then((r) => live && setTags(r.tags))
      .catch(() => live && setTags([]));
    return () => {
      live = false;
    };
  }, [name, rev]);
  return tags;
}

/** The issues a 422 carries. */
export const issuesOf = (e: unknown): Issue[] => {
  const body = e instanceof ApiError ? (e.body as { issues?: Issue[] } | null) : null;
  return Array.isArray(body?.issues) ? body.issues : [];
};

const base = (name: string) => `/api/diagrams/${encodeURIComponent(name)}`;

/** Start a run and fetch its first event, so the live view opens at once. `hardware` drives the diagram's devices. */
export async function startRun(name: string, hardware = false): Promise<RunEvent | undefined> {
  await api("POST", `${base(name)}/run`, hardware ? { hardware } : {});
  return api<RunEvent>("GET", `${base(name)}/run`).catch(() => undefined);
}
/** The speed, pause or one step of a run; it tells everybody with its next event. */
export const setClock = (name: string, c: { speed?: number; paused?: boolean; step?: boolean }) => api("POST", `${base(name)}/run/clock`, c);
/** The run as it was at `t`; the run stands still from then on. */
export const lookAt = (name: string, t: number) => api<RunEvent>("POST", `${base(name)}/run/look`, { t });
/** Go on from `t`: the plant is put back to it. */
export const goBack = (name: string, t: number) => api("POST", `${base(name)}/run/back`, { t });
export const stopRun = (name: string) => api("DELETE", `${base(name)}/run`);
export const writeTags = (name: string, writes: { tag: string; value: number | boolean }[]) =>
  api<{ refused: { tag: string; reason: string }[] }>("POST", `${base(name)}/run/writes`, { writes });
/** Connect to the diagram's hardware and poll it once; nothing is written. */
export const checkHardware = (name: string) => api<HwCheck>("POST", `${base(name)}/hardware/check`, {});
/** Write every output its safe value and stop writing; the run goes on. */
export const disarmRun = (name: string) => api("POST", `${base(name)}/run/disarm`, {});
