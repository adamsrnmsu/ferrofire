import { useEffect, useRef, useState } from "react";
import { analyzePower, ApiError, type NMinus1, type PowerReport } from "./api";
import { busLabel, failBanner, fmtLoading, fmtNum, fmtViolation, outageBad, worstFirst } from "./analyze";
import { say, useStore } from "./store";

const SUBS = ["Buses", "Branches", "Violations", "N-1"] as const;
type Sub = (typeof SUBS)[number];
const KIND: Record<string, string> = { low_voltage: "low voltage", high_voltage: "high voltage", thermal: "thermal", q_limit: "Q limit" };

/** The Analyze panel: one tab, Power. It solves the live run's case when it opens. */
export function AnalyzePanel({ name, onClose }: { name: string; onClose(): void }) {
  const { dispatch } = useStore();
  const [sub, setSub] = useState<Sub>("Buses");
  const [rep, setRep] = useState<PowerReport>();
  const [n1, setN1] = useState<NMinus1>();
  const [err, setErr] = useState<string>();
  const [busy, setBusy] = useState(false);
  const seq = useRef(0);
  const go = async (withN1: boolean) => {
    const my = ++seq.current;
    setBusy(true);
    try {
      const r = await analyzePower(name, withN1);
      if (my !== seq.current) return;
      setRep(r);
      setN1(r.n1);
      setErr(undefined);
    } catch (e) {
      if (my !== seq.current) return;
      // A 409 means another N-1 runs: keep the report on screen and show the error above it.
      if (!(e instanceof ApiError && e.status === 409)) {
        setRep(undefined);
        setN1(undefined);
      }
      setErr(say(e));
    } finally {
      if (my === seq.current) setBusy(false);
    }
  };
  useEffect(() => {
    void go(false);
    return () => void ++seq.current;
  }, [name]); // eslint-disable-line react-hooks/exhaustive-deps

  return (
    <aside className="analyze">
      <div className="head">
        <h3>Analyze</h3>
        <button className="btn" onClick={onClose}>Close</button>
      </div>
      <div className="tabs" role="tablist">
        <button className="btn" role="tab" aria-selected="true">Power</button>
      </div>
      <div className="tabs" role="tablist" aria-label="Power views">
        {SUBS.map((s) => (
          <button key={s} className="btn" role="tab" aria-selected={sub === s} aria-pressed={sub === s} onClick={() => setSub(s)}>{s}</button>
        ))}
        <button className="btn" disabled={busy} onClick={() => void go(false)}>Analyze again</button>
      </div>
      {err !== undefined && <p className="err" role="alert">{err}</p>}
      {rep !== undefined && (
        <>
          {!rep.converged && <p className="err" role="alert">{failBanner(rep.error)}</p>}
          <p className="sub">
            Generation {fmtNum(rep.totals.gen_mw, 1)} MW, load {fmtNum(rep.totals.load_mw, 1)} MW, loss {fmtNum(rep.totals.loss_mw, 2)} MW, shunt {fmtNum(rep.totals.shunt_mw, 2)} MW
          </p>
          <div className="scroll">
            {sub === "Buses" && <Buses rep={rep} />}
            {sub === "Branches" && <Branches rep={rep} />}
            {sub === "Violations" && <Violations rep={rep} plot={(tags) => dispatch({ type: "plotTags", tags })} />}
            {sub === "N-1" && <Outages n1={n1} busy={busy} run={() => void go(true)} />}
          </div>
        </>
      )}
    </aside>
  );
}

function Buses({ rep }: { rep: PowerReport }) {
  return (
    <table aria-label="Buses">
      <thead><tr><th>Bus</th><th>Vm (pu)</th><th>Va (deg)</th><th>Status</th></tr></thead>
      <tbody>
        {rep.buses.map((b) => (
          <tr key={b.bus} className={b.status === "ok" || b.status === "no_limit" ? "" : "bad"}>
            <td>{b.tag}</td><td>{fmtNum(b.vm)}</td><td>{fmtNum(b.va, 2)}</td><td>{busLabel(b.status)}</td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}

function Branches({ rep }: { rep: PowerReport }) {
  return (
    <table aria-label="Branches">
      <thead><tr><th>Branch</th><th>MVA</th><th>Loading</th><th>Loss (MW)</th></tr></thead>
      <tbody>
        {worstFirst(rep.branches).map((b) => (
          <tr key={b.device}>
            <td>{b.device}{b.on ? "" : " (off)"}</td><td>{fmtNum(b.mva, 1)}</td><td>{fmtLoading(b.loading)}</td><td>{fmtNum(b.loss_mw, 2)}</td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}

function Violations({ rep, plot }: { rep: PowerReport; plot(tags: string[]): void }) {
  if (rep.violations.length === 0) return <p className="sub">No violations</p>;
  return (
    <table aria-label="Violations">
      <thead><tr><th>Kind</th><th>Element</th><th>Value</th><th>Limit</th><th /></tr></thead>
      <tbody>
        {rep.violations.map((v, i) => (
          <tr key={i} className="bad">
            <td>{KIND[v.kind] ?? v.kind}</td><td>{v.element}</td><td>{fmtViolation(v).value}</td><td>{fmtViolation(v).limit}</td>
            <td><button className="btn" onClick={() => plot(v.tags)}>plot</button></td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}

function Outages({ n1, busy, run }: { n1: NMinus1 | undefined; busy: boolean; run(): void }) {
  return (
    <>
      <button className="btn" disabled={busy} onClick={run}>Run N-1</button>
      {n1 !== undefined && (
        <>
          {n1.not_run > 0 && <p className="sub">{n1.not_run} outages did not run: the time budget ended.</p>}
          {n1.skipped.length > 0 && <p className="sub">Skipped: {n1.skipped.join(", ")}</p>}
          <table aria-label="Outages">
            <thead><tr><th>Outage</th><th>Dead buses</th><th>Islands</th><th>Worst Vm</th><th>Worst loading</th><th>Violations</th><th>New</th></tr></thead>
            <tbody>
              {n1.rows.map((r) => (
                <tr key={`${r.kind}-${r.element}`} className={outageBad(r) ? "bad" : ""}>
                  <td>{r.element}</td>
                  {r.converged ? (
                    <>
                      <td>{r.dead_buses}</td>
                      <td title={r.islands > 1 ? "Split: an island without the reference bus uses a local reference and ignores PMAX" : undefined}>{r.islands}</td>
                      <td>{r.worst_vm ? `${r.worst_vm[0]} ${fmtNum(r.worst_vm[1])}` : "-"}</td>
                      <td>{r.worst_loading ? `${r.worst_loading[0]} ${fmtLoading(r.worst_loading[1])}` : "-"}</td>
                      <td>{r.violations}</td>
                      <td>{r.new_violations}</td>
                    </>
                  ) : (
                    <td colSpan={6}>did not converge</td>
                  )}
                </tr>
              ))}
            </tbody>
          </table>
        </>
      )}
    </>
  );
}
