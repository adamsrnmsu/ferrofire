import type { RunEvent } from "./api";
import { sig } from "./live";
import { useStore } from "./store";

/** The tags or ports each part of the picture reads, the first that the run has. Both bundled locks have the same size: 300 m
 *  long, with the lower gate at 100 m and the upper one at 200 m. */
const PARTS = {
  lower: ["lowerwater.height", "lower_pool.head"],
  chamber: ["lock.height", "chamber.level"],
  upper: ["upperwater.height", "upper_pool.level"],
  lowerGate: ["lowergate.open", "lower_gate.position"],
  upperGate: ["uppergate.open", "upper_gate.position"],
  emptyValve: ["lowervalve.open", "empty_valve.position"],
  fillValve: ["uppervalve.open", "fill_valve.position"],
  boat: ["boat.location", "vessel.x"],
  heading: ["boat.direction", "vessel.dir"],
} as const;
type Part = keyof typeof PARTS;
export type Lock = Record<Exclude<Part, "emptyValve" | "fillValve">, number> & { emptyValve?: number; fillValve?: number };

/** The lock of a run, when it has one. A lesson's lock can be without its valves. */
export function lockOf(run: Pick<RunEvent, "values" | "ports">): Lock | undefined {
  const read = (p: Part) => PARTS[p].map((n) => run.values[n] ?? run.ports[n]).find((v) => v !== undefined);
  const lock = Object.fromEntries(Object.keys(PARTS).map((p) => [p, read(p as Part)])) as Partial<Lock>;
  const { emptyValve: _, fillValve: __, ...needed } = lock;
  return Object.values(needed).every((v) => v !== undefined) ? (lock as Lock) : undefined;
}

const opening = (x: number) => (x >= 0.99 ? "open" : x <= 0.01 ? "shut" : `${Math.round(x * 100)} % open`);
/** Where the boat is, in words. */
export function boatWords({ boat, heading, lowerGate, upperGate }: Lock): string {
  const up = heading >= 0;
  const held = (at: number, gate: number) => Math.abs(boat - at) < 0.5 && gate < 0.99;
  if (held(100, lowerGate)) return "waits at the lower gate";
  if (held(200, upperGate)) return "waits at the upper gate";
  const place = boat <= 100 ? "in the lower pool" : boat <= 200 ? "in the chamber" : "in the upper pool";
  return `${place}, going ${up ? "up" : "down"}`;
}

const W = 900;
const BED = 158;
const X = (m: number) => 60 + (m * (W - 120)) / 300;
const Y = (level: number) => BED - Math.min(Math.max(level, 0), 18) * 7.2;
const LONG = 32; // m, the boat

/** A side view of a lock that moves with the run: the water, the gates, the valves and the boat. */
export function LockView() {
  const { state } = useStore();
  const l = state.run && lockOf(state.run);
  if (!l) return null;
  const sill = Y(8); // the floor of the upper pool
  const water = (from: number, to: number, level: number, floor: number) => (
    <g className="water">
      <rect x={from} width={to - from} y={Math.min(Y(level), floor)} height={Math.max(0, floor - Y(level))} />
      <line x1={from} x2={to} y1={Y(level)} y2={Y(level)} />
    </g>
  );
  // an open gate is down in the floor
  const gate = (x: number, open: number, name: string) => {
    const h = (BED - Y(17)) * (1 - 0.94 * Math.min(Math.max(open, 0), 1));
    return (
      <g className={open >= 0.99 ? "gate open" : "gate"}>
        <rect x={x - 5} width={10} y={BED - h} height={h} />
        <text x={x} y={16} textAnchor="middle">
          {name}: {opening(open)}
        </text>
      </g>
    );
  };
  const valve = (x: number, open: number | undefined, name: string) =>
    open !== undefined && (
      <g className={open > 0.01 ? "valve on" : "valve"}>
        <path className="pipe" d={`M${x + 46} ${BED + 12}H${x - 46}`} />
        <path d={`M${x - 9} ${BED + 5}v14l18 -14v14z`} />
        <text x={x} y={BED + 34} textAnchor="middle">
          {name}: {opening(open)}
        </text>
      </g>
    );
  const level = (x: number, name: string, v: number) => (
    <text x={x} y={BED + 34} textAnchor="middle" className="level">
      {name} {sig(v, 3)} m
    </text>
  );
  const up = l.heading >= 0;
  const zone = l.boat <= 100 ? l.lower : l.boat <= 200 ? l.chamber : l.upper;
  // the bow is where the model has the boat, so a boat that is held touches the gate
  const bow = X(l.boat);
  const len = X(LONG) - X(0);
  return (
    <details className="lockview" open>
      <summary>
        The lock from the side <span className="sub">The boat {boatWords(l)}</span>
      </summary>
      <svg viewBox={`0 0 ${W} 200`} role="img" aria-label={`Lock: the boat ${boatWords(l)}. Lower pool ${sig(l.lower, 3)} m, chamber ${sig(l.chamber, 3)} m, upper pool ${sig(l.upper, 3)} m.`}>
        <path className="ground" d={`M0 ${BED}H${X(200)}V${sill}H${W}V${BED + 22}H0z`} />
        {water(0, X(100), l.lower, BED)}
        {water(X(100), X(200), l.chamber, BED)}
        {water(X(200), W, l.upper, sill)}
        <g className="boat" style={{ transform: `translate(${bow}px, ${Y(zone)}px)` }}>
          <g transform={up ? undefined : "scale(-1 1)"}>
            <path className="cabin" d={`M${-len + 9} -10v-17h24v17z M${-len + 15} -27v-9h7v9z`} />
            <path className="hull" d={`M-5 -10H${-len}l7 20H-22z`} />
          </g>
        </g>
        {gate(X(100), l.lowerGate, "Lower gate")}
        {gate(X(200), l.upperGate, "Upper gate")}
        {valve(X(100), l.emptyValve, "Empty valve")}
        {valve(X(200), l.fillValve, "Fill valve")}
        {level(X(40), "Lower pool", l.lower)}
        {level(X(150), "Chamber", l.chamber)}
        {level(X(262), "Upper pool", l.upper)}
      </svg>
    </details>
  );
}
