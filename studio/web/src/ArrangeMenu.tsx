import { useState } from "react";
import type { ArrangeReq } from "./api";
import { CoordsDialog } from "./CoordsDialog";
import { useStore } from "./store";

const ITEMS: [string, ArrangeReq][] = [
  ["One-line", { layout: "one_line" }],
  ["Layered (left to right)", { layout: "layered", direction: "lr" }],
  ["Layered (top to bottom)", { layout: "layered", direction: "tb" }],
  ["Process flow", { layout: "flow" }],
  ["By kind", { layout: "subsystem" }],
  ["Force-directed", { layout: "force" }],
];

/** A header menu opens rightwards from its button; near the right edge of the window, move it left to stay inside. */
export const keepInView = (drop: HTMLDivElement | null) => {
  if (!drop) return;
  drop.style.left = ""; // measure from the CSS place, also when React runs the ref a second time
  drop.style.left = `${Math.min(0, document.documentElement.clientWidth - drop.getBoundingClientRect().right)}px`;
};

/** With two or more blocks picked, only those are arranged; `scope` is the subsystem on show. */
const only = (picked: string[], scope: string | undefined, req: ArrangeReq): ArrangeReq => ({ ...req, ...(picked.length > 1 ? { ids: picked } : {}), ...(scope === undefined ? {} : { in: scope }) });

/** The dialog behind `Geographic...`. The app holds it open: the header remounts the menu when it folds or unfolds. */
export function GeographicDialog({ picked, scope, onClose }: { picked: string[]; scope?: string; onClose(): void }) {
  const { arrange } = useStore();
  return <CoordsDialog onClose={onClose} onArrange={(coords) => void arrange(only(picked, scope, { layout: "geographic", coords }))} />;
}

/** The Arrange menu and the Show kinds toggle. */
export function ArrangeMenu({ picked, scope, kinds, onKinds, onGeographic }: { picked: string[]; scope?: string; kinds: boolean; onKinds(on: boolean): void; onGeographic(): void }) {
  const { arrange } = useStore();
  const [menu, setMenu] = useState(false);
  const go = (req: ArrangeReq) => {
    setMenu(false);
    void arrange(only(picked, scope, req));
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
        <button className="btn" data-opens="coords" aria-haspopup="menu" aria-expanded={menu} onClick={() => setMenu(!menu)}>
          {picked.length > 1 ? "Arrange selection" : "Arrange"} ▾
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
                onGeographic();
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
      <button className="btn" aria-pressed={kinds} title="Draw a frame round the blocks of each kind: power, water, controls" onClick={() => onKinds(!kinds)}>
        Show kinds
      </button>
    </>
  );
}
