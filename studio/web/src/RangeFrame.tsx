import { useEffect, useRef, useState, type ReactNode } from "react";

const KEY = "ff.rangePanel.width";
const MIN = 320;
const DEFAULT = 380;
const STEP = 24;
const maxWidth = () => Math.floor(window.innerWidth * 0.7);
const clamp = (w: number) => Math.max(MIN, Math.min(maxWidth(), Math.round(w)));

// a browser can refuse storage (private mode, policy): the panel then keeps its width for the visit only
function store<T>(f: () => T): T | undefined {
  try {
    return f();
  } catch {
    return undefined;
  }
}

function saved(): number {
  const n = Number(store(() => localStorage.getItem(KEY)));
  return clamp(n > 0 ? n : DEFAULT);
}

type Mode = "normal" | "expanded" | "collapsed";

/** The side panel: a handle to resize it, Expand and Collapse. On a phone it is a bottom sheet (see theme.css). A new `show` number
 *  opens a collapsed panel. */
export function RangeFrame({ children, show = 0 }: { children: ReactNode; show?: number }) {
  const [width, setWidth] = useState(saved);
  const [mode, setMode] = useState<Mode>("normal");
  useEffect(() => {
    if (show) setMode((m) => (m === "collapsed" ? "normal" : m));
  }, [show]);
  const drag = useRef<{ x: number; w: number } | undefined>(undefined);
  useEffect(() => void store(() => localStorage.setItem(KEY, String(width))), [width]);
  const key = (e: React.KeyboardEvent) => {
    const to = { ArrowLeft: width + STEP, ArrowRight: width - STEP, Home: MIN, End: maxWidth() }[e.key];
    if (to === undefined) return;
    e.preventDefault();
    setWidth(clamp(to));
  };
  const style = { "--pw": `${width}px` } as React.CSSProperties;
  if (mode === "collapsed") {
    return (
      <aside className="insp rpanel collapsed" aria-label="Range panel" style={style}>
        <button className="btn" onClick={() => setMode("normal")}>
          Show panel
        </button>
      </aside>
    );
  }
  return (
    <aside className={`insp rpanel ${mode}`} aria-label="Range panel" style={style}>
      <div
        role="separator"
        aria-orientation="vertical"
        aria-label="Resize panel"
        aria-valuemin={MIN}
        aria-valuemax={maxWidth()}
        aria-valuenow={width}
        tabIndex={0}
        className="rhandle"
        onKeyDown={key}
        onPointerDown={(e) => {
          e.currentTarget.setPointerCapture(e.pointerId);
          drag.current = { x: e.clientX, w: width };
        }}
        onPointerMove={(e) => drag.current && setWidth(clamp(drag.current.w + drag.current.x - e.clientX))}
        onPointerUp={() => (drag.current = undefined)}
      />
      <div className="pbar">
        <button className="btn" onClick={() => setMode(mode === "expanded" ? "normal" : "expanded")}>
          {mode === "expanded" ? "Restore panel size" : "Expand panel"}
        </button>
        <button className="btn" onClick={() => setMode("collapsed")}>
          Collapse panel
        </button>
      </div>
      {children}
    </aside>
  );
}
