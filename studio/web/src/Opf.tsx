import type { Binding, OpfResult } from "./api";
import { fmtNum } from "./analyze";

const LIMIT: Record<Binding["limit"], string> = { pmin: "Pmin", pmax: "Pmax", flow_from: "Flow from", flow_to: "Flow to", ang_min: "Angle min", ang_max: "Angle max" };

/** The OPF view: the total cost, the dispatch, the price at each bus and the limits that bind. */
export function Opf({ opf, busy, run }: { opf: OpfResult | undefined; busy: boolean; run(): void }) {
  return (
    <>
      <p>
        <button className="btn" disabled={busy} onClick={run}>Run OPF</button>
        {opf === undefined && <span className="sub"> Run the OPF to see the cheapest dispatch.</span>}
      </p>
      {opf && (
        <>
          <p className="sub">Total cost: {fmtNum(opf.cost, 2)} $/h. Solved in {opf.iterations} {opf.iterations === 1 ? "iteration" : "iterations"}.</p>
          <p className="sub">DC OPF: no losses, no reactive power, no voltage limits.</p>
          {opf.unreached.length > 0 && <p className="sub">Not connected to the grid: {opf.unreached.join(", ")}</p>}
          <table aria-label="Dispatch">
            <thead><tr><th>Generator</th><th>Bus</th><th>Pg (MW)</th><th>Pmin (MW)</th><th>Pmax (MW)</th><th>Limit</th></tr></thead>
            <tbody>
              {opf.gens.map((g) => (
                <tr key={g.name}>
                  <td>{g.name}</td><td>{g.bus}</td><td>{fmtNum(g.pg_mw, 1)}</td><td>{fmtNum(g.pmin_mw, 1)}</td><td>{fmtNum(g.pmax_mw, 1)}</td>
                  <td>{opf.binding.filter((b) => b.name === g.name).map((b) => LIMIT[b.limit]).join(", ")}</td>
                </tr>
              ))}
            </tbody>
          </table>
          <table aria-label="Prices">
            <thead><tr><th>Bus</th><th>Price ($/MWh)</th><th>Angle (deg)</th></tr></thead>
            <tbody>
              {opf.buses.map((b) => <tr key={b.name}><td>{b.name}</td><td>{fmtNum(b.lmp, 2)}</td><td>{fmtNum(b.va_deg, 2)}</td></tr>)}
            </tbody>
          </table>
          {opf.binding.length === 0 ? (
            <p className="sub">No limit binds.</p>
          ) : (
            <table aria-label="Binding limits">
              <thead><tr><th>Element</th><th>Limit</th><th>Price of the limit</th></tr></thead>
              <tbody>
                {opf.binding.map((b) => <tr key={`${b.name}-${b.limit}`}><td>{b.name}</td><td>{LIMIT[b.limit]}</td><td>{fmtNum(b.mu, 2)}{b.limit.startsWith("ang") ? " $/h per degree" : " $/MWh"}</td></tr>)}
              </tbody>
            </table>
          )}
        </>
      )}
    </>
  );
}
