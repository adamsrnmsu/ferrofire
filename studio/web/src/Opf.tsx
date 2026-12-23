import type { Binding, OpfMode, OpfResult } from "./api";
import { fmtNum } from "./analyze";

const LIMIT: Record<Binding["limit"], string> = { pmin: "Pmin", pmax: "Pmax", qmin: "Qmin", qmax: "Qmax", vmin: "Vmin", vmax: "Vmax", flow_from: "Flow from", flow_to: "Flow to", ang_min: "Angle min", ang_max: "Angle max" };
const MODES: [OpfMode, string][] = [["dc", "DC"], ["ac", "AC"]];

/** The unit of the price of a limit. A flow limit is in MW for DC and in MVA for AC. */
function unit(limit: Binding["limit"], ac: boolean): string {
  if (limit.startsWith("ang")) return "$/h per degree";
  if (limit.startsWith("v")) return "$/h per pu";
  if (limit.startsWith("q")) return "$/MVArh";
  return ac && limit.startsWith("flow") ? "$/MVAh" : "$/MWh";
}
/** A value that rounds to zero prints with no sign: the solver noise can be on either side. */
const noSign = (x: number, d: number) => fmtNum(x, d).replace(/^-(?=[0.]+$)/, "");
/** A Q limit of `null` is no limit. */
const q = (x: number | null | undefined) => (x == null ? "-" : fmtNum(x, 1));

/** The OPF view: the total cost, the dispatch, the price at each bus and the limits that bind. */
export function Opf({ opf, mode, setMode, busy, run }: { opf: OpfResult | undefined; mode: OpfMode; setMode(m: OpfMode): void; busy: boolean; run(): void }) {
  // the result says which OPF made it: the choice can change after the run
  const ac = opf?.buses[0]?.vm_pu !== undefined;
  return (
    <>
      <div role="radiogroup" aria-label="OPF model" className="sub">
        {MODES.map(([k, label]) => (
          <label key={k}>
            <input type="radio" name="opf-mode" checked={mode === k} onChange={() => setMode(k)} /> {label}{" "}
          </label>
        ))}
      </div>
      <p>
        <button className="btn" disabled={busy} onClick={run}>Run OPF</button>
        {opf === undefined && <span className="sub"> Run the OPF to see the cheapest dispatch.</span>}
      </p>
      {opf && (
        <>
          <p className="sub">Total cost: {fmtNum(opf.cost, 2)} $/h. Solved in {opf.iterations} {opf.iterations === 1 ? "iteration" : "iterations"}.</p>
          <p className="sub">{ac ? `AC OPF: losses, reactive power and voltage limits. Branch losses ${fmtNum(opf.branches.reduce((s, b) => s + b.pf_mw + b.pt_mw!, 0), 2)} MW.` : "DC OPF: no losses, no reactive power, no voltage limits."}</p>
          {opf.unreached.length > 0 && <p className="sub">Not connected to the grid: {opf.unreached.join(", ")}</p>}
          <table aria-label="Dispatch">
            <thead><tr><th>Generator</th><th>Bus</th><th>Pg (MW)</th>{ac && <th>Qg (MVAr)</th>}<th>Pmin (MW)</th><th>Pmax (MW)</th>{ac && <><th>Qmin (MVAr)</th><th>Qmax (MVAr)</th></>}<th>Limit</th></tr></thead>
            <tbody>
              {opf.gens.map((g) => (
                <tr key={g.name}>
                  <td>{g.name}</td><td>{g.bus}</td><td>{fmtNum(g.pg_mw, 1)}</td>{ac && <td>{noSign(g.qg_mvar!, 1)}</td>}<td>{fmtNum(g.pmin_mw, 1)}</td><td>{fmtNum(g.pmax_mw, 1)}</td>
                  {ac && <><td>{q(g.qmin_mvar)}</td><td>{q(g.qmax_mvar)}</td></>}
                  <td>{opf.binding.filter((b) => b.name === g.name).map((b) => LIMIT[b.limit]).join(", ")}</td>
                </tr>
              ))}
            </tbody>
          </table>
          <table aria-label="Prices">
            <thead><tr><th>Bus</th><th>Price ($/MWh)</th>{ac && <><th>Reactive price ($/MVArh)</th><th>V (pu)</th></>}<th>Angle (deg)</th></tr></thead>
            <tbody>
              {opf.buses.map((b) => (
                <tr key={b.name}><td>{b.name}</td><td>{fmtNum(b.lmp, 2)}</td>{ac && <><td>{noSign(b.lmp_q!, 2)}</td><td>{fmtNum(b.vm_pu!)}</td></>}<td>{fmtNum(b.va_deg, 2)}</td></tr>
              ))}
            </tbody>
          </table>
          {opf.binding.length === 0 ? (
            <p className="sub">No limit binds.</p>
          ) : (
            <table aria-label="Binding limits">
              <thead><tr><th>Element</th><th>Limit</th><th>Price of the limit</th></tr></thead>
              <tbody>
                {opf.binding.map((b) => <tr key={`${b.name}-${b.limit}`}><td>{b.name}</td><td>{LIMIT[b.limit]}</td><td>{fmtNum(b.mu, 2)} {unit(b.limit, ac)}</td></tr>)}
              </tbody>
            </table>
          )}
        </>
      )}
    </>
  );
}
