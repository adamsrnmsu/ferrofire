import { useEffect, useState } from "react";
import type { Binding, OpfMode, OpfResult } from "./api";
import { fmtNum } from "./analyze";
import { atLimit, isAc, LIMIT, opfAnswer } from "./answers";
import { Answer, Fold, Rows, type Marking } from "./Pictures";
import { opfLoading } from "./resultPaint";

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

/** What each generator does in the cheapest dispatch, inside what it can do, with a tick at what it does now. */
function Dispatch({ opf, on }: { opf: OpfResult; on?: Marking }) {
  const now = new Map(opf.now?.gens.map((g) => [g.name, g.pg_mw]));
  const most = Math.max(...opf.gens.map((g) => g.pmax_mw));
  const least = Math.min(0, ...opf.gens.map((g) => g.pmin_mw));
  const change = (d: number) => (Math.abs(d) < 0.05 ? "" : ` (${d > 0 ? "+" : ""}${fmtNum(d, 1)})`);
  return (
    <Rows
      title="What each generator should do"
      span={[least, most]}
      ends={[`${fmtNum(least, 0)} MW`, `${fmtNum(most, 0)} MW`]}
      on={on}
      legend={<><i className="band" />what it can do &nbsp; {opf.now && <><i className="was" />what it does now</>}</>}
      rows={[...opf.gens].sort((a, b) => b.pg_mw - a.pg_mw).map((g) => {
        const was = now.get(g.name);
        return { name: g.name, text: `${fmtNum(g.pg_mw, 1)} MW${was === undefined ? "" : change(g.pg_mw - was)}`, from: Math.max(least, Math.min(0, g.pg_mw)), at: g.pg_mw, band: [g.pmin_mw, g.pmax_mw], was, bad: atLimit(opf, g.name) };
      })}
    />
  );
}

/** The governors never stop fully, so the cost of the same load moves a little from one moment to the next. */
const sameLoad = (a = 0, b = 0) => Math.abs(a - b) <= 1e-3 * Math.abs(b);

/** What it costs now, and by each of the two ways to solve. */
function Costs({ costs }: { costs: [string, string, number | undefined][] }) {
  return (
    <dl className="tiles" aria-label="Costs">
      {costs.map(([name, what, c]) => (
        <div key={name}>
          <dt>{name}</dt>
          <dd>{c === undefined ? "not run yet" : `${fmtNum(c, 2)} $/h`}</dd>
          <dd className="sub">{what}</dd>
        </div>
      ))}
    </dl>
  );
}

/** The OPF view: the answer, the dispatch, the prices and the line loading, and then all the numbers. */
export function Opf({ opf, mode, setMode, busy, run, on }: { opf: OpfResult | undefined; mode: OpfMode; setMode(m: OpfMode): void; busy: boolean; run(): void; on?: Marking }) {
  // the result says which OPF made it: the choice can change after the run
  const ac = opf !== undefined && isAc(opf);
  // the last cost of each way, to put them side by side; a run at another load starts again
  const [last, setLast] = useState<{ dc?: number; ac?: number; now?: number }>({});
  useEffect(() => {
    if (opf) setLast((p) => ({ ...(sameLoad(p.now, opf.now?.cost) && p), now: opf.now?.cost, [ac ? "ac" : "dc"]: opf.cost }));
  }, [opf, ac]);
  const lmp = opf?.buses.map((b) => b.lmp) ?? [];
  const [lo, hi] = [Math.min(...lmp), Math.max(...lmp)];
  const load = (b: OpfResult["branches"][number]) => opfLoading(b) ?? -1;
  return (
    <>
      <div role="radiogroup" aria-label="OPF model" className="sub">
        {MODES.map(([k, label]) => (
          <label key={k}>
            <input type="radio" name="opf-mode" checked={mode === k} onChange={() => setMode(k)} /> {label}{" "}
          </label>
        ))}
        {mode === "dc" ? "(DC is quick: no losses, no voltages.)" : "(AC is complete: losses, reactive power and voltages.)"}
      </div>
      <p>
        <button className="btn" disabled={busy} onClick={run}>Run OPF</button>
        {opf === undefined && <span className="sub"> Run the OPF to see the cheapest dispatch.</span>}
      </p>
      {opf && (
        <>
          <Answer a={opfAnswer(opf)} />
          {opf.unreached.length > 0 && <p className="sub">Not connected to the grid: {opf.unreached.join(", ")}</p>}
          <Costs costs={[["Now", "as it runs", opf.now?.cost], ["DC", "no losses", last.dc], ["AC", "with losses", last.ac]]} />
          <Dispatch opf={opf} on={on} />
          {hi - lo >= 0.005 && (
            <Rows title="What one more MW costs at each bus" dots span={[lo, hi]} ends={[`${fmtNum(lo, 2)} $/MWh`, `${fmtNum(hi, 2)} $/MWh`]} on={on}
              rows={[...opf.buses].sort((a, b) => b.lmp - a.lmp).map((b) => ({ name: b.name, text: `${fmtNum(b.lmp, 2)} $/MWh`, at: b.lmp, bad: atLimit(opf, b.name) }))} />
          )}
          <Rows title="How full each line gets" hue="warm" span={[0, 100]} ends={["0 %", ""]} line={{ at: 100, name: "100 %" }} on={on}
            rows={[...opf.branches].sort((a, b) => load(b) - load(a)).map((b) => ({ name: b.name, text: opfLoading(b) === null ? `${fmtNum(b.pf_mw, 1)} MW, no limit` : `${load(b).toFixed(0)} %`, at: opfLoading(b), bad: atLimit(opf, b.name) }))} />
          <Fold>
          <p className="sub">Total cost: {fmtNum(opf.cost, 2)} $/h. Solved in {opf.iterations} {opf.iterations === 1 ? "iteration" : "iterations"}.</p>
          <p className="sub">{ac ? `AC OPF: losses, reactive power and voltage limits. Branch losses ${fmtNum(opf.branches.reduce((s, b) => s + b.pf_mw + b.pt_mw!, 0), 2)} MW.` : "DC OPF: no losses, no reactive power, no voltage limits."}</p>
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
          </Fold>
        </>
      )}
    </>
  );
}
