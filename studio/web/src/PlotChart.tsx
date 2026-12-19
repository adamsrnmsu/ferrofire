import { useEffect, useRef, useState } from "react";
import type { TagInfo } from "./api";
import { sig } from "./live";
import { MARGIN, path, scale } from "./plot";
import { NORMALIZE, NORMALIZE_LABEL, type Normalize } from "./normalize";
import type { TagGroup } from "./tagGroups";

export interface Line { name: string; y: number[] }
/** One colour per series, from the theme variables --s0 .. --s5. */
export const seriesColor = (i: number) => `var(--s${i % 6})`;

/** A responsive SVG line plot of `lines` against `t`. `range` fixes the time axis. With `fill`, the plot is as tall as its box
 * (never under `height`), for the expanded drawer and the plot window. */
export function Plot({ title, unit = "", t, lines, range, height = 190, fill = false, xLabel = "time (s)" }: { title: string; unit?: string; xLabel?: string; t: number[]; lines: Line[]; range?: [number, number]; height?: number; fill?: boolean }) {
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
  const w = size.w;
  const h = fill ? Math.max(height, size.h) : height;
  const s = scale(t, lines.map((l) => l.y), w, h, range);
  return (
    <div className={fill ? "plot fill" : "plot"}>
      <div className="pt">
        {title} <span className="sub">{unit && `${unit} `}vs {xLabel}</span>
      </div>
      <div className="sub legend">
        {lines.map((l, i) => (
          <span key={l.name}>
            <span style={{ color: seriesColor(i) }}>━</span> {l.name}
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
      </svg>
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

/** True when every space-separated word of `query` occurs in `tag`, ignoring case. Plain text, never a regex. */
export function matches(tag: string, query: string): boolean {
  const t = tag.toLowerCase();
  return query.toLowerCase().split(/\s+/).every((w) => t.includes(w));
}

/** Select shown checks at most this many tags, so one chart stays readable. */
export const MAX_SELECT_SHOWN = 24;
/** Rows drawn at once; a model of thousands of tags stays quick to type into. */
export const MAX_ROWS = 200;

/** A filterable checklist of the tags to plot. Picks survive filter changes. */
export function PlotTagPicker({ tags, picked, groups, onChange }: { tags: TagInfo[]; picked: string[]; groups?: TagGroup[]; onChange(next: string[]): void }) {
  const [query, setQuery] = useState("");
  const [only, setOnly] = useState(false);
  const [note, setNote] = useState("");
  const [chosen, setGroup] = useState("");
  const group = groups?.some((g) => g.label === chosen) ? chosen : ""; // a group that left groups[] means all tags
  const inGroup = new Set(groups?.find((g) => g.label === group)?.tags);
  const box = useRef<HTMLDetailsElement>(null);
  const shown = tags.filter((t) => (!group || inGroup.has(t.tag)) && matches(t.tag, query) && (!only || picked.includes(t.tag)));
  const rows = shown.slice(0, MAX_ROWS);
  const selectShown = () => {
    const add = shown.map((t) => t.tag).filter((x) => !picked.includes(x));
    const room = Math.max(0, MAX_SELECT_SHOWN - picked.length);
    onChange([...picked, ...add.slice(0, room)]);
    setNote(add.length > room ? `Plotting is capped at ${MAX_SELECT_SHOWN} tags; ${add.length - room} shown tags were not added.` : "");
  };
  const clear = () => {
    onChange([]);
    setNote("");
  };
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
      <input type="search" className="in" aria-label="Filter plot tags" placeholder="Filter tags..." value={query} onChange={(e) => { setQuery(e.target.value); setNote(""); }} />{" "}
      {groups && groups.length > 0 && (
        <select aria-label="Tag group" value={group} onChange={(e) => { setGroup(e.target.value); setNote(""); }}>
          <option value="">All tags</option>
          {groups.map((g) => <option key={g.label} value={g.label}>{g.label} ({g.tags.length})</option>)}
        </select>
      )}{" "}
      <span className="sub" aria-live="polite">
        {shown.length} of {tags.length}
      </span>
      <div className="wr">
        <button type="button" onClick={selectShown}>Select shown</button>
        <button type="button" onClick={clear}>Clear</button>
        <label>
          <input type="checkbox" checked={only} onChange={(e) => { setOnly(e.target.checked); setNote(""); }} /> Picked only
        </label>
      </div>
      {note && <div className="sub">{note}</div>}
      <div className="chips">
        {rows.map((t) => (
          <label key={t.tag} className="tag">
            <input
              type="checkbox"
              checked={picked.includes(t.tag)}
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
