import { createContext, useEffect, useLayoutEffect, useRef } from "react";
import type { Block, Op } from "./api";

/** Opens the ladder editor of a plc by id; App provides it, the plc node's button calls it. */
export const LadderContext = createContext<(id: string) => void>(() => {});

const EDGE = 8;

/** A menu of size w x h wanted at (x, y), moved so all of it is inside a vw x vh viewport (top-left if it cannot fit). */
export function menuPosition(x: number, y: number, w: number, h: number, vw: number, vh: number): { x: number; y: number } {
  return { x: Math.max(EDGE, Math.min(x, vw - w - EDGE)), y: Math.max(EDGE, Math.min(y, vh - h - EDGE)) };
}

/** `base` with its trailing number raised until the id is not in `taken`: sensor1 -> sensor2, s9 -> s10, pump -> pump1. */
export function freshId(base: string, taken: Set<string>): string {
  const m = /^(.*?)(\d*)$/.exec(base)!;
  let n = m[2] === "" ? 1 : Number(m[2]) + 1;
  while (taken.has(`${m[1]}${n}`)) n++;
  return `${m[1]}${n}`;
}

/** Same-type, same-params copies of `ids`, one grid step down and right of `at`, with fresh ids and no wires. */
export function duplicateOps(blocks: Block[], ids: string[], at: (id: string) => [number, number], step: number): Op[] {
  const taken = new Set(blocks.map((b) => b.id));
  return blocks
    .filter((b) => ids.includes(b.id))
    .map((b): Op => {
      const id = freshId(b.id, taken);
      taken.add(id);
      const [x, y] = at(b.id);
      return { op: "add_block", id, type: b.type, ...(b.params ? { params: b.params } : {}), at: [x + step, y + step] };
    });
}

/** The ids of the plc blocks that have a ladder program. */
export const plcWithProgram = (blocks: Block[]): string[] => blocks.filter((b) => b.type === "plc" && typeof b.params?.program === "string").map((b) => b.id);

interface Props {
  /** where the pointer was, in viewport pixels */
  x: number;
  y: number;
  ids: string[];
  /** the type of each id, in the same order */
  types: string[];
  /** `restore`: put focus back on the block (Escape), not where an item sent it */
  onClose(restore: boolean): void;
  onEdit(): void;
  onLadder(): void;
  onDuplicate(): void;
  onDelete(): void;
}

/** The right-click menu of a block (or of several picked together: then only Duplicate and Delete). */
export function BlockMenu({ x, y, ids, types, onClose, onEdit, onLadder, onDuplicate, onDelete }: Props) {
  const ref = useRef<HTMLDivElement>(null);
  const one = ids.length === 1;
  const items: [string, () => void][] = [
    ...(one ? ([["Edit parameters", onEdit]] as [string, () => void][]) : []),
    ...(one && types[0] === "plc" ? ([["Edit ladder", onLadder]] as [string, () => void][]) : []),
    ["Duplicate", onDuplicate],
    ...(one ? ([["Copy id", () => void navigator.clipboard?.writeText(ids[0]!)]] as [string, () => void][]) : []),
    ["Delete", onDelete],
  ];
  useLayoutEffect(() => {
    // measure at the origin: next to the right edge a menu shrinks to fit and wraps, and reads taller than it will be
    const el = ref.current!;
    el.style.left = el.style.top = "0px";
    const r = el.getBoundingClientRect();
    const at = menuPosition(x, y, r.width, r.height, window.innerWidth, window.innerHeight);
    el.style.left = `${at.x}px`;
    el.style.top = `${at.y}px`;
    el.querySelector<HTMLElement>("[role=menuitem]")?.focus();
  }, [x, y]);
  // outside click or any scroll closes it
  useEffect(() => {
    const away = (e: Event) => !ref.current?.contains(e.target as Node) && onClose(false);
    document.addEventListener("pointerdown", away, true);
    document.addEventListener("scroll", away, true);
    return () => {
      document.removeEventListener("pointerdown", away, true);
      document.removeEventListener("scroll", away, true);
    };
  }, [onClose]);
  const move = (e: React.KeyboardEvent) => {
    const els = [...ref.current!.querySelectorAll<HTMLElement>("[role=menuitem]")];
    const i = els.indexOf(document.activeElement as HTMLElement);
    const to = { ArrowDown: (i + 1) % els.length, ArrowUp: (i - 1 + els.length) % els.length, Home: 0, End: els.length - 1 }[e.key];
    if (to !== undefined) els[to]!.focus();
    else if (e.key === "Escape") onClose(true);
    else if (e.key === "Tab") onClose(false);
    else return;
    e.preventDefault();
    e.stopPropagation();
  };
  return (
    <div ref={ref} className="drop blockmenu" role="menu" aria-label={one ? `Block ${ids[0]}` : `${ids.length} blocks`} onKeyDown={move}>
      {items.map(([label, run]) => (
        <button
          key={label}
          role="menuitem"
          className={`btn${label === "Delete" ? " danger" : ""}`}
          onClick={() => {
            onClose(false);
            run();
          }}
        >
          {label}
          {label === "Delete" && <kbd>Del</kbd>}
        </button>
      ))}
    </div>
  );
}
