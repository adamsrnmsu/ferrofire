import type { Edit, Fixes as FixReply } from "./api";
import { fmtLoading, fmtNum, problemText } from "./analyze";

/** The ranked fix lists, one table for each problem. A fix runs on a copy: "Try as scenario" sends it to the Scenarios tab. */
export function Fixes({ reply, title, tryIt, plot }: { reply: FixReply; title: string; tryIt(edits: Edit[]): void; plot(tags: string[]): void }) {
  return (
    <section aria-label={title}>
      <h3>{title}</h3>
      {reply.not_run > 0 && <p className="sub">{reply.not_run} fix searches did not run: the time budget ended.</p>}
      {reply.lists.length === 0 && <p className="sub">There is no problem to fix.</p>}
      {reply.lists.map((l, i) => (
        <div key={i}>
          <p>
            {problemText(l)}{" "}
            {l.problem === "violation" && <button className="btn" disabled={l.violation.tags.length === 0} onClick={() => plot(l.violation.tags)}>plot</button>}
          </p>
          {l.fixes.length === 0 ? (
            <p className="sub">No fix found by these rules.</p>
          ) : (
            <table aria-label={`Fixes for ${problemText(l)}`}>
              <thead><tr><th>Action</th><th>Clears</th><th>Worst V (pu)</th><th>Worst loading (%)</th><th><span className="sr-only">Scenario</span></th></tr></thead>
              <tbody>
                {l.fixes.map((f, j) => (
                  <tr key={j}>
                    <td>{f.action}</td>
                    <td>{f.removes.map((v) => v.element).join(", ") || "-"}</td>
                    <td>{f.worst_vm ? `${f.worst_vm[0]} ${fmtNum(f.worst_vm[1])}` : "-"}</td>
                    <td>{f.worst_loading ? `${f.worst_loading[0]} ${fmtLoading(f.worst_loading[1])}` : "-"}</td>
                    <td><button className="btn" onClick={() => tryIt(f.edits.map((e) => ({ kind: "write", tag: e.tag, value: e.value })))}>Try as scenario</button></td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </div>
      ))}
    </section>
  );
}
