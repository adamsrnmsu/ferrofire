import { useState } from "react";
import type { PvCurve, QvCurve } from "./api";
import { Plot } from "./PlotChart";

/** The load buses with the lowest voltage at the last point of the curve, weakest first. */
export function weakestBuses(pv: PvCurve, n = 6): { name: string; vm: number[] }[] {
  const last = pv.vm[pv.vm.length - 1] ?? [];
  return pv.buses
    .map((b, i) => ({ name: b.name, load: b.load_bus, last: last[i] ?? 0, vm: pv.vm.map((p) => p[i] ?? NaN) }))
    .filter((b) => b.load)
    .sort((a, b) => a.last - b.last)
    .slice(0, n);
}

/** The Stability view: the PV curve (load margin) and the QV curve of one load bus. */
export function Stability({ pv, qv, busy, runPv, runQv }: { pv: PvCurve | undefined; qv: QvCurve | undefined; busy: boolean; runPv(): void; runQv(bus: string): void }) {
  const buses = pv ? weakestBuses(pv, pv.buses.length).map((b) => b.name) : [];
  const [pick, setPick] = useState<string>();
  const bus = pick !== undefined && buses.includes(pick) ? pick : buses[0];
  return (
    <>
      <p>
        <button className="btn" disabled={busy} onClick={runPv}>PV curve</button>{" "}
        <label className="sub">
          Bus{" "}
          <select aria-label="QV bus" value={bus ?? ""} disabled={pv === undefined} onChange={(e) => setPick(e.target.value)}>
            {buses.map((b) => <option key={b} value={b}>{b}</option>)}
          </select>
        </label>{" "}
        <button className="btn" disabled={busy || bus === undefined} onClick={() => bus !== undefined && runQv(bus)}>QV curve</button>
        {pv === undefined && <span className="sub"> Run the PV curve first.</span>}
      </p>
      {pv && (
        <>
          <p className="sub">
            Load can grow by {pv.nose ? "" : "at least "}{pv.margin_mw.toFixed(0)} MW ({(pv.max_lam * 100).toFixed(0)} percent){pv.nose ? " before the voltage collapses" : ""}.
            {pv.weakest !== null && ` The weakest bus is ${pv.weakest}.`}
          </p>
          <p className="sub">Generator limits are not used. The real margin can be smaller.</p>
          {pv.stop !== null && <p className="sub">{pv.stop}</p>}
          {pv.unreached.length > 0 && <p className="sub">Not connected to the grid: {pv.unreached.join(", ")}</p>}
          <Plot title="PV curve" unit="V (pu)" xLabel="load (MW)" t={pv.load_mw} lines={weakestBuses(pv).map((b) => ({ name: b.name, y: b.vm }))} />
        </>
      )}
      {qv && qv.bus === bus && (
        <>
          <p className="sub">
            {qv.q_min_mvar <= -0.05 ? `${qv.bus} can take ${(-qv.q_min_mvar).toFixed(1)} MVAr more reactive load before the voltage collapses.` : `${qv.bus} has no reactive power margin.`}
          </p>
          {!qv.min_found && <p className="sub">The sweep stopped before the lowest point of the curve. The real margin can be larger.</p>}
          {qv.stop !== null && <p className="sub">{qv.stop}</p>}
          <Plot title={`QV curve of ${qv.bus}`} unit="Q (MVAr)" xLabel="V (pu)" t={qv.v} lines={[{ name: qv.bus, y: qv.q_mvar }]} />
        </>
      )}
    </>
  );
}
