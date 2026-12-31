import { useEffect, useState } from "react";
import { api } from "./api";
import { addOp, fitFirst, fits, groupColor } from "./graph";
import { useStore } from "./store";

export const DRAG_TYPE = "application/x-ff-block";
// the order the mockup shows; a group the editor has not met follows, alphabetically
const ORDER = ["power", "frequency", "ibr", "control", "signal", "water", "industrial"];

/** `from`: the port a wire is being dragged from, else the selected block. Chips that fit it come first. */
export function Palette({ selected, scope, from }: { selected?: string; /** the subsystem on show, where a new block goes */ scope?: string; from?: { block: string; port: string } }) {
  const { state, edit } = useStore();
  const [q, setQ] = useState("");
  const o = state.open;
  const sel = from ?? (selected ? { block: selected } : undefined);
  const type = sel && o?.diagram.blocks.find((b) => b.id === sel.block)?.type;
  const port = from?.port;
  const [next, setNext] = useState<string[]>([]);
  // what people wire after this block, from the shipped templates and lessons
  useEffect(() => {
    let live = true;
    setNext([]);
    if (type)
      api<{ suggestions: { to: string }[] }>("GET", `/api/suggest?type=${encodeURIComponent(type)}${port ? `&port=${encodeURIComponent(port)}` : ""}`)
        .then((r) => live && setNext(r.suggestions.map((x) => x.to.split(".")[0]!)))
        .catch(() => {});
    return () => {
      live = false;
    };
  }, [type, port]);
  const fit = (b: (typeof state.registry)[number]) => !!sel && !!o && (next.includes(b.name) || fits(sel, o.ports, b));
  // what the chip shows is what the search matches
  const norm = (s: string) => s.toLowerCase().replaceAll("_", " ");
  const want = norm(q.trim());
  const groups = new Map<string, typeof state.registry>();
  for (const b of state.registry) {
    if (want && !norm(b.name).includes(want) && !norm(b.doc).includes(want)) continue;
    groups.set(b.group, [...(groups.get(b.group) ?? []), b]);
  }
  const rank = (g: string) => (ORDER.includes(g) ? ORDER.indexOf(g) : ORDER.length);
  const names = [...groups.keys()].sort((a, b) => rank(a) - rank(b) || a.localeCompare(b));
  return (
    <aside className="pal" aria-label="Block palette">
      <input className="search" aria-label="Search blocks" placeholder="Search blocks…" value={q} onChange={(e) => setQ(e.target.value)} />
      {names.map((g) => (
        <section key={g}>
          <div className="grp">{g}</div>
          {fitFirst(groups.get(g)!, fit).map((b) => (
            <button
              key={b.name}
              className={fit(b) ? "chip fit" : "chip"}
              onClick={() => {
                // ponytail: cascades from the corner; the viewport centre needs the canvas's flow instance
                const o = state.open;
                if (o) void edit([addOp(o.diagram, b.name, [40 + (o.diagram.blocks.length % 8) * 30, 40 + (o.diagram.blocks.length % 8) * 30], scope)]);
              }}
              title={next.includes(b.name) ? `${b.doc} (often wired next)` : b.doc}
              style={{ "--c": groupColor(b.group) } as React.CSSProperties}
              draggable
              onDragStart={(e) => {
                e.dataTransfer.setData(DRAG_TYPE, b.name);
                e.dataTransfer.effectAllowed = "copy";
              }}
            >
              {b.name.replaceAll("_", " ")}
            </button>
          ))}
        </section>
      ))}
      {names.length === 0 && <div className="sub">No block matches.</div>}
    </aside>
  );
}
