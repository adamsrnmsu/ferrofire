// Normalize the analog plot lines so tags of different sizes and signs compare on one scale.
import type { Line } from "./PlotChart";

export const NORMALIZE = ["none", "rating", "change", "unit", "abs"] as const;
export type Normalize = (typeof NORMALIZE)[number];

export const NORMALIZE_LABEL: Record<Normalize, string> = {
  none: "None",
  rating: "Percent of rating",
  change: "Change from start of plot",
  unit: "Scale 0 to 1",
  abs: "Absolute value",
};

/** The unit the axis shows after the mode; none keeps the tags' own units. */
export const NORMALIZE_UNIT: Record<Normalize, string> = { none: "", rating: "% of rating", change: "change", unit: "0 to 1", abs: "absolute" };

/** The rating tag of `tag`: `<block>.mva_max`, else `<block>.mw_max`, if `known` has it; never the tag itself. */
export function ratingTag(tag: string, known: (t: string) => boolean): string | undefined {
  const dot = tag.lastIndexOf(".");
  if (dot <= 0) return undefined;
  const block = tag.slice(0, dot);
  return [`${block}.mva_max`, `${block}.mw_max`].find((r) => r !== tag && known(r));
}

/**
 * `lines` in `mode`. For "rating", `rating(name)` gives the rating of each sample; a line with none is left out and named
 * in `skipped`, and a sample with a rating of 0 or less is NaN.
 */
export function normalize(lines: Line[], mode: Normalize, rating: (name: string) => number[] | undefined): { lines: Line[]; skipped: string[] } {
  const map = (f: (y: number[]) => number[]) => ({ lines: lines.map((l) => ({ ...l, y: f(l.y) })), skipped: [] });
  switch (mode) {
    case "none":
      return { lines, skipped: [] };
    case "abs":
      return map((y) => y.map(Math.abs));
    case "change":
      return map((y) => {
        const b = y.find(Number.isFinite) ?? NaN;
        return y.map((v) => v - b);
      });
    case "unit":
      return map((y) => {
        const vs = y.filter(Number.isFinite);
        const lo = Math.min(...vs);
        const span = Math.max(...vs) - lo || 1;
        return y.map((v) => (v - lo) / span);
      });
    case "rating": {
      const out: Line[] = [];
      const skipped: string[] = [];
      for (const l of lines) {
        const r = rating(l.name);
        if (r) out.push({ ...l, y: l.y.map((v, i) => (r[i]! > 0 ? (Math.abs(v) / r[i]!) * 100 : NaN)) });
        else skipped.push(l.name);
      }
      return { lines: out, skipped };
    }
  }
}
