import type { Edit, Screen, Sens } from "./api";
import { flowText, fmtLoading, fmtNum } from "./analyze";
import { adds, screenAnswer, sensAnswer } from "./answers";
import { Answer, Fold, Rows, type Marking } from "./Pictures";

/** The fast DC N-1 screen: one row for each branch outage, estimated from DC factors. */
export function DcScreen({ screen, run, on }: { screen: Screen; run(edits: Edit[]): void; on?: Marking }) {
  const size = (r: Screen["rows"][number]) => (r.splits ? 1e6 : (r.worst?.[1] ?? 0));
  const most = Math.max(100, ...screen.rows.map((r) => r.worst?.[1] ?? 0));
  return (
    <>
      <h3>Fast DC screen</h3>
      <Answer a={screenAnswer(screen)} />
      <Rows title="Fullest line when this part goes out (estimate)" hue="warm" span={[0, most]} ends={["0 %", ""]} line={{ at: 100, name: "100 %" }} on={on}
        rows={[...screen.rows].sort((a, b) => size(b) - size(a)).map((r) => ({ name: r.element, text: r.worst ? fmtLoading(r.worst[1]) : "", at: r.worst?.[1] ?? null, bad: r.splits ? "splits the grid" : r.overloads > 0 ? `on ${r.worst?.[0]}` : undefined }))} />
      <Fold>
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
      </Fold>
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
export function BranchSens({ sens, from, to, on }: { sens: Sens; from: number; to: number; on?: Marking }) {
  const most = Math.max(0, ...sens.buses.map((b) => Math.abs(b[1])));
  return (
    <>
      <h3>Sensitivity of {sens.branch}</h3>
      <Answer a={sensAnswer(sens)} />
      <p className="sub">{flowText(sens, from, to)}</p>
      {sens.buses.length > 0 && (
        <Rows title="What 1 MW more at a bus does to this branch" span={[-most, most]} ends={["takes off", "adds"]} on={on}
          rows={sens.buses.map(([name, v]) => ({ name, text: `${adds(sens, v) < 0 ? "" : "+"}${fmtNum(adds(sens, v), 2)} MW`, at: adds(sens, v), hue: adds(sens, v) < 0 ? "cool" : "warm" }))} />
      )}
      <Fold>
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
      </Fold>
    </>
  );
}
