import type { ShortCircuit as Sc } from "./api";
import { fmtNum } from "./analyze";
import { faultAnswer, faultSize } from "./answers";
import { Answer, Fold, Rows, type Marking } from "./Pictures";

const count = (n: number, one: string, many: string) => `${n} ${n === 1 ? one : many}`;

/** The IEC 60909 short circuit currents: the answer, a bar for each bus, and the table (kA when the bus has a base voltage, else per unit). */
export function ShortCircuit({ sc, on }: { sc: Sc; on?: Marking }) {
  const size = faultSize(sc);
  const most = Math.max(0, ...sc.rows.map(size.of));
  const { grid, gens, branches } = sc.assumed;
  const used = [...(grid ? ["grid"] : []), ...(gens.length ? [count(gens.length, "generator", "generators")] : []), ...(branches.length ? [count(branches.length, "branch", "branches")] : [])];
  return (
    <>
      <Answer a={faultAnswer(sc)} />
      <Rows title="Short circuit current at each bus (3-phase)" span={[0, most]} ends={["0", size.text(most)]} on={on} rows={[...sc.rows].sort((a, b) => size.of(b) - size.of(a)).map((r) => ({ name: r.bus, text: size.text(size.of(r)), at: size.of(r) }))} />
      <Fold>
      {sc.zero_seq !== null && <p className="sub">{sc.zero_seq}</p>}
      {used.length > 0 && <p className="sub">Typical values used for: {used.join(", ")}</p>}
      {sc.unreached.length > 0 && <p className="sub">Not connected to the grid: {sc.unreached.join(", ")}</p>}
      <table aria-label="Short circuit">
        <thead><tr><th>Bus</th><th>kV</th><th>3-phase kA</th><th>3-phase MVA</th><th>Line to ground kA</th></tr></thead>
        <tbody>
          {sc.rows.map((r) => (
            <tr key={r.bus}>
              <td>{r.bus}</td>
              <td>{r.kv === null ? "-" : fmtNum(r.kv, 1)}</td>
              <td>{r.ik3_ka === null ? `${fmtNum(r.ik3_pu)} pu` : fmtNum(r.ik3_ka, 2)}</td>
              <td>{fmtNum(r.sk3_mva, 1)}</td>
              <td>{r.ik1_ka !== null ? fmtNum(r.ik1_ka, 2) : r.ik1_pu !== null ? `${fmtNum(r.ik1_pu)} pu` : "-"}</td>
            </tr>
          ))}
        </tbody>
      </table>
      </Fold>
    </>
  );
}
