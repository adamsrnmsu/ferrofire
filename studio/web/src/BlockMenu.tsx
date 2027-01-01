import { createContext, useEffect, useLayoutEffect, useRef, useState } from "react";
import type { Block, Diagram, Op, Program, Wire } from "./api";
import { Modal } from "./Modal";

/** Opens what is inside a block by id: the ladder of a plc, the picture of a feeder. App provides it, the button on the block calls it. */
export const OpenContext = createContext<(id: string) => void>(() => {});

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

/** Same-type, same-params copies of `ids`, one grid step down and right of `at`, with fresh ids. A plc gets its own copy of its ladder program and a disabled block stays disabled.
 *  A paste also passes the diagram it lands in (`into`) and the copied `wires`, and a breaker then follows its copied line. */
export function duplicateOps(blocks: Block[], ids: string[], at: (id: string) => [number, number], step: number, programs: Record<string, Program> = {}, into: { blocks: Block[]; programs?: Record<string, Program> } = { blocks, programs }, wires?: Wire[]): Op[] {
  const taken = new Set(into.blocks.map((b) => b.id));
  const names = new Set(Object.keys(into.programs ?? {}));
  const src = blocks.filter((b) => ids.includes(b.id));
  const copies = new Map(
    src.map((b) => {
      const id = freshId(b.id, taken);
      taken.add(id);
      return [b.id, id];
    }),
  );
  const ops = src.flatMap((b): Op[] => {
    const id = copies.get(b.id)!;
    const [x, y] = at(b.id);
    const pre: Op[] = [];
    let params = b.params;
    const prog = b.type === "plc" ? b.params?.program : undefined;
    if (typeof prog === "string" && programs[prog]) {
      const name = freshId(prog, names);
      names.add(name);
      pre.push({ op: "set_program", name, program: programs[prog] });
      params = { ...b.params, program: name };
    }
    const line = wires && b.type === "breaker" ? copies.get(String(b.params?.on)) : undefined;
    if (line) params = { ...params, on: line };
    const add: Op = { op: "add_block", id, type: b.type, ...(params ? { params } : {}), at: [x + step, y + step] };
    return [...pre, add, ...(b.disabled ? [{ op: "set_disabled", id, disabled: true } as const] : [])];
  });
  const end = (e: string) => e.replace(/^[^.]*/, (id) => copies.get(id)!);
  return [...ops, ...(wires ?? []).map((w): Op => ({ op: "connect", from: end(w.from), to: end(w.to) }))];
}

/** What Copy keeps: the picked blocks where they sit, the wires between them and the programs of their plcs. */
export interface Clip {
  blocks: Block[];
  wires: Wire[];
  programs: Record<string, Program>;
}

/** The app's own clipboard: it lives with the tab, so it survives opening another diagram. */
export const clipboard: { current?: Clip } = {};

export function copyClip(d: Diagram, ids: string[], at: (id: string) => [number, number]): Clip {
  const inside = (end: string) => ids.includes(end.split(".")[0]!);
  return structuredClone({
    blocks: d.blocks.filter((b) => ids.includes(b.id)).map((b) => ({ ...b, at: at(b.id) })),
    wires: d.wires.filter((w) => inside(w.from) && inside(w.to)),
    programs: d.programs ?? {},
  });
}

/** The clip added to `d`, its top-left block at `to`, the others where they were beside it. */
export function pasteOps(clip: Clip, d: Diagram, to: [number, number]): Op[] {
  const at = new Map(clip.blocks.map((b) => [b.id, b.at!]));
  const left = Math.min(...clip.blocks.map((b) => b.at![0]));
  const top = Math.min(...clip.blocks.map((b) => b.at![1]));
  const here = new Set(d.blocks.map((b) => String(b.at)));
  let [dx, dy] = [to[0] - left, to[1] - top];
  // a second paste at the same spot steps aside instead of hiding the first
  while (clip.blocks.some((b) => here.has(String([b.at![0] + dx, b.at![1] + dy])))) [dx, dy] = [dx + 30, dy + 30];
  const place = (id: string): [number, number] => [at.get(id)![0] + dx, at.get(id)![1] + dy];
  return duplicateOps(clip.blocks, [...at.keys()], place, 0, clip.programs, d, clip.wires);
}

/** Whether a key press belongs to a text field or a dialog, not to the canvas. */
export const inField = (e: KeyboardEvent): boolean =>
  (e.target instanceof Element && e.target.closest("input, textarea, select, [contenteditable]") !== null) || document.querySelector('[role="dialog"]') !== null;

/** Copy or paste for a key press: Cmd or Ctrl with C or V. None in a text field or a dialog, or while text on the page is selected. */
export function shortcut(e: KeyboardEvent): "copy" | "paste" | undefined {
  if (!(e.ctrlKey || e.metaKey) || e.altKey || e.shiftKey || e.defaultPrevented || inField(e) || window.getSelection()?.toString()) return undefined;
  return ({ c: "copy", v: "paste" } as const)[e.key.toLowerCase() as "c" | "v"];
}

const MOD = /Mac/.test(navigator.platform) ? "⌘" : "Ctrl+";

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
  onInside(): void;
  onDuplicate(): void;
  onDelete(): void;
  onRename(): void;
  onCopy(): void;
  onPaste(): void;
  /** every picked block is disabled, so the item enables them */
  off: boolean;
  onDisable(): void;
}

/** The right-click menu of a block (or of several picked together: then only what acts on all of them), or with no `ids` of the empty canvas. */
export function BlockMenu({ x, y, ids, types, onClose, onEdit, onLadder, onInside, onDuplicate, onDelete, onRename, onCopy, onPaste, off, onDisable }: Props) {
  const ref = useRef<HTMLDivElement>(null);
  const one = ids.length === 1;
  type Item = [label: string, run: () => void, key?: string];
  const only = (show: boolean, item: Item): Item[] => (show ? [item] : []);
  const items: Item[] =
    ids.length === 0
      ? [["Paste", onPaste, `${MOD}V`]]
      : [
          ...only(one && types[0] === "feeder", ["Look inside", onInside]),
          ...only(one, ["Edit parameters", onEdit]),
          ...only(one && types[0] === "plc", ["Edit ladder", onLadder]),
          ["Duplicate", onDuplicate],
          ...only(one, ["Rename", onRename]),
          ["Copy", onCopy, `${MOD}C`],
          ...only(one, ["Copy id", () => void navigator.clipboard?.writeText(ids[0]!)]),
          [off ? "Enable" : "Disable", onDisable],
          ["Delete", onDelete, "Del"],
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
    <div ref={ref} className="drop blockmenu" role="menu" aria-label={one ? `Block ${ids[0]}` : ids.length ? `${ids.length} blocks` : "Canvas"} onKeyDown={move}>
      {items.map(([label, run, hint]) => (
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
          {hint && <kbd>{hint}</kbd>}
        </button>
      ))}
    </div>
  );
}

/** Asks for the new id of block `id`. `onRename` reports a refusal through `refuse`, else it closes this. */
export function RenameDialog({ id, onClose, onRename }: { id: string; onClose(): void; onRename(to: string, refuse: (why: string) => void): void }) {
  const [to, setTo] = useState(id);
  const [error, setError] = useState<string>();
  return (
    <Modal label={`Rename ${id}`} onClose={onClose}>
      <form
        onSubmit={(e) => {
          e.preventDefault();
          if (to === id) onClose();
          else onRename(to, setError);
        }}
      >
        <h2>Rename {id}</h2>
        <input className="sel" aria-label="New id" autoFocus onFocus={(e) => e.target.select()} value={to} onChange={(e) => setTo(e.target.value)} />
        {error && (
          <div className="err" role="alert">
            {error}
          </div>
        )}
        <div className="acts">
          <button type="button" className="btn" onClick={onClose}>
            Cancel
          </button>
          <button type="submit" className="btn pri">
            Rename
          </button>
        </div>
      </form>
    </Modal>
  );
}
