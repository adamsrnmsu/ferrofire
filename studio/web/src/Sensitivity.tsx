import type { Edit, Screen, Sens } from "./api";
import { flowText, fmtLoading, fmtNum } from "./analyze";

/** The fast DC N-1 screen: one row for each branch outage, estimated from DC factors. */
export function DcScreen({ screen, run }: { screen: Screen; run(edits: Edit[]): void }) {
  return (
    <>
      <p className="sub">Estimates from DC factors and the live AC flows. Check a row with AC before you act on it.</p>
      <table aria-label="DC screen">
        <thead><tr><th>Outage</th><th>Worst estimated loading (%)</th><th>Estimated overloads</th><th><span className="sr-only">Check</span></th></tr></thead>
        <tbody>
          {screen.rows.map((r) => (
            <tr key={r.element} className={r.splits || r.overloads > 0 ? "bad" : ""}>
              <td>{r.element}</td>
              {r.splits ? (
                <td colSpan={2}>Splits the grid</td>
              ) : (
                <>
                  <td>{r.worst ? `${r.worst[0]} ${fmtLoading(r.worst[1])}` : "-"}</td>
                  <td>{r.overloads}</td>
                </>
              )}
              <td><button className="btn" aria-label={`Check ${r.element} out with AC`} onClick={() => run([{ kind: "outage", element: r.element }])}>Check with AC</button></td>
            </tr>
          ))}
        </tbody>
      </table>
    </>
  );
}

const Pairs = ({ label, head, rows }: { label: string; head: string; rows: [string, number][] }) => (
  <table aria-label={label}>
    <thead><tr><th>{head}</th><th>MW per MW</th></tr></thead>
    <tbody>
      {rows.length === 0 ? <tr><td colSpan={2}>None</td></tr> : rows.map(([n, v]) => <tr key={n}><td>{n}</td><td>{fmtNum(v)}</td></tr>)}
    </tbody>
  </table>
);

/** The branch view: what moves the flow of one branch. */
export function BranchSens({ sens, from, to }: { sens: Sens; from: number; to: number }) {
  return (
    <>
      <h3>Sensitivity of {sens.branch}</h3>
      <p className="sub">{flowText(sens, from, to)}</p>
      <Pairs label="Buses" head="Bus" rows={sens.buses} />
      <Pairs label="Generators" head="Generator" rows={sens.gens} />
      <table aria-label="Outages">
        <thead><tr><th>Outage</th><th>Share</th><th>Estimated flow (MW)</th><th>Estimated loading (%)</th></tr></thead>
        <tbody>
          {sens.outages.length === 0 ? <tr><td colSpan={4}>None</td></tr> : sens.outages.map((o) => (
            <tr key={o.element}><td>{o.element}</td><td>{fmtNum(o.lodf)}</td><td>{fmtNum(o.flow_mw, 1)}</td><td>{fmtLoading(o.loading)}</td></tr>
          ))}
        </tbody>
      </table>
    </>
  );
}
