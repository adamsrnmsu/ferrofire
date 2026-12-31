// The geometry of a time-series plot. No chart library: Plot.tsx draws what these return.

export const MARGIN = { l: 50, r: 14, t: 8, b: 24 };

export interface Scale {
  x(t: number): number;
  y(v: number): number;
  /** the time range drawn */
  span: [number, number];
  ticks: { t: number[]; y: number[] };
}

/** 1, 2, 5 or 10 times a power of ten, near span / n. */
function niceStep(span: number, n: number): number {
  const raw = span / n;
  const p = 10 ** Math.floor(Math.log10(raw));
  const f = raw / p;
  return (f < 1.5 ? 1 : f < 3 ? 2 : f < 7 ? 5 : 10) * p;
}

/**
 * Pixel maps for a w x h plot. The y range is the finite values of `ys`, padded 5% each side; a flat series (or none)
 * gets ±1. The time range is `range`, or the extent of `t`.
 */
export function scale(t: number[], ys: number[][], w: number, h: number, range?: [number, number]): Scale {
  const vs = ys.flat().filter(Number.isFinite);
  let lo = vs.length ? Math.min(...vs) : 0;
  let hi = vs.length ? Math.max(...vs) : 0;
  if (hi === lo) [lo, hi] = [lo - 1, hi + 1];
  else [lo, hi] = [lo - (hi - lo) * 0.05, hi + (hi - lo) * 0.05];
  const ts = t.filter(Number.isFinite);
  let [t0, t1] = range ?? (ts.length ? [Math.min(...ts), Math.max(...ts)] : [0, 1]);
  if (t1 <= t0) t1 = t0 + 1;
  const wd = w - MARGIN.l - MARGIN.r;
  const ht = h - MARGIN.t - MARGIN.b;
  const step = niceStep(t1 - t0, 6);
  const ticksT: number[] = [];
  for (let k = Math.ceil(t0 / step); k * step <= t1 + step * 1e-9; k++) ticksT.push(Number((k * step).toPrecision(12)));
  return {
    x: (v) => MARGIN.l + ((v - t0) / (t1 - t0)) * wd,
    y: (v) => h - MARGIN.b - ((v - lo) / (hi - lo)) * ht,
    span: [t0, t1],
    ticks: { t: ticksT, y: [0, 1, 2, 3, 4].map((i) => lo + ((hi - lo) * i) / 4) },
  };
}

const px = (n: number) => Math.round(n * 10) / 10;

/** One run of finite points, as path commands: at most the lowest and the highest point of each pixel column. */
function segment(pts: [number, number][]): string[] {
  const keep: [number, number][] = [];
  for (let i = 0; i < pts.length; ) {
    const col = Math.floor(pts[i]![0]);
    let j = i;
    while (j < pts.length && Math.floor(pts[j]![0]) === col) j++;
    if (j - i <= 2) keep.push(...pts.slice(i, j));
    else {
      let lo = i;
      let hi = i;
      for (let k = i; k < j; k++) {
        if (pts[k]![1] < pts[lo]![1]) lo = k;
        if (pts[k]![1] > pts[hi]![1]) hi = k;
      }
      keep.push(pts[Math.min(lo, hi)]!, ...(lo === hi ? [] : [pts[Math.max(lo, hi)]!]));
    }
    i = j;
  }
  return keep.map(([x, y], i) => `${i === 0 ? "M" : "L"}${x},${y}`);
}

/** An SVG path through (sx(t), sy(y)). A point that is not finite leaves a gap. */
export function path(t: number[], y: number[], sx: (t: number) => number, sy: (v: number) => number): string {
  const out: string[] = [];
  let seg: [number, number][] = [];
  const flush = () => {
    out.push(...segment(seg));
    seg = [];
  };
  for (let i = 0; i < t.length; i++) {
    const x = sx(t[i]!);
    const v = sy(y[i]!);
    if (Number.isFinite(x) && Number.isFinite(v)) seg.push([px(x), px(v)]);
    else flush();
  }
  flush();
  return out.join("");
}

/** The stretches of time in which `y` is 1, and how often it flipped. A sample that is not finite ends a stretch. */
export function spans(t: number[], y: number[]): { on: [number, number][]; flips: number } {
  const on: [number, number][] = [];
  let flips = 0;
  let from: number | undefined;
  let last: boolean | undefined;
  for (let i = 0; i < t.length; i++) {
    const v = Number.isFinite(y[i]) ? y[i]! >= 0.5 : undefined;
    if (v !== undefined && last !== undefined && v !== last) flips++;
    if (v !== undefined) last = v;
    if (v && from === undefined) from = t[i]!;
    if (!v && from !== undefined) {
      on.push([from, t[i]!]);
      from = undefined;
    }
  }
  if (from !== undefined) on.push([from, t[t.length - 1]!]);
  return { on, flips };
}

/** The stretches of time in which `y` has no value, from the last good sample to the next one. */
export function gaps(t: number[], y: number[]): [number, number][] {
  const out: [number, number][] = [];
  for (let i = 0; i < t.length; i++) {
    if (Number.isFinite(y[i])) continue;
    const from = Math.max(0, i - 1);
    while (i + 1 < t.length && !Number.isFinite(y[i + 1])) i++;
    out.push([t[from]!, t[Math.min(t.length - 1, i + 1)]!]);
  }
  return out;
}
