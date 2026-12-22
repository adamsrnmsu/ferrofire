import { useState } from "react";
import type { ArrangeReq } from "./api";
import { CoordsDialog } from "./CoordsDialog";
import { useStore } from "./store";

const ITEMS: [string, ArrangeReq][] = [
  ["One-line", { layout: "one_line" }],
  ["Layered (left to right)", { layout: "layered", direction: "lr" }],
  ["Layered (top to bottom)", { layout: "layered", direction: "tb" }],
  ["Process flow", { layout: "flow" }],
  ["By subsystem", { layout: "subsystem" }],
  ["Force-directed", { layout: "force" }],
];

/** A header menu opens rightwards from its button; near the right edge of the window, move it left to stay inside. */
export const keepInView = (drop: HTMLDivElement | null) => {
  if (!drop) return;
  drop.style.left = ""; // measure from the CSS place, also when React runs the ref a second time
  drop.style.left = `${Math.min(0, document.documentElement.clientWidth - drop.getBoundingClientRect().right)}px`;
};

/** The Arrange menu and the Show subsystems toggle. With two or more blocks picked, only those are arranged. */
export function ArrangeMenu({ picked, subsystems, onSubsystems }: { picked: string[]; subsystems: boolean; onSubsystems(on: boolean): void }) {
  const { arrange } = useStore();
  const [menu, setMenu] = useState(false);
  const [coords, setCoords] = useState(false);
  const ids = picked.length > 1 ? picked : undefined;
  const go = (req: ArrangeReq) => {
    setMenu(false);
    void arrange(ids ? { ...req, ids } : req);
  };
  return (
    <>
      <span
        className="menu"
        onKeyDown={(e) => {
          if (e.key !== "Escape" || !menu) return;
          setMenu(false);
          e.currentTarget.querySelector("button")?.focus();
        }}
      >
        <button className="btn" aria-haspopup="menu" aria-expanded={menu} onClick={() => setMenu(!menu)}>
          {ids ? "Arrange selection" : "Arrange"} ▾
        </button>
        {menu && (
          <div ref={keepInView} className="drop" role="menu">
            {ITEMS.slice(0, 4).map(([label, req]) => (
              <button key={label} role="menuitem" className="btn" onClick={() => go(req)}>
                {label}
              </button>
            ))}
            <button
              role="menuitem"
              className="btn"
              onClick={() => {
                setMenu(false);
                setCoords(true);
              }}
            >
              Geographic...
            </button>
            {ITEMS.slice(4).map(([label, req]) => (
              <button key={label} role="menuitem" className="btn" onClick={() => go(req)}>
                {label}
              </button>
            ))}
          </div>
        )}
      </span>
      <button className="btn" aria-pressed={subsystems} onClick={() => onSubsystems(!subsystems)}>
        Show subsystems
      </button>
      {coords && <CoordsDialog onClose={() => setCoords(false)} onArrange={(c) => go({ layout: "geographic", coords: c })} />}
    </>
  );
}
