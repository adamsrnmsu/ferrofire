import { useEffect, useRef, useState, type KeyboardEvent } from "react";
import { analyzeFixes, analyzeOpf, analyzePower, analyzePv, analyzeQv, analyzeScenario, analyzeScreen, analyzeShortCircuit, analyzeSensitivity, ApiError, loadScenarios, saveScenarios, type AnalyzeReply, type Edit, type FeederReport, type Fixes as FixReply, type NMinus1, type OpfResult, type PowerReport, type PvCurve, type QvCurve, type ScenarioReply, type Screen, type Sens, type ShortCircuit as ScReply, type Violation } from "./api";
import { busLabel, failBanner, feederNotes, FEEDER_SUBS, fmtLoading, fmtNum, fmtRating, fmtViolation, KIND, outageBad, sortViolations, worstFirst } from "./analyze";
import { Fixes } from "./Fixes";
import { useTags } from "./live";
import { defaultTags } from "./PlotChart";
import { ShortCircuit } from "./ShortCircuit";
import { Stability } from "./Stability";
import { Opf } from "./Opf";
import { keyOf, ScenariosTab } from "./ScenariosTab";
import { BranchSens, DcScreen } from "./Sensitivity";
import { say, useStore } from "./store";

const TOPS = ["Power", "Scenarios"] as const;
const SUBS = ["Buses", "Branches", "Violations", "N-1", "Stability", "OPF"] as const;
type Sub = (typeof SUBS)[number] | (typeof FEEDER_SUBS)[number];

/** WAI-ARIA tabs: arrows move and select, Home and End jump, the ends wrap. */
const tabKeys = <T extends string>(list: readonly T[], cur: T, set: (t: T) => void, prefix: string) => (e: KeyboardEvent<HTMLElement>) => {
  const d = { ArrowRight: 1, ArrowLeft: -1 }[e.key];
  const i = list.indexOf(cur);
  const next = e.key === "Home" ? 0 : e.key === "End" ? list.length - 1 : d ? (i + d + list.length) % list.length : -1;
  if (next < 0) return;
  e.preventDefault();
  set(list[next]!);
  document.getElementById(`${prefix}${list[next]}`)?.focus();
};

/** The Analyze panel: Power, which solves the live run's case when it opens, and Scenarios. */
export function AnalyzePanel({ name, onClose }: { name: string; onClose(): void }) {
  const { state, dispatch } = useStore();
  const [top, setTop] = useState<(typeof TOPS)[number]>("Power");
  const [list, setList] = useState<Edit[][]>([]);
  const [results, setResults] = useState<Record<string, ScenarioReply>>({});
  const [shown, setShown] = useState<string>();
  const [scenBusy, setScenBusy] = useState(false);
  const [scenErr, setScenErr] = useState<string>();
  const scenSeq = useRef(0);
  const tags = useTags(name, state.open?.rev ?? 0);
  const [sub, setSub] = useState<Sub>("Buses");
  const [rep, setRep] = useState<AnalyzeReply>();
  const [n1, setN1] = useState<NMinus1>();
  const [err, setErr] = useState<string>();
  const [busy, setBusy] = useState<"base" | "n1" | "fix" | "screen" | "sens" | "sc" | "pv" | "qv" | "opf">();
  const [fx, setFx] = useState<{ at: "base" | "n1"; title: string; reply: FixReply }>();
  const [screen, setScreen] = useState<Screen>();
  const [sens, setSens] = useState<Sens>();
  const [sc, setSc] = useState<ScReply>();
  const [pv, setPv] = useState<PvCurve>();
  const [qv, setQv] = useState<QvCurve>();
  const [opf, setOpf] = useState<OpfResult>();
  const seq = useRef(0);
  // starts balanced. A ref, so the feeder tabs survive an error that clears rep.
  const kind = useRef<AnalyzeReply["kind"]>("balanced");
  const subs: readonly Sub[] = kind.current === "feeder" ? FEEDER_SUBS : SUBS;
  const go = async (withN1: boolean) => {
    const my = ++seq.current;
    setBusy(withN1 ? "n1" : "base");
    setFx(undefined);
    setScreen(undefined);
    setSens(undefined);
    setSc(undefined);
    setPv(undefined);
    setQv(undefined);
    setOpf(undefined);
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
  /** Ask for fixes on a copy of the live case. `edits` is the base: an N-1 outage, or none. */
  const suggest = async (at: "base" | "n1", title: string, edits: Edit[]) => {
    const my = ++seq.current;
    setBusy("fix");
    try {
      const reply = await analyzeFixes(name, edits);
      if (my !== seq.current) return;
      setFx({ at, title, reply });
      setErr(undefined);
    } catch (e) {
      if (my === seq.current) setErr(say(e));
    } finally {
      if (my === seq.current) setBusy(undefined);
    }
  };
  /** Run one call (the DC screen, a branch view, the short circuit, PV, QV or OPF) and keep its reply, unless a newer run started. */
  const dc = async <T,>(kind: "screen" | "sens" | "sc" | "pv" | "qv" | "opf", call: () => Promise<T>, keep: (r: T) => void) => {
    const my = ++seq.current;
    setBusy(kind);
    try {
      const r = await call();
      if (my !== seq.current) return;
      keep(r);
      setErr(undefined);
    } catch (e) {
      if (my === seq.current) setErr(say(e));
    } finally {
      if (my === seq.current) setBusy(undefined);
    }
  };
  useEffect(() => {
    void go(false);
    return () => void ++seq.current;
  }, [name]); // eslint-disable-line react-hooks/exhaustive-deps

  useEffect(() => {
    loadScenarios(name).then(setList, (e) => setScenErr(say(e)));
  }, [name]);
  const save = (next: Edit[][]) => {
    setList(next);
    saveScenarios(name, next).then(() => setScenErr(undefined), (e) => setScenErr(say(e)));
  };
  const rerun = async (edits: Edit[]) => {
    const my = ++scenSeq.current;
    const key = keyOf(edits);
    setTop("Scenarios");
    setScenBusy(true);
    try {
      const r = await analyzeScenario(name, edits, state.plot.picked ?? defaultTags(tags));
      if (my !== scenSeq.current) return;
      setResults((m) => ({ ...m, [key]: r }));
      setShown(key);
      setScenErr(undefined);
    } catch (e) {
      if (my === scenSeq.current) setScenErr(say(e));
    } finally {
      if (my === scenSeq.current) setScenBusy(false);
    }
  };
  /** Add the scenario to the list, show the Scenarios tab and run it. Part 4 calls this from a fix suggestion. */
  const runScenario = (edits: Edit[]) => {
    save([...list, edits]);
    void rerun(edits);
  };

  const plot = (tags: string[]) => dispatch({ type: "plotTags", tags });

  return (
    <aside className="analyze">
      <div className="head">
        <h2>Analyze</h2>
        <span>
          <button className="btn" disabled={busy !== undefined} onClick={() => void go(false)}>Analyze again</button>{" "}
          <button className="btn" onClick={onClose}>Close</button>
        </span>
      </div>
      <div className="tabs" role="tablist" aria-label="Analyze views" onKeyDown={tabKeys(TOPS, top, setTop, "analyze-top-")}>
        {TOPS.map((t) => (
          <button key={t} className="btn" role="tab" id={`analyze-top-${t}`} tabIndex={top === t ? 0 : -1} aria-selected={top === t} aria-controls={top === t ? `analyze-${t}` : undefined} onClick={() => setTop(t)}>{t}</button>
        ))}
      </div>
      {top === "Scenarios" && (
        <div role="tabpanel" id="analyze-Scenarios" aria-labelledby="analyze-top-Scenarios" className="scroll">
          <ScenariosTab tags={tags} list={list} results={results} shown={shown} busy={scenBusy} err={scenErr} runScenario={runScenario} rerun={(e) => void rerun(e)} show={setShown} remove={(i) => save(list.filter((_, j) => j !== i))} plot={(t) => dispatch({ type: "plotTags", tags: t })} />
        </div>
      )}
      <div role="tabpanel" id="analyze-Power" aria-labelledby="analyze-top-Power" className="scroll" hidden={top !== "Power"}>
        <div className="tabs" role="tablist" aria-label="Power views" onKeyDown={tabKeys(subs, sub, setSub, "analyze-tab-")}>
          {subs.map((s) => (
            <button key={s} className="btn" role="tab" id={`analyze-tab-${s}`} tabIndex={sub === s ? 0 : -1} aria-selected={sub === s} aria-controls={sub === s ? `analyze-${s}` : undefined} onClick={() => setSub(s)}>{s}</button>
          ))}
        </div>
        <p className="sub" role="status" aria-live="polite" style={busy ? undefined : { margin: 0 }}>{busy === "n1" ? "Running N-1..." : busy === "fix" ? "Searching for fixes..." : busy === "screen" ? "Running the DC screen..." : busy === "sc" ? "Running the short circuit..." : busy === "pv" ? "Growing the load..." : busy === "qv" ? "Sweeping the bus voltage..." : busy === "opf" ? "Solving the OPF..." : busy === "sens" ? "Finding the sensitivity..." : busy === "base" ? "Analyzing..." : ""}</p>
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
          {rep?.kind === "balanced" && sub === "Branches" && <Branches rep={rep} busy={busy !== undefined} sens={sens} pick={(b) => void dc("sens", () => analyzeSensitivity(name, b), setSens)} />}
          {rep?.kind === "feeder" && sub === "Nodes" && <Nodes rep={rep} />}
          {rep?.kind === "feeder" && sub === "Elements" && <Elements rep={rep} />}
          {rep !== undefined && sub === "Violations" && <Violations rep={rep} plot={plot} />}
          {rep?.kind === "balanced" && sub === "Violations" && (rep.violations.length > 0 || !rep.converged) && (
            <p><button className="btn" disabled={busy !== undefined} onClick={() => void suggest("base", "Fixes", [])}>Suggest fixes</button></p>
          )}
          {fx?.at === "base" && sub === "Violations" && <Fixes reply={fx.reply} title={fx.title} tryIt={runScenario} plot={plot} />}
          {rep?.kind === "balanced" && sub === "N-1" && <Outages n1={n1} busy={busy !== undefined} run={() => void go(true)} screen={screen} runScreen={() => void dc("screen", () => analyzeScreen(name), setScreen)} sc={sc} runSc={() => void dc("sc", () => analyzeShortCircuit(name), setSc)} scen={runScenario} fix={(e) => void suggest("n1", `Fixes with ${e} out`, [{ kind: "outage", element: e }])} />}
          {rep?.kind === "balanced" && sub === "Stability" && <Stability pv={pv} qv={qv} busy={busy !== undefined} runPv={() => void dc("pv", () => analyzePv(name), setPv)} runQv={(b) => void dc("qv", () => analyzeQv(name, b), setQv)} />}
          {rep?.kind === "balanced" && sub === "OPF" && <Opf opf={opf} busy={busy !== undefined} run={() => void dc("opf", () => analyzeOpf(name), setOpf)} />}
          {fx?.at === "n1" && sub === "N-1" && <Fixes reply={fx.reply} title={fx.title} tryIt={runScenario} plot={plot} />}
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

function Branches({ rep, busy, sens, pick }: { rep: PowerReport; busy: boolean; sens: Sens | undefined; pick(device: string): void }) {
  const at = sens && rep.branches.find((b) => b.device === sens.branch);
  return (
    <>
    <table aria-label="Branches">
      <thead><tr><th>Branch</th><th>Flow (MVA)</th><th>Loading (%)</th><th>Loss (MW)</th><th><span className="sr-only">Sensitivity</span></th></tr></thead>
      <tbody>
        {worstFirst(rep.branches).map((b) => (
          <tr key={b.device}>
            <td>{b.device}{b.on ? "" : " (off)"}</td><td>{fmtNum(b.mva, 1)}</td><td>{fmtLoading(b.loading)}</td><td>{fmtNum(b.loss_mw, 2)}</td>
            <td>{b.on && <button className="btn" disabled={busy} aria-label={`Sensitivity of ${b.device}`} onClick={() => pick(b.device)}>Sensitivity</button>}</td>
          </tr>
        ))}
      </tbody>
    </table>
    {sens && at && <BranchSens sens={sens} from={at.from} to={at.to} />}
    </>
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

function Outages({ n1, busy, run, screen, runScreen, sc, runSc, scen, fix }: { n1: NMinus1 | undefined; busy: boolean; run(): void; screen: Screen | undefined; runScreen(): void; sc: ScReply | undefined; runSc(): void; scen(edits: Edit[]): void; fix(element: string): void }) {
  return (
    <>
      <button className="btn" disabled={busy} onClick={run}>Run N-1</button>{" "}
      <button className="btn" disabled={busy} onClick={runScreen}>Fast DC screen</button>{" "}
      <button className="btn" disabled={busy} onClick={runSc}>Short circuit</button>
      {screen !== undefined && <DcScreen screen={screen} run={scen} />}
      {sc !== undefined && <ShortCircuit sc={sc} />}
      {n1 !== undefined && (
        <>
          {n1.not_run > 0 && <p className="sub">{n1.not_run} outages did not run: the time budget ended.</p>}
          {n1.rows.some((r) => r.islands > 1) && <p className="sub">Islands above 1: an island without the reference bus uses a local reference and ignores PMAX.</p>}
          {n1.skipped.length > 0 && <p className="sub">Skipped: {n1.skipped.join(", ")}</p>}
          <table aria-label="Outages">
            <thead><tr><th>Outage</th><th>Dead buses</th><th>Islands</th><th>Worst V (pu)</th><th>Worst loading (%)</th><th>Violations</th><th>New violations</th><th><span className="sr-only">Scenario</span></th><th><span className="sr-only">Fixes</span></th></tr></thead>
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
                  <td><button className="btn" aria-label={`Run ${r.element} out as a scenario`} onClick={() => scen([{ kind: "outage", element: r.element }])}>run as scenario</button></td>
                  <td>{r.converged && r.violations > 0 && <button className="btn" disabled={busy} aria-label={`Suggest fixes with ${r.element} out`} onClick={() => fix(r.element)}>Suggest fixes</button>}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </>
      )}
    </>
  );
}
