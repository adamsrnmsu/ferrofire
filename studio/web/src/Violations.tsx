import type { Violation } from "./api";
import { fmtViolation, KIND, sortViolations } from "./analyze";

export function Violations({ rep, plot, label = "Violations" }: { rep: { violations: Violation[] }; plot(tags: string[]): void; label?: string }) {
  if (rep.violations.length === 0) return <p className="sub">No violations</p>;
  return (
    <table aria-label={label}>
      <thead><tr><th>Kind</th><th>Element</th><th>Value</th><th>Limit</th><th><span className="sr-only">Plot</span></th></tr></thead>
      <tbody>
        {sortViolations(rep.violations).map((v, i) => (
          <tr key={i} className="bad">
            <td>{KIND[v.kind] ?? v.kind}</td><td>{v.element}</td><td>{fmtViolation(v).value}</td><td>{fmtViolation(v).limit}</td>
            <td><button className="btn" disabled={v.tags.length === 0} onClick={() => plot(v.tags)}>plot</button></td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}
