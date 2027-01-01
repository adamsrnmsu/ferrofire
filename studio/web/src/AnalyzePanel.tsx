import { Fragment, useEffect, useMemo, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { analyzeFixes, analyzeOpf, analyzePower, analyzePv, analyzeQv, analyzeScenario, analyzeScreen, analyzeShortCircuit, analyzeSensitivity, ApiError, loadScenarios, saveScenarios, type AnalyzeReply, type Edit, type FeederReport, type Fixes as FixReply, type NMinus1, type OpfMode, type OpfResult, type PowerReport, type PvCurve, type QvCurve, type ScenarioReply, type Screen, type Sens, type ShortCircuit as ScReply, type Violation } from "./api";
import { busLabel, failBanner, feederNotes, FEEDER_SUBS, fmtLoading, fmtNum, fmtRating, fmtViolation, KIND, outageBad, worstFirst } from "./analyze";
import { excess, loadAnswer, outageAnswer, outageRank, outageWord, statusBad, violationAnswer, voltAnswer, type Volt } from "./answers";
import { Fixes } from "./Fixes";
import { sig, useTags } from "./live";
import { paintOf, type Paint } from "./paint";
import { Answer, Fold, Rows, type Marking } from "./Pictures";
import { defaultTags } from "./PlotChart";
import { ShortCircuit } from "./ShortCircuit";
import { Stability } from "./Stability";
import { Opf } from "./Opf";
import { branchLayer, busLayer, resultPaint, type Shown } from "./resultPaint";
import { SafetyTab } from "./SafetyTab";
import { keyOf, ScenariosTab } from "./ScenariosTab";
import { BranchSens, DcScreen } from "./Sensitivity";
import { Violations } from "./Violations";
import { say, useStore } from "./store";

const TOPS = ["Power", "Scenarios", "Safety"] as const;
const SUBS = ["Buses", "Branches", "Violations", "N-1", "Stability", "OPF"] as const;
type Sub = (typeof SUBS)[number] | (typeof FEEDER_SUBS)[number];

type Busy = "base" | "n1" | "fix" | "screen" | "sens" | "sc" | "pv" | "qv" | "opf";
interface Results { fx?: { at: "base" | "n1"; title: string; reply: FixReply }; screen?: Screen; sens?: Sens; sc?: ScReply; pv?: PvCurve; qv?: QvCurve; opf?: OpfResult; last?: Shown["last"] }
/** a report this many seconds away from the run is old: a load or a breaker can have changed since */
const OLD = 10;
/** the views of the report itself: the others compute their result at the press of a button */
const OF_REPORT = ["Buses", "Branches", "Violations"];
const BUSY_TEXT: Record<Busy, string> = {
  base: "Analyzing...",
  n1: "Running N-1...",
  fix: "Searching for fixes...",
  screen: "Running the DC screen...",
  sens: "Finding the sensitivity...",
  sc: "Finding the short circuit currents...",
  pv: "Growing the load...",
  qv: "Sweeping the bus voltage...",
  opf: "Solving the OPF...",
};

/** One async call at a time shows: a newer call (or a bump of `seq`) drops the result, the error and the busy clear of an older one. */
function useRun<B>(setBusy: (b: B | undefined) => void, setErr: (e: string | undefined) => void) {
  const seq = useRef(0);
  const run = async <T,>(b: B, call: () => Promise<T>, keep: (r: T) => void, onErr?: (e: unknown) => void) => {
    const my = ++seq.current;
    setBusy(b);
    try {
      const r = await call();
      if (my !== seq.current) return;
      keep(r);
      setErr(undefined);
    } catch (e) {
      if (my !== seq.current) return;
      onErr?.(e);
      setErr(say(e));
    } finally {
      if (my === seq.current) setBusy(undefined);
    }
  };
  return [run, seq] as const;
}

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

/** The Analyze panel: Power, which solves the live run's case when it opens, Scenarios, and Safety. Only Safety works with no run
 * (`live` false): it runs the saved model by itself. */
export function AnalyzePanel({ name, live = true, selected, onMark, onClose }: { name: string; live?: boolean; selected?: string; onMark?(block: string): void; onClose(): void }) {
  const { state, dispatch } = useStore();
  const [top, setTop] = useState<(typeof TOPS)[number]>(live ? "Power" : "Safety");
  const [safe, setSafe] = useState<Paint>();
  const [list, setList] = useState<Edit[][]>([]);
  const [results, setResults] = useState<Record<string, ScenarioReply>>({});
  const [shown, setShown] = useState<string>();
  const [scenBusy, setScenBusy] = useState(false);
  const [scenErr, setScenErr] = useState<string>();
  // a list that did not load stays unsaved: the next save would overwrite the file
  const [loadErr, setLoadErr] = useState<string>();
  // True once the scenarios file loaded. Until then a save could overwrite a file the panel has not read.
  const [loaded, setLoaded] = useState(false);
  const saving = useRef<Promise<unknown>>(Promise.resolve());
  const [runScen] = useRun<boolean>((b) => setScenBusy(b ?? false), setScenErr);
  const tags = useTags(name, state.open?.rev ?? 0);
  const [sub, setSub] = useState<Sub>("Buses");
  const [rep, setRep] = useState<AnalyzeReply>();
  const [n1, setN1] = useState<NMinus1>();
  // the moment of the report: the run goes on after it
  const [at, setAt] = useState<number>();
  const now = useRef(state.run?.t);
  now.current = state.run?.t;
  const [err, setErr] = useState<string>();
  const [busy, setBusy] = useState<Busy>();
  const [opfMode, setOpfMode] = useState<OpfMode>("dc");
  // the replies of the runs after the first one: all dropped when a new first run starts
  const [res, setRes] = useState<Results>({});
  const { fx, screen, sens, sc, pv, qv, opf } = res;
  const [run, seq] = useRun<Busy>(setBusy, setErr);
  // starts balanced. A ref, so the feeder tabs survive an error that clears rep.
  const kind = useRef<AnalyzeReply["kind"]>("balanced");
  const subs: readonly Sub[] = kind.current === "feeder" ? FEEDER_SUBS : SUBS;
  const go = (withN1: boolean) => {
    // the N-1 table is read next to the DC screen, so the screen stays
    setRes((p) => (withN1 ? { screen: p.screen } : {}));
    return run(
      withN1 ? "n1" : "base",
      () => analyzePower(name, withN1),
      (r) => {
        // a reply of the other kind has other views: go back to the first one
        if (r.kind !== kind.current) setSub(r.kind === "feeder" ? FEEDER_SUBS[0] : SUBS[0]);
        kind.current = r.kind;
        setRep(r);
        setAt(now.current);
        setN1(r.kind === "balanced" ? r.n1 : undefined);
        if (withN1) setRes((p) => ({ ...p, last: "n1" }));
      },
      (e) => {
        // A 409 means another N-1 runs: keep the report on screen and show the error above it.
        if (!(e instanceof ApiError && e.status === 409)) {
          setRep(undefined);
          setN1(undefined);
        }
      },
    );
  };
  /** Ask for fixes on a copy of the live case. `edits` is the base: an N-1 outage, or none. */
  const suggest = (at: "base" | "n1", title: string, edits: Edit[]) =>
    run("fix", () => analyzeFixes(name, edits), (reply) => setRes((p) => ({ ...p, fx: { at, title, reply } })));
  /** Run one call (the DC screen, a branch view, the short circuit, PV, QV or OPF) and keep its reply, unless a newer run started. */
  const dc = <K extends Exclude<keyof Results, "fx" | "last">>(k: K, call: () => Promise<NonNullable<Results[K]>>) => {
    // the old result goes first, so a failed run leaves none on screen. A QV curve belongs to its PV curve.
    setRes((p) => ({ ...p, [k]: undefined, ...(k === "pv" && { qv: undefined }) }));
    return run(k, call, (r) => setRes((p) => ({ ...p, [k]: r, ...((k === "screen" || k === "sc") && { last: k }) })));
  };
  useEffect(() => {
    if (!live) return;
    void go(false);
    return () => void ++seq.current;
  }, [name, live]); // eslint-disable-line react-hooks/exhaustive-deps

  useEffect(() => {
    setLoadErr(undefined);
    setLoaded(false);
    loadScenarios(name).then((l) => { setList(l); setLoaded(true); }, (e) => setLoadErr(say(e)));
  }, [name]);
  /** Saves go one after the other, so the last list is the one the file keeps. */
  const save = (next: Edit[][]) => {
    setList(next);
    saving.current = saving.current.then(() => saveScenarios(name, next)).then(() => setScenErr(undefined), (e) => setScenErr(say(e)));
  };
  const rerun = (edits: Edit[]) => {
    const key = keyOf(edits);
    setTop("Scenarios");
    return runScen(
      true,
      () => analyzeScenario(name, edits, state.plot.picked ?? defaultTags(tags)),
      (r) => {
        setResults((m) => ({ ...m, [key]: r }));
        setShown(key);
      },
    );
  };
  /** Add the scenario to the list, show the Scenarios tab and run it. Fix suggestions and the N-1 rows call it.
   *  The list is saved only after the file loaded, so a file that did not load is never overwritten. */
  const runScenario = (edits: Edit[]) => {
    if (loaded && !list.some((l) => keyOf(l) === keyOf(edits))) save([...list, edits]);
    void rerun(edits);
  };
  const remove = (i: number) => {
    if (shown === keyOf(list[i]!)) setShown(undefined);
    save(list.filter((_, j) => j !== i));
  };

  const plot = (tags: string[]) => dispatch({ type: "plotTags", tags });

  // the result on show is on the canvas too, until another view or the end of the panel takes it off
  const power = rep?.kind === "balanced" ? rep : undefined;
  const scen = shown === undefined ? undefined : results[shown];
  const paint = useMemo(() => {
    if (top === "Safety") return safe;
    if (top === "Scenarios") return scen?.path === "power" && scen.scenario.converged ? paintOf([busLayer(scen.scenario), branchLayer(scen.scenario)], power?.blocks) : undefined;
    return power?.converged ? resultPaint(sub, { rep: power, n1, ...res }) : undefined;
  }, [top, safe, scen, power, sub, n1, res]);
  useEffect(() => dispatch({ type: "paint", paint }), [paint, dispatch]);
  useEffect(() => () => dispatch({ type: "paint", paint: undefined }), [dispatch]);
  const on: Marking = { blocks: (onMark && power?.blocks) || {}, marked: selected, mark: (b) => onMark?.(b) };

  return (
    <aside className="analyze">
      <div className="head">
        <h2>Analyze</h2>
        <span>
          {live && top === "Power" && <button className="btn" disabled={busy !== undefined} onClick={() => void go(false)}>Analyze again</button>}{" "}
          <button className="btn" onClick={onClose}>Close</button>
        </span>
      </div>
      <div className="tabs" role="tablist" aria-label="Analyze views" onKeyDown={tabKeys(TOPS, top, setTop, "analyze-top-")}>
        {TOPS.map((t) => (
          <button key={t} className="btn" role="tab" id={`analyze-top-${t}`} tabIndex={top === t ? 0 : -1} aria-selected={top === t} aria-controls={top === t ? `analyze-${t}` : undefined} onClick={() => setTop(t)}>{t}</button>
        ))}
      </div>
      {!live && top !== "Safety" && <p className="sub">Press Run live first. {top} works on the values of a live run.</p>}
      <div role="tabpanel" id="analyze-Scenarios" aria-labelledby="analyze-top-Scenarios" className="scroll" hidden={top !== "Scenarios" || !live}>
        <ScenariosTab on={on} tags={tags} list={list} results={results} shown={shown} busy={scenBusy} err={loadErr ?? scenErr} runScenario={runScenario} rerun={(e) => void rerun(e)} show={setShown} remove={remove} plot={plot} />
      </div>
      <div role="tabpanel" id="analyze-Power" aria-labelledby="analyze-top-Power" className="scroll" hidden={top !== "Power" || !live}>
        <div className="tabs" role="tablist" aria-label="Power views" onKeyDown={tabKeys(subs, sub, setSub, "analyze-tab-")}>
          {subs.map((s) => (
            <button key={s} className="btn" role="tab" id={`analyze-tab-${s}`} tabIndex={sub === s ? 0 : -1} aria-selected={sub === s} aria-controls={sub === s ? `analyze-${s}` : undefined} onClick={() => setSub(s)}>{s}</button>
          ))}
        </div>
        <p className="sub" role="status" aria-live="polite" style={busy ? undefined : { margin: 0 }}>{busy ? BUSY_TEXT[busy] : ""}</p>
        {err !== undefined && <p className="err" role="alert">{err}</p>}
        {rep !== undefined && !rep.converged && <p className="err" role="alert">{failBanner(rep.error)}</p>}
        {rep?.kind === "feeder" && feederNotes(rep).map((t) => <p key={t} className="sub">{t}</p>)}
        {rep?.kind === "balanced" && (
          <p className="sub">
            {at === undefined ? "Generation" : `At ${sig(at)} s: generation`} {fmtNum(rep.totals.gen_mw, 1)} MW, load {fmtNum(rep.totals.load_mw, 1)} MW, loss {fmtNum(rep.totals.loss_mw, 2)} MW, shunt {fmtNum(rep.totals.shunt_mw, 2)} MW
            {OF_REPORT.includes(sub) && at !== undefined && state.run !== undefined && Math.abs(state.run.t - at) > OLD && <strong> The run is at {sig(state.run.t)} s now. Press Analyze again for its values.</strong>}
          </p>
        )}
        <div role="tabpanel" id={`analyze-${sub}`} aria-labelledby={`analyze-tab-${sub}`} className={rep !== undefined && !rep.converged ? "dim" : ""}>
          {rep?.kind === "balanced" && sub === "Buses" && <Buses rep={rep} on={on} />}
          {rep?.kind === "balanced" && sub === "Branches" && <Branches rep={rep} on={on} busy={busy !== undefined} sens={sens} pick={(b) => void dc("sens", () => analyzeSensitivity(name, b))} />}
          {rep?.kind === "feeder" && sub === "Nodes" && <Nodes rep={rep} />}
          {rep?.kind === "feeder" && sub === "Elements" && <Elements rep={rep} />}
          {rep !== undefined && sub === "Violations" && <Broken violations={rep.violations} on={on} />}
          {rep !== undefined && sub === "Violations" && rep.violations.length > 0 && <Violations rep={rep} plot={plot} />}
          {rep?.kind === "balanced" && sub === "Violations" && (rep.violations.length > 0 || !rep.converged || rep.buses.some((b) => b.status === "dead")) && (
            <p><button className="btn" disabled={busy !== undefined} onClick={() => void suggest("base", "Fixes", [])}>Suggest fixes</button></p>
          )}
          {fx?.at === "base" && sub === "Violations" && <Fixes reply={fx.reply} title={fx.title} tryIt={runScenario} plot={plot} />}
          {rep?.kind === "balanced" && sub === "N-1" && <Outages n1={n1} last={res.last} on={on} busy={busy !== undefined} run={() => void go(true)} screen={screen} runScreen={() => void dc("screen", () => analyzeScreen(name))} sc={sc} runSc={() => void dc("sc", () => analyzeShortCircuit(name))} scen={runScenario} fix={(e) => void suggest("n1", `Fixes with ${e} out`, [{ kind: "outage", element: e }])} />}
          {rep?.kind === "balanced" && sub === "Stability" && <Stability pv={pv} qv={qv} busy={busy !== undefined} runPv={() => void dc("pv", () => analyzePv(name))} runQv={(b) => void dc("qv", () => analyzeQv(name, b))} />}
          {rep?.kind === "balanced" && sub === "OPF" && <Opf opf={opf} on={on} mode={opfMode} setMode={setOpfMode} busy={busy !== undefined} run={() => void dc("opf", () => analyzeOpf(name, opfMode))} />}
          {fx?.at === "n1" && sub === "N-1" && <Fixes reply={fx.reply} title={fx.title} tryIt={runScenario} plot={plot} />}
        </div>
      </div>
      <div role="tabpanel" id="analyze-Safety" aria-labelledby="analyze-top-Safety" className="scroll" hidden={top !== "Safety"}>
        <SafetyTab name={name} open={top === "Safety"} selected={selected} onMark={onMark} onPaint={setSafe} />
      </div>
    </aside>
  );
}

const BAD = { low: "too low", high: "too high", dead: "no supply" };
/** The voltages, the lowest first, each inside the range that is allowed. */
function Volts({ title, all, on }: { title: string; all: Volt[]; on?: Marking }) {
  const at = all.flatMap((v) => (v.vm === null || v.status === "dead" ? [] : [v.vm, v.vmin ?? v.vm, v.vmax ?? v.vm]));
  const [lo, hi] = [Math.min(...at) - 0.01, Math.max(...at) + 0.01];
  // the dark ones first, then those nearest to a limit
  const room = (v: Volt) => (v.vm === null || v.status === "dead" ? -9 : Math.min(v.vm - (v.vmin ?? -9), (v.vmax ?? 9) - v.vm));
  const row = (v: Volt) => ({ name: v.name, text: v.vm === null || v.status === "dead" ? "dark" : `${fmtNum(v.vm)} pu`, at: v.status === "dead" ? null : v.vm, band: v.vmin !== null && v.vmax !== null ? ([v.vmin, v.vmax] as [number, number]) : undefined, bad: statusBad(v.status) ? BAD[v.status as keyof typeof BAD] : undefined });
  if (at.length === 0) return null;
  return <Rows title={title} dots span={[lo, hi]} ends={[`${fmtNum(lo, 2)} pu`, `${fmtNum(hi, 2)} pu`]} on={on} legend={<><i className="band" />allowed &nbsp; <i className="dot" />now</>} rows={[...all].sort((a, b) => room(a) - room(b)).map(row)} />;
}

function Buses({ rep, on }: { rep: PowerReport; on: Marking }) {
  const volts = rep.buses.map((b) => ({ ...b, name: `bus-${b.bus}` }));
  return (
    <>
    <Answer a={voltAnswer(volts)} />
    <Volts title="Voltage at each bus, nearest to a limit first" all={volts} on={on} />
    <Fold>
    <table aria-label="Buses">
      <thead><tr><th>Bus</th><th>V (pu)</th><th>Angle (deg)</th><th>Status</th></tr></thead>
      <tbody>
        {rep.buses.map((b) => (
          <tr key={b.bus} className={statusBad(b.status) ? "bad" : ""}>
            <td>{b.tag}</td><td>{fmtNum(b.vm)}</td><td>{fmtNum(b.va, 2)}</td><td>{busLabel(b.status)}</td>
          </tr>
        ))}
      </tbody>
    </table>
    </Fold>
    </>
  );
}

function Branches({ rep, busy, sens, pick, on }: { rep: PowerReport; busy: boolean; sens: Sens | undefined; pick(device: string): void; on: Marking }) {
  const at = sens && rep.branches.find((b) => b.device === sens.branch);
  const worst = worstFirst(rep.branches);
  return (
    <>
    {sens && at && <BranchSens sens={sens} from={at.from} to={at.to} on={on} />}
    <Answer a={loadAnswer(rep.branches)} />
    <Rows title="How full each branch is" hue="warm" span={[0, Math.max(100, worst[0]?.loading ?? 0)]} ends={["0 %", ""]} line={{ at: 100, name: "100 %" }} on={on}
      rows={worst.map((b) => ({ name: b.device, text: b.on ? fmtLoading(b.loading) : "off", at: b.on ? b.loading : null, bad: b.on && (b.loading ?? 0) > 100 ? "over its rating" : undefined, action: b.on ? { text: "What moves it?", label: `Sensitivity of ${b.device}`, run: () => pick(b.device), off: busy } : undefined }))} />
    <Fold>
    <table aria-label="Branches">
      <thead><tr><th>Branch</th><th>Flow (MVA)</th><th>Loading (%)</th><th>Loss (MW)</th><th><span className="sr-only">Sensitivity</span></th></tr></thead>
      <tbody>
        {worst.map((b) => (
          <tr key={b.device}>
            <td>{b.device}{b.on ? "" : " (off)"}</td><td>{fmtNum(b.mva, 1)}</td><td>{fmtLoading(b.loading)}</td><td>{fmtNum(b.loss_mw, 2)}</td>
            <td>{b.on && <button className="btn" disabled={busy} aria-label={`Sensitivity of ${b.device}`} onClick={() => pick(b.device)}>Sensitivity</button>}</td>
          </tr>
        ))}
      </tbody>
    </table>
    </Fold>
    </>
  );
}

/** How far each broken limit is passed, the worst first. */
function Broken({ violations, on }: { violations: Violation[]; on: Marking }) {
  const worst = [...violations].sort((a, b) => excess(b) - excess(a));
  const top = worst[0] ? excess(worst[0]) : 0;
  return (
    <>
      <Answer a={violationAnswer(violations)} />
      {worst.length > 0 && <Rows title="How far over the limit" span={[0, top]} ends={["at the limit", `${top.toFixed(0)} % past it`]} on={on} rows={worst.map((v) => ({ name: v.element, text: fmtViolation(v).value, at: excess(v), bad: KIND[v.kind] ?? v.kind }))} />}
    </>
  );
}

function Nodes({ rep }: { rep: FeederReport }) {
  const volts = rep.nodes.map((n) => ({ name: n.node, vm: n.vm, vmin: rep.vmin, vmax: rep.vmax, status: n.status }));
  return (
    <>
    <Answer a={voltAnswer(volts, "node")} />
    <Volts title="Voltage at each node, nearest to a limit first" all={volts} />
    <Fold>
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
    </Fold>
    </>
  );
}

function Elements({ rep }: { rep: FeederReport }) {
  const rated = worstFirst(rep.elements).filter((e) => e.on && e.loading !== null);
  // with no rating in the file, the current is all there is to compare
  const flows = rep.elements.filter((e) => e.on && e.amps !== null).sort((a, b) => b.amps! - a.amps!);
  return (
    <>
    <Answer a={loadAnswer(rep.elements, "element")} />
    {rated.length > 0 ? (
      <Rows title="How full each element is" hue="warm" span={[0, Math.max(100, rated[0]!.loading!)]} ends={["0 %", ""]} line={{ at: 100, name: "100 %" }}
        rows={rated.map((e) => ({ name: e.device, text: fmtLoading(e.loading), at: e.loading, bad: e.loading! > 100 ? "over its rating" : undefined }))} />
    ) : flows.length > 0 && (
      <Rows title="Current in each element" hue="warm" span={[0, flows[0]!.amps!]} ends={["0 A", `${fmtNum(flows[0]!.amps, 0)} A`]} rows={flows.map((e) => ({ name: e.device, text: `${fmtNum(e.amps, 1)} A`, at: e.amps }))} />
    )}
    <Fold>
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
    </Fold>
    </>
  );
}

function Outages({ n1, on, busy, run, screen, runScreen, sc, runSc, last, scen, fix }: { last: Results["last"]; n1: NMinus1 | undefined; on: Marking; busy: boolean; run(): void; screen: Screen | undefined; runScreen(): void; sc: ScReply | undefined; runSc(): void; scen(edits: Edit[]): void; fix(element: string): void }) {
  const parts: Record<NonNullable<Results["last"]>, ReactNode> = {
    screen: screen && <DcScreen screen={screen} run={scen} on={on} />,
    sc: sc && <><h3>Short circuit</h3><ShortCircuit sc={sc} on={on} /></>,
    n1: n1 && <OutageList n1={n1} on={on} busy={busy} scen={scen} fix={fix} />,
  };
  // the newest result is on top
  const order = (["screen", "sc", "n1"] as const).slice().sort((a, b) => Number(b === last) - Number(a === last));
  return (
    <>
      <button className="btn" disabled={busy} onClick={run}>Run N-1</button>{" "}
      <button className="btn" disabled={busy} onClick={runScreen}>Fast DC screen</button>{" "}
      <button className="btn" disabled={busy} onClick={runSc}>Short circuit</button>
      {n1 === undefined && screen === undefined && sc === undefined && <p className="sub">N-1 takes each branch and generator out, one at a time, and says what breaks.</p>}
      {order.map((k) => <Fragment key={k}>{parts[k]}</Fragment>)}
    </>
  );
}

function OutageList({ n1, on, busy, scen, fix }: { n1: NMinus1; on: Marking; busy: boolean; scen(edits: Edit[]): void; fix(element: string): void }) {
  return (
    <>
      <h3>N-1</h3>
      <Answer a={outageAnswer(n1)} />
      <Rows title="Fullest branch when this part goes out" hue="warm" span={[0, Math.max(100, ...n1.rows.map((r) => r.worst_loading?.[1] ?? 0))]} ends={["0 %", ""]} line={{ at: 100, name: "100 %" }} on={on}
        rows={[...n1.rows].sort((a, b) => outageRank(b) - outageRank(a)).map((r) => ({ name: r.element, text: r.worst_loading ? fmtLoading(r.worst_loading[1]) : "", at: r.worst_loading?.[1] ?? null, bad: outageBad(r) ? outageWord(r) : undefined }))} />
      {n1.not_run > 0 && <p className="sub">{n1.not_run} outages did not run: the time budget ended.</p>}
      {n1.rows.some((r) => r.islands > 1) && <p className="sub">Islands above 1: an island without the reference bus uses a local reference and ignores PMAX.</p>}
      {n1.skipped.length > 0 && <p className="sub">Skipped: {n1.skipped.join(", ")}</p>}
      <Fold label="All the numbers, and what to do about each outage">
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
      </Fold>
    </>
  );
}
