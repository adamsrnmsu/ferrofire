import type { ShortCircuit as Sc } from "./api";
import { fmtNum } from "./analyze";

const count = (n: number, one: string, many: string) => `${n} ${n === 1 ? one : many}`;

/** The IEC 60909 short circuit table: one row for each bus, kA when the bus has a base voltage, else per unit. */
export function ShortCircuit({ sc }: { sc: Sc }) {
  const { grid, gens, branches } = sc.assumed;
  const used = [...(grid ? ["grid"] : []), ...(gens.length ? [count(gens.length, "generator", "generators")] : []), ...(branches.length ? [count(branches.length, "branch", "branches")] : [])];
  return (
    <>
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
    </>
  );
}
