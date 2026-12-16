import { useState } from "react";

export type Coords = Record<string, [number, number]>;

/** `id, x, y` per line, commas or spaces between (a bus number works as an id); blank lines are skipped. */
export function parseCoords(text: string): { coords: Coords } | { error: string } {
  const coords = new Map<string, [number, number]>(); // not a plain object: an id may be `__proto__`
  const lines = text.split("\n");
  for (const [i, raw] of lines.entries()) {
    const line = raw.trim().replace(/[\s,]+$/, "");
    if (line === "") continue;
    const [id, x, y, ...rest] = line.split(/[\s,]+/);
    if (!id || x === undefined || y === undefined || rest.length) return { error: `line ${i + 1}: expected \`id x y\`` };
    for (const v of [x, y]) if (!Number.isFinite(Number(v))) return { error: `line ${i + 1}: ${v} is not a number` };
    coords.set(id, [Number(x), Number(y)]);
  }
  return coords.size ? { coords: Object.fromEntries(coords) } : { error: "no coordinates" };
}

/** The coordinates a geographic arrange needs, pasted as text. */
export function CoordsDialog({ onClose, onArrange }: { onClose(): void; onArrange(c: Coords): void }) {
  const [text, setText] = useState("");
  const [error, setError] = useState<string>();
  const go = () => {
    const r = parseCoords(text);
    if ("error" in r) setError(r.error);
    else {
      onArrange(r.coords);
      onClose();
    }
  };
  return (
    <div className="scrim" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <div className="dialog" role="dialog" aria-label="Geographic coordinates">
        <h2>Geographic layout</h2>
        <p className="sub">One block or bus number per line: id, x, y (for example `bus_1, 10, 20` or `650 10 20`).</p>
        <textarea className="paste" aria-label="Coordinates" autoFocus value={text} onChange={(e) => setText(e.target.value)} />
        {error && <div className="err">{error}</div>}
        <div className="acts">
          <button className="btn" onClick={onClose}>
            Cancel
          </button>
          <button className="btn pri" onClick={go}>
            Arrange
          </button>
        </div>
      </div>
    </div>
  );
}
