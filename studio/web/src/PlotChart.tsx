import { useEffect, useRef, useState } from "react";
import type { TagInfo } from "./api";
import { sig, switchWord } from "./live";
import { gaps, MARGIN, path, scale, spans } from "./plot";
import { NORMALIZE, NORMALIZE_LABEL, type Normalize } from "./normalize";
import type { TagGroup } from "./tagGroups";

/** `gap` says what a stretch without values means, for a line where that is not just the edge of the data. */
export interface Line { name: string; y: number[]; gap?: string }
/** One colour per series, from the theme variables --s0 .. --s5. */
export const seriesColor = (i: number) => `var(--s${i % 6})`;

/** The size of the box a plot draws in, kept up to date. */
function useBox() {
  const ref = useRef<HTMLDivElement>(null);
  const [size, setSize] = useState({ w: 480, h: 0 });
  useEffect(() => {
    const el = ref.current;
    // the observer of the element's own window: in the plot window, one from the opener does not see it resize
    const RO = el?.ownerDocument.defaultView?.ResizeObserver;
    if (!el || !RO) return;
    const ro = new RO(([e]) => e && setSize({ w: Math.max(200, Math.floor(e.contentRect.width)), h: Math.floor(e.contentRect.height) }));
    ro.observe(el);
    return () => ro.disconnect();
  }, []);
  return [ref, size] as const;
}

/** The value of `y` at the time `at`: that of the last sample until then. */
const valueAt = (t: number[], y: number[], at = Infinity) => y.filter((v, i) => t[i]! <= at && Number.isFinite(v)).pop();
/** The moment that is looked at, and what came after it. */
const Moment = ({ x, end, h }: { x: number; end: number; h: number }) => (
  <g className="moment">
    <rect x={x} width={Math.max(0, end - x)} height={h} />
    <line x1={x} x2={x} y2={h} />
  </g>
);

/** A responsive SVG line plot of `lines` against `t`. `range` fixes the time axis. With `fill`, the plot is as tall as its box
 * (never under `height`), for the expanded drawer and the plot window. `at` marks a moment, and the legend has the values then. `limit` is a dashed line across. */
export function Plot({ title, unit = "", t, lines, range, height = 190, fill = false, xLabel = "time (s)", at, limit }: { limit?: { at: number; name: string }; title: string; unit?: string; xLabel?: string; t: number[]; lines: Line[]; range?: [number, number]; height?: number; fill?: boolean; at?: number }) {
  const [ref, size] = useBox();
  const w = size.w;
  const h = fill ? Math.max(height, size.h) : height;
  const s = scale(t, [...lines.map((l) => l.y), ...(limit ? [t.map(() => limit.at)] : [])], w, h, range);
  return (
    <div className={fill ? "plot fill" : "plot"}>
      <div className="pt">
        {title} <span className="sub">{unit && `${unit} `}vs {xLabel}</span>
      </div>
      <div className="sub legend">
        {lines.map((l, i) => (
          <span key={l.name}>
            <span style={{ color: seriesColor(i) }}>━</span> {l.name}
            {at !== undefined && <b> {sig(valueAt(t, l.y, at) ?? NaN)}</b>}
          </span>
        ))}
      </div>
      <div className="pbox" ref={ref}>
      <svg width={w} height={h} role="img" aria-label={title}>
        {s.ticks.y.map((v) => (
          <g key={v}>
            <line x1={MARGIN.l} x2={w - MARGIN.r} y1={s.y(v)} y2={s.y(v)} className="grid" />
            <text x={MARGIN.l - 6} y={s.y(v) + 4} textAnchor="end" className="axis">
              {sig(v)}
            </text>
          </g>
        ))}
        {s.ticks.t.map((v) => (
          <text key={v} x={s.x(v)} y={h - 8} textAnchor="middle" className="axis">
            {v}
          </text>
        ))}
        {lines.map((l, i) => (
          <path key={l.name} d={path(t, l.y, s.x, s.y)} fill="none" stroke={seriesColor(i)} strokeWidth={2} />
        ))}
        {lines.flatMap((l, i) =>
          l.gap === undefined
            ? []
            : gaps(t, l.y).map(([a, b]) => (
                <g key={`${l.name} ${a}`} className="gap">
                  <rect x={s.x(a)} y={MARGIN.t} width={Math.max(1, s.x(b) - s.x(a))} height={h - MARGIN.t - MARGIN.b} />
                  <text x={Math.min(Math.max((s.x(a) + s.x(b)) / 2, MARGIN.l + 60), w - MARGIN.r - 60)} y={MARGIN.t + 14 + i * 13} textAnchor="middle">
                    {`${l.name}: ${l.gap}`}
                  </text>
                </g>
              )),
        )}
        {limit && (
          <g className="limitline">
            <line x1={MARGIN.l} x2={w - MARGIN.r} y1={s.y(limit.at)} y2={s.y(limit.at)} />
            <text x={MARGIN.l + 6} y={s.y(limit.at) - 5}>{limit.name}</text>
          </g>
        )}
        {at !== undefined && <Moment x={s.x(at)} end={w - MARGIN.r} h={h - MARGIN.b} />}
      </svg>
      </div>
    </div>
  );
}

const LANE = 17;
/** On/off tags as lanes, one under the other: a band while on, a thin line while off, the state now in words. Tags that flipped
 * come first, so a breaker that opened is not lost between the ones that did nothing. */
export function Lanes({ title, t, lines, range, height = 190, fill = false, at }: { title: string; t: number[]; lines: Line[]; range?: [number, number]; height?: number; fill?: boolean; at?: number }) {
  const [ref, { w }] = useBox();
  const s = scale(t, [], w, 0, range);
  // the names take what the longest needs, up to 40 % of the width
  const name = Math.min(w * 0.4, 12 + 6.7 * Math.max(...lines.map((l) => l.name.length)));
  const x = (v: number) => name + ((s.x(v) - MARGIN.l) / (w - MARGIN.l - MARGIN.r)) * (w - name - 58);
  const lanes = lines.map((l) => ({ ...l, ...spans(t, l.y), now: valueAt(t, l.y, at) }));
  const flipped = lanes.filter((l) => l.flips);
  const still = lanes.filter((l) => !l.flips);
  const row = (l: (typeof lanes)[number], i: number) => {
    const y = i * LANE;
    const on = l.now !== undefined && l.now >= 0.5;
    const fits = Math.max(4, Math.floor((name - 12) / 6.7));
    return (
      <g key={l.name} className={l.flips ? "lane flipped" : "lane"} data-tag={l.name}>
        <text x={name - 8} y={y + 12.5} textAnchor="end">
          <title>{l.name}</title>
          {l.name.length > fits ? `…${l.name.slice(1 - fits)}` : l.name}
        </text>
        <line x1={x(s.span[0])} x2={x(s.span[1])} y1={y + 13} y2={y + 13} />
        {l.on.map(([a, b]) => {
          const [xa, xb] = [Math.max(name, x(a)), x(b)];
          return xb < name ? null : <rect key={a} x={xa} y={y + 3} width={Math.max(1.5, xb - xa)} height={10} />;
        })}
        {l.now !== undefined && (
          <text x={w - 52} y={y + 12.5} className={on ? "on" : ""}>
            {switchWord(l.name, on)}
          </text>
        )}
      </g>
    );
  };
  const part = (label: string, rows: typeof lanes) =>
    rows.length > 0 && (
      <>
        <div className="sub">{label}</div>
        <svg width={w} height={rows.length * LANE} role="img" aria-label={`${title}: ${label}`}>
          {rows.map(row)}
          {at !== undefined && <Moment x={x(at)} end={x(s.span[1])} h={rows.length * LANE} />}
        </svg>
      </>
    );
  return (
    <div className={fill ? "plot lanes fill" : "plot lanes"}>
      <div className="pt">
        {title} <span className="sub">vs time (s)</span>
      </div>
      <div className="pbox" ref={ref} style={fill ? undefined : { maxHeight: height + 16 }}>
        <svg className="when" width={w} height={16} aria-hidden="true">
          {s.ticks.t.map((v) => (
            <text key={v} x={x(v)} y={11} textAnchor="middle" className="axis">
              {v}
            </text>
          ))}
        </svg>
        {part(`${flipped.length} flipped in this plot`, flipped)}
        {part(`${still.length} did not change`, still)}
      </div>
    </div>
  );
}

/** The Normalize select of a plot bar. */
export function NormalizeSelect({ value, onChange }: { value: Normalize; onChange(v: Normalize): void }) {
  return (
    <label className="sub norm">
      Normalize{" "}
      <select aria-label="Normalize" value={value} onChange={(e) => onChange(e.target.value as Normalize)}>
        {NORMALIZE.map((m) => (
          <option key={m} value={m}>
            {NORMALIZE_LABEL[m]}
          </option>
        ))}
      </select>
    </label>
  );
}

/** The first two analog tags, which is what a plot shows until the person picks. */
export const defaultTags = (tags: TagInfo[]): string[] => tags.filter((t) => t.kind === "analog").slice(0, 2).map((t) => t.tag);

/** Whether a tag fits every space-separated word of `query`, ignoring case: a word with `*` (any text) or `?` (one character)
 * fits the whole tag, as in `*.active`; a plain word need only occur in it. */
export function tagFilter(query: string): (tag: string) => boolean {
  const words = query.toLowerCase().split(/\s+/);
  const plain = words.filter((w) => !/[*?]/.test(w));
  const wild = words
    .filter((w) => /[*?]/.test(w))
    .map((w) => new RegExp(`^${w.replace(/[.+^${}()|[\]\\]/g, "\\$&").replace(/\*+/g, ".*").replace(/\?/g, ".")}$`));
  return (tag) => {
    const t = tag.toLowerCase();
    return plain.every((w) => t.includes(w)) && wild.every((r) => r.test(t));
  };
}
export const matches = (tag: string, query: string): boolean => tagFilter(query)(tag);

/** What Select shown puts in one plot at most, so it stays readable: number tags share one chart, on/off tags get a lane each. */
export const MAX_SELECT_SHOWN = 24;
export const MAX_LANES = 200;
const isBinary = (t: TagInfo) => t.kind === "binary";
const KINDS = [
  { word: "number", cap: MAX_SELECT_SHOWN, of: (t: TagInfo) => !isBinary(t) },
  { word: "on/off", cap: MAX_LANES, of: isBinary },
];

/** The filter that keeps the last part of a tag name, for the biggest set of `tags` that fits in a plot; on/off tags first. */
export function narrower(tags: TagInfo[]): string | undefined {
  const by = new Map<string, TagInfo[]>();
  for (const t of tags) {
    const dot = t.tag.lastIndexOf(".");
    if (dot <= 0) continue;
    const pattern = `*${t.tag.slice(dot)}`;
    const same = by.get(pattern);
    if (same) same.push(t);
    else by.set(pattern, [t]);
  }
  const fit = [...by].filter(([, ts]) => ts.length < tags.length && KINDS.every((k) => ts.filter(k.of).length <= k.cap));
  const rank = (ts: TagInfo[]) => ts.length + (ts.every(isBinary) ? tags.length : 0);
  return fit.sort(([, a], [, b]) => rank(b) - rank(a))[0]?.[0];
}

/** Rows drawn at once; a model of thousands of tags stays quick to type into. */
export const MAX_ROWS = 200;

/** A filterable checklist of the tags to plot. Picks survive filter changes. */
export function PlotTagPicker({ tags, picked, groups, onChange }: { tags: TagInfo[]; picked: string[]; groups?: TagGroup[]; onChange(next: string[]): void }) {
  const [query, setQuery] = useState("");
  const [only, setOnly] = useState(false);
  const [chosen, setGroup] = useState("");
  const group = groups?.some((g) => g.label === chosen) ? chosen : ""; // a group that left groups[] means all tags
  const inGroup = new Set(groups?.find((g) => g.label === group)?.tags);
  const box = useRef<HTMLDetailsElement>(null);
  const fits = tagFilter(query);
  const has = new Set(picked);
  const shown = tags.filter((t) => (!group || inGroup.has(t.tag)) && fits(t.tag) && (!only || has.has(t.tag)));
  const rows = shown.slice(0, MAX_ROWS);
  const add = shown.filter((t) => !has.has(t.tag));
  // a slice of the list would look like all of it, so too many tags are not plotted at all
  const over = KINDS.flatMap((k) => {
    const [n, have] = [add.filter(k.of).length, tags.filter((t) => k.of(t) && has.has(t.tag)).length];
    return n > 0 && n + have > k.cap ? [`${n} ${k.word} tags shown${have ? ` and ${have} picked` : ""}, a plot holds ${k.cap}`] : [];
  });
  const hint = over.length > 0 ? narrower(shown) : undefined;
  return (
    <details
      className="picker"
      ref={box}
      onKeyDown={(e) => {
        if (e.key !== "Escape") return;
        if (query) setQuery("");
        else if (box.current) {
          box.current.querySelector("summary")?.focus();
          box.current.open = false;
        }
      }}
    >
      <summary>Tags ({picked.length})</summary>
      <input type="search" className="in" aria-label="Filter plot tags" placeholder="Filter, for example *.active" value={query} onChange={(e) => setQuery(e.target.value)} />{" "}
      {groups && groups.length > 0 && (
        <select aria-label="Tag group" value={group} onChange={(e) => setGroup(e.target.value)}>
          <option value="">All tags</option>
          {groups.map((g) => <option key={g.label} value={g.label}>{g.label} ({g.tags.length})</option>)}
        </select>
      )}{" "}
      <span className="sub" aria-live="polite">
        {shown.length} of {tags.length}
      </span>
      <div className="wr">
        <button type="button" disabled={over.length > 0} onClick={() => onChange([...picked, ...add.map((t) => t.tag)])}>Select shown</button>
        <button type="button" onClick={() => onChange([])}>Clear</button>
        <label>
          <input type="checkbox" checked={only} onChange={(e) => setOnly(e.target.checked)} /> Picked only
        </label>
      </div>
      {over.length > 0 && (
        <div className="over" role="status">
          {over.join("; ")}. Narrow the list
          {hint ? (
            <>
              , for example{" "}
              <button type="button" onClick={() => setQuery(hint)}>
                {hint}
              </button>
            </>
          ) : (
            " with the filter."
          )}
        </div>
      )}
      <div className="chips">
        {rows.map((t) => (
          <label key={t.tag} className="tag">
            <input
              type="checkbox"
              checked={has.has(t.tag)}
              onChange={(e) => onChange(e.target.checked ? [...picked, t.tag] : picked.filter((x) => x !== t.tag))}
            />{" "}
            {t.tag}
          </label>
        ))}
        {shown.length > rows.length && <div className="sub">Showing the first {MAX_ROWS}; type to narrow.</div>}
      </div>
    </details>
  );
}
