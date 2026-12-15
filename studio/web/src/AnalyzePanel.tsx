import { useEffect, useRef, useState, type KeyboardEvent } from "react";
import { analyzePower, ApiError, type AnalyzeReply, type FeederReport, type NMinus1, type PowerReport, type Violation } from "./api";
import { busLabel, failBanner, feederNotes, FEEDER_SUBS, fmtLoading, fmtNum, fmtRating, fmtViolation, KIND, outageBad, sortViolations, worstFirst } from "./analyze";
import { say, useStore } from "./store";

const SUBS = ["Buses", "Branches", "Violations", "N-1"] as const;
type Sub = (typeof SUBS)[number] | (typeof FEEDER_SUBS)[number];

/** The Analyze panel: one tab, Power. It solves the live run's case when it opens. */
export function AnalyzePanel({ name, onClose }: { name: string; onClose(): void }) {
  const { dispatch } = useStore();
  const [sub, setSub] = useState<Sub>("Buses");
  const [rep, setRep] = useState<AnalyzeReply>();
  const [n1, setN1] = useState<NMinus1>();
  const [err, setErr] = useState<string>();
  const [busy, setBusy] = useState<"base" | "n1">();
  const seq = useRef(0);
  // starts balanced. A ref, so the feeder tabs survive an error that clears rep.
  const kind = useRef<AnalyzeReply["kind"]>("balanced");
  const subs: readonly Sub[] = kind.current === "feeder" ? FEEDER_SUBS : SUBS;
  const go = async (withN1: boolean) => {
    const my = ++seq.current;
    setBusy(withN1 ? "n1" : "base");
    try {
      const r = await analyzePower(name, withN1);
      if (my !== seq.current) return;
      // a reply of the other kind has other views: go back to the first one
      if (r.kind !== kind.current) setSub(r.kind === "feeder" ? FEEDER_SUBS[0] : SUBS[0]);
      kind.current = r.kind;
      setRep(r);
      setN1(r.kind === "balanced" ? r.n1 : undefined);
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
      if (my === seq.current) setBusy(undefined);
    }
  };
  useEffect(() => {
    void go(false);
    return () => void ++seq.current;
  }, [name]); // eslint-disable-line react-hooks/exhaustive-deps

  // WAI-ARIA tabs: arrows move and select, Home and End jump, the ends wrap
  const tabKeys = (e: KeyboardEvent<HTMLElement>) => {
    const d = { ArrowRight: 1, ArrowLeft: -1 }[e.key];
    const i = subs.indexOf(sub);
    const next = e.key === "Home" ? 0 : e.key === "End" ? subs.length - 1 : d ? (i + d + subs.length) % subs.length : -1;
    if (next < 0) return;
    e.preventDefault();
    setSub(subs[next]!);
    document.getElementById(`analyze-tab-${subs[next]}`)?.focus();
  };

  return (
    <aside className="analyze">
      <div className="head">
        <h3>Analyze</h3>
        <span>
          <button className="btn" disabled={busy !== undefined} onClick={() => void go(false)}>Analyze again</button>{" "}
          <button className="btn" onClick={onClose}>Close</button>
        </span>
      </div>
      <div className="tabs" role="tablist">
        <button className="btn" role="tab" id="analyze-tab-power" aria-selected="true" aria-controls="analyze-power">Power</button>
      </div>
      <div role="tabpanel" id="analyze-power" aria-labelledby="analyze-tab-power" className="scroll">
        <div className="tabs" role="tablist" aria-label="Power views" onKeyDown={tabKeys}>
          {subs.map((s) => (
            <button key={s} className="btn" role="tab" id={`analyze-tab-${s}`} tabIndex={sub === s ? 0 : -1} aria-selected={sub === s} aria-controls={sub === s ? `analyze-${s}` : undefined} onClick={() => setSub(s)}>{s}</button>
          ))}
        </div>
        <p className="sub" role="status" aria-live="polite" style={busy ? undefined : { margin: 0 }}>{busy === "n1" ? "Running N-1..." : busy === "base" ? "Analyzing..." : ""}</p>
        {err !== undefined && <p className="err" role="alert">{err}</p>}
        {rep !== undefined && !rep.converged && <p className="err" role="alert">{failBanner(rep.error)}</p>}
        {rep?.kind === "feeder" && feederNotes(rep).map((t) => <p key={t} className="sub">{t}</p>)}
        {rep?.kind === "balanced" && (
          <p className="sub">
            Generation {fmtNum(rep.totals.gen_mw, 1)} MW, load {fmtNum(rep.totals.load_mw, 1)} MW, loss {fmtNum(rep.totals.loss_mw, 2)} MW, shunt {fmtNum(rep.totals.shunt_mw, 2)} MW
          </p>
        )}
        <div role="tabpanel" id={`analyze-${sub}`} aria-labelledby={`analyze-tab-${sub}`} className={rep !== undefined && !rep.converged ? "dim" : ""}>
          {rep?.kind === "balanced" && sub === "Buses" && <Buses rep={rep} />}
          {rep?.kind === "balanced" && sub === "Branches" && <Branches rep={rep} />}
          {rep?.kind === "feeder" && sub === "Nodes" && <Nodes rep={rep} />}
          {rep?.kind === "feeder" && sub === "Elements" && <Elements rep={rep} />}
          {rep !== undefined && sub === "Violations" && <Violations rep={rep} plot={(tags) => dispatch({ type: "plotTags", tags })} />}
          {rep?.kind === "balanced" && sub === "N-1" && <Outages n1={n1} busy={busy !== undefined} run={() => void go(true)} />}
        </div>
      </div>
    </aside>
  );
}

function Buses({ rep }: { rep: PowerReport }) {
  return (
    <table aria-label="Buses">
      <thead><tr><th>Bus</th><th>V (pu)</th><th>Angle (deg)</th><th>Status</th></tr></thead>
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
      <thead><tr><th>Branch</th><th>Flow (MVA)</th><th>Loading (%)</th><th>Loss (MW)</th></tr></thead>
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

function Nodes({ rep }: { rep: FeederReport }) {
  return (
    <table aria-label="Nodes">
      <thead><tr><th>Node</th><th>V (pu)</th><th>Angle (deg)</th><th>Status</th></tr></thead>
      <tbody>
        {rep.nodes.map((n) => (
          <tr key={n.node} className={n.status === "ok" ? "" : "bad"}>
            <td>{n.node}</td><td>{fmtNum(n.vm)}</td><td>{fmtNum(n.va, 2)}</td><td>{busLabel(n.status)}</td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}

function Elements({ rep }: { rep: FeederReport }) {
  return (
    <table aria-label="Elements">
      <thead><tr><th>Element</th><th>Current (A)</th><th>Rating</th><th>Loading (%)</th></tr></thead>
      <tbody>
        {worstFirst(rep.elements).map((e) => (
          <tr key={e.device}>
            <td>{e.device}{e.on ? "" : " (off)"}</td><td>{fmtNum(e.amps, 1)}</td><td>{fmtRating(e, rep.ratings)}</td><td>{e.loading === null ? "-" : fmtLoading(e.loading)}</td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}

function Violations({ rep, plot }: { rep: { violations: Violation[] }; plot(tags: string[]): void }) {
  if (rep.violations.length === 0) return <p className="sub">No violations</p>;
  return (
    <table aria-label="Violations">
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

function Outages({ n1, busy, run }: { n1: NMinus1 | undefined; busy: boolean; run(): void }) {
  return (
    <>
      <button className="btn" disabled={busy} onClick={run}>Run N-1</button>
      {n1 !== undefined && (
        <>
          {n1.not_run > 0 && <p className="sub">{n1.not_run} outages did not run: the time budget ended.</p>}
          {n1.rows.some((r) => r.islands > 1) && <p className="sub">Islands above 1: an island without the reference bus uses a local reference and ignores PMAX.</p>}
          {n1.skipped.length > 0 && <p className="sub">Skipped: {n1.skipped.join(", ")}</p>}
          <table aria-label="Outages">
            <thead><tr><th>Outage</th><th>Dead buses</th><th>Islands</th><th>Worst V (pu)</th><th>Worst loading (%)</th><th>Violations</th><th>New violations</th></tr></thead>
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
