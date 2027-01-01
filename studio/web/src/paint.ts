// Colours of a result on the canvas: which block gets which step of a scale, and the words on it.

/** `cool` is blue and `warm` is orange: one for each thing that is on show at the same time. */
export type Hue = "cool" | "warm";
export const STEPS = 5;
/** What one block shows. No `hue`: words only. `mark` is a state in words, and it draws a ring. */
export interface Spot { hue?: Hue; step?: number; text: string; mark?: string }
/** One line of the key: the colours run from `lo` to `hi`. The same text at both ends is one value everywhere. */
export interface Scale { title: string; hue: Hue; lo: string; hi: string }
export interface Paint { scales: Scale[]; blocks: Record<string, Spot> }

/** One thing to show: a value for each device. A `null` value has no colour. `span` fixes the ends of the scale. */
export interface Layer {
  title: string;
  hue?: Hue;
  span?: [number, number];
  fmt?(v: number): string;
  values: { name: string; v: number | null; text: string; mark?: string }[];
}

const stepOf = (v: number, lo: number, hi: number) => Math.min(STEPS - 1, Math.max(0, Math.floor(((v - lo) / (hi - lo)) * STEPS)));

/** The layers on the blocks that make the devices; `blocks` is device name to block. Nothing on a canvas: undefined. */
export function paintOf(layers: Layer[], blocks: Record<string, string> = {}): Paint | undefined {
  const p: Paint = { scales: [], blocks: {} };
  for (const l of layers) {
    const on = l.values.filter((x) => blocks[x.name] !== undefined);
    const vs = on.flatMap((x) => (x.v === null ? [] : [x.v]));
    const [lo, hi] = l.span ?? [Math.min(...vs), Math.max(...vs)];
    // values that read the same get the same colour: the last digits of a solver are noise
    const flat = lo === hi || l.fmt?.(lo) === l.fmt?.(hi);
    for (const x of on) {
      const hue = x.v === null ? undefined : l.hue;
      p.blocks[blocks[x.name]!] = { text: x.text, mark: x.mark, ...(hue && { hue, step: flat ? 1 : stepOf(x.v!, lo, hi) }) };
    }
    if (l.hue && l.fmt && vs.length > 0) p.scales.push({ title: l.title, hue: l.hue, lo: l.fmt(lo), hi: l.fmt(hi) });
  }
  return Object.keys(p.blocks).length > 0 ? p : undefined;
}
