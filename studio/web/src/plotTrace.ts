import type { WriteRow } from "./rangeStore";

/** How far back the impact plot reaches, in ms. The server keeps the same span. */
export const WINDOW_MS = 120_000;
/** A change of value: [unix ms, value]. */
export type Pt = [number, number];
export type Trace = Record<string, Pt[]>;

/** Add the changed values at `at`. A point at or before the start of the window goes, except the newest one: it is the value at the start. */
export function pushTrace(tr: Trace, values: Record<string, number>, at: number): Trace {
  const cut = at - WINDOW_MS;
  const out = { ...tr };
  for (const [tag, v] of Object.entries(values)) {
    const pts: Pt[] = [...(out[tag] ?? []), [at, v]];
    while (pts.length > 1 && pts[1]![0] <= cut) pts.shift();
    out[tag] = pts;
  }
  return out;
}

/** The tag of the write, then the 3 tags that moved most (the first 3 the server listed), each once. */
export function traceTags(row: WriteRow): string[] {
  return [...new Set([row.tag, ...row.moved.slice(0, 3).map((m) => m.tag)])];
}

export type ImpactSource = "page" | "server";
const KEY = "ff.impactPlot.source";
// a browser can refuse storage (private mode, policy): the choice then lasts for the visit only
export function loadSource(): ImpactSource {
  try {
    return localStorage.getItem(KEY) === "server" ? "server" : "page";
  } catch {
    return "page";
  }
}
export function saveSource(s: ImpactSource) {
  try {
    localStorage.setItem(KEY, s);
  } catch {
    /* kept for the visit only */
  }
}
