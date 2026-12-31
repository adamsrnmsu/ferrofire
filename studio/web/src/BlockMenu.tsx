import { createContext, useEffect, useLayoutEffect, useRef, useState } from "react";
import type { Block, Diagram, Op, Program, Subsystem, Wire } from "./api";
import { around, drawn, freePorts, insideOf } from "./boxes";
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
 *  `boxes` are copied with the blocks that are in them, which keep their place there; what is in none of them goes on the canvas of `scope`.
 *  A paste also passes the diagram it lands in (`into`) and the copied `wires`, and a breaker then follows its copied line. */
export function duplicateOps(blocks: Block[], ids: string[], at: (id: string) => [number, number], step: number, programs: Record<string, Program> = {}, into: { blocks: Block[]; programs?: Record<string, Program>; subsystems?: Subsystem[] } = { blocks, programs }, wires?: Wire[], boxes: Subsystem[] = [], scope?: string): Op[] {
  const taken = new Set([...into.blocks, ...(into.subsystems ?? [])].map((b) => b.id));
  const names = new Set(Object.keys(into.programs ?? {}));
  const src = blocks.filter((b) => ids.includes(b.id));
  const copies = new Map(
    [...boxes, ...src].map((b) => {
      const id = freshId(b.id, taken);
      taken.add(id);
      return [b.id, id];
    }),
  );
  const titles = new Set((into.subsystems ?? []).map((s) => s.title));
  // where a copy goes: in the copy of its box, at the same place, or on the canvas
  const put = (b: Block | Subsystem): { in?: string; at?: [number, number] } => {
    const box = boxes.some((s) => s.id === b.in) ? copies.get(b.in!) : undefined;
    if (box !== undefined) return { in: box, ...(b.at ? { at: b.at } : {}) };
    const [x, y] = at(b.id);
    return { ...(scope === undefined ? {} : { in: scope }), at: [x + step, y + step] };
  };
  // a box is made before what is in it
  const make = (parent?: string): Op[] =>
    boxes
      .filter((s) => s.in === parent)
      .flatMap((s) => {
        let title = s.title;
        while (title !== undefined && titles.has(title)) title = freshId(/\d$/.test(title) ? title : `${title} 1`, new Set());
        titles.add(title);
        return [{ op: "make_subsystem", id: copies.get(s.id)!, ...(title === undefined ? {} : { title }), ids: [], ...put(s) }, ...make(s.id)];
      });
  const ops = src.flatMap((b): Op[] => {
    const id = copies.get(b.id)!;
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
    const add: Op = { op: "add_block", id, type: b.type, ...(params ? { params } : {}), ...put(b) };
    return [...pre, add, ...(b.disabled ? [{ op: "set_disabled", id, disabled: true } as const] : [])];
  });
  const end = (e: string) => e.replace(/^[^.]*/, (id) => copies.get(id)!);
  return [...make(), ...ops, ...(wires ?? []).map((w): Op => ({ op: "connect", from: end(w.from), to: end(w.to) }))];
}

/** What Copy keeps: the picked blocks where they sit, the wires between them and the programs of their plcs. */
export interface Clip {
  blocks: Block[];
  wires: Wire[];
  programs: Record<string, Program>;
  /** the picked boxes and those in them */
  boxes?: Subsystem[];
}

/** The app's own clipboard: it lives with the tab, so it survives opening another diagram. */
export const clipboard: { current?: Clip } = {};

export function copyClip(d: Diagram, ids: string[], at: (id: string) => [number, number]): Clip {
  const all = new Set([...ids, ...ids.flatMap((id) => insideOf(d, id))]);
  const inside = (end: string) => all.has(end.split(".")[0]!);
  // what was picked loses its box and gets the place it is drawn at; the rest stays as it is, in its box
  const kept = <T extends Block | Subsystem>(b: T): T => {
    if (!ids.includes(b.id)) return b;
    const { in: _, ...rest } = b;
    return { ...rest, at: at(b.id) } as T;
  };
  const boxes = (d.subsystems ?? []).filter((s) => ids.includes(s.id) || around(d, s.in).some((x) => ids.includes(x.id))).map(kept);
  return structuredClone({
    blocks: d.blocks.filter((b) => all.has(b.id)).map(kept),
    wires: d.wires.filter((w) => inside(w.from) && inside(w.to)),
    programs: d.programs ?? {},
    ...(boxes.length ? { boxes } : {}),
  });
}

/** The clip added to `d`, its top-left block at `to`, the others where they were beside it. */
export function pasteOps(clip: Clip, d: Diagram, to: [number, number], scope?: string): Op[] {
  // a block with a box went into the clip inside a picked box, and moves with it
  const picked = [...clip.blocks, ...(clip.boxes ?? [])].filter((b) => b.in === undefined);
  const at = new Map(picked.map((b) => [b.id, b.at!]));
  const left = Math.min(...picked.map((b) => b.at![0]));
  const top = Math.min(...picked.map((b) => b.at![1]));
  const here = new Set(drawn(d, scope).map((b) => String(b.at)));
  let [dx, dy] = [to[0] - left, to[1] - top];
  // a second paste at the same spot steps aside instead of hiding the first
  while (picked.some((b) => here.has(String([b.at![0] + dx, b.at![1] + dy])))) [dx, dy] = [dx + 30, dy + 30];
  const place = (id: string): [number, number] => [at.get(id)![0] + dx, at.get(id)![1] + dy];
  return duplicateOps(clip.blocks, clip.blocks.map((b) => b.id), place, 0, clip.programs, d, clip.wires, clip.boxes, scope);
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
  /** put the picked in a new subsystem */
  onGroup(): void;
  /** take the picked subsystem away and keep what is in it */
  onUngroup(): void;
  onRename(): void;
  onCopy(): void;
  onPaste(): void;
  /** every picked block is disabled, so the item enables them */
  off: boolean;
  onDisable(): void;
}

/** The right-click menu of a block (or of several picked together: then only what acts on all of them), or with no `ids` of the empty canvas. */
export function BlockMenu({ x, y, ids, types, onClose, onEdit, onLadder, onInside, onDuplicate, onDelete, onGroup, onUngroup, onRename, onCopy, onPaste, off, onDisable }: Props) {
  const ref = useRef<HTMLDivElement>(null);
  const one = ids.length === 1;
  const box = one && types[0] === "subsystem";
  type Item = [label: string, run: () => void, key?: string];
  const only = (show: boolean, item: Item): Item[] => (show ? [item] : []);
  const items: Item[] =
    ids.length === 0
      ? [["Paste", onPaste, `${MOD}V`]]
      : [
          ...only(box || (one && types[0] === "feeder"), ["Look inside", onInside]),
          ...only(one && !box, ["Edit parameters", onEdit]),
          ...only(one && types[0] === "plc", ["Edit ladder", onLadder]),
          ["Duplicate", onDuplicate],
          ...only(one, ["Rename", onRename]),
          ["Copy", onCopy, `${MOD}C`],
          ...only(one, ["Copy id", () => void navigator.clipboard?.writeText(ids[0]!)]),
          ["Make a subsystem", onGroup],
          ...only(box, ["Take the box away", onUngroup]),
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

/** Asks for a name. `onSave` reports a refusal through `refuse`, else it closes this. */
export function NameDialog({ heading, label, value = "", hint, action, onClose, onSave }: { heading: string; label: string; value?: string; hint?: string; action: string; onClose(): void; onSave(to: string, refuse: (why: string) => void): void }) {
  const [to, setTo] = useState(value);
  const [error, setError] = useState<string>();
  return (
    <Modal label={heading} onClose={onClose}>
      <form
        onSubmit={(e) => {
          e.preventDefault();
          if (value && to === value) onClose();
          else onSave(to, setError);
        }}
      >
        <h2>{heading}</h2>
        {hint && <p className="sub">{hint}</p>}
        <input className="sel" aria-label={label} autoFocus onFocus={(e) => e.target.select()} value={to} onChange={(e) => setTo(e.target.value)} />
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
            {action}
          </button>
        </div>
      </form>
    </Modal>
  );
}

/** Asks which port in a box a wire goes to. */
export function PortDialog({ title, ports, onClose, onPick }: { title: string; ports: ReturnType<typeof freePorts>; onClose(): void; onPick(end: string): void }) {
  const [find, setFind] = useState("");
  const shown = ports.filter((p) => p.end.includes(find.trim().toLowerCase()));
  return (
    <Modal label={`A port in ${title}`} onClose={onClose}>
      <h2>Which port in {title}?</h2>
      <input className="sel" aria-label="Filter ports" placeholder="Filter ports" autoFocus value={find} onChange={(e) => setFind(e.target.value)} />
      <div className="portlist">
        {shown.map((p) => (
          <button key={p.end} type="button" className="btn" onClick={() => onPick(p.end)}>
            {p.end} <span className="sub">{p.dir.toLowerCase()}</span>
          </button>
        ))}
        {shown.length === 0 && <p className="sub">{ports.length ? "No port matches." : "No free port in there fits this wire."}</p>}
      </div>
      <div className="acts">
        <button type="button" className="btn" onClick={onClose}>
          Cancel
        </button>
      </div>
    </Modal>
  );
}
