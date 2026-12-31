import { useEffect, useMemo, useRef, useState } from "react";
import { api, linked, type Issue } from "./api";
import { around, boxOf, homeOf, nameOf } from "./boxes";
import { ArrangeMenu, GeographicDialog, keepInView } from "./ArrangeMenu";
import { inField, OpenContext, plcWithProgram } from "./BlockMenu";
import { Ladder } from "./LadderDialog";
import { FeederView } from "./FeederView";
import { DevicesDialog } from "./DevicesDialog";
import { Bundle, useBundle } from "./Bundle";
import { Canvas } from "./Canvas";
import { HardwareAsk, HardwareToggle } from "./HardwareDialog";
import { ImportDialog } from "./ImportDialog";
import { Inspector } from "./Inspector";
import { LessonsPanel } from "./LessonsPanel";
import { TutorPanel } from "./TutorPanel";
import { AnalyzePanel } from "./AnalyzePanel";
import { MoreMenu, useSmallScreen } from "./MoreMenu";
import { Forces, LivePanel, LivePlots, LiveStatus } from "./LivePanel";
import { LockView } from "./LockView";
import { disarmRun, issuesOf, startRun, stopRun } from "./live";
import { Palette } from "./Palette";
import { RangePanel } from "./RangePanel";
import { RangeView } from "./RangeView";
import { decoyAlerts, driftCounts, sendHost, useArm, useRange, useSync, type WriteRow } from "./rangeStore";
import { ImpactPlot } from "./ImpactPlot";
import { WriteFeed } from "./WriteFeed";
import { TimeBar } from "./TimeBar";
import { TemplateDialog } from "./TemplateDialog";
import { RunPanel } from "./RunPanel";
import { say, snapshot, useStore, type Open, type Step } from "./store";
import { Toasts } from "./Toasts";

const NEW = "\u0000new";
/** The open diagram of this browser tab, in sessionStorage. */
const OPEN = "ferrofire-open";
const canvasOf = (o: { model?: string } | undefined) => o !== undefined && o.model === undefined;

/** Undo or redo for a key press: Cmd or Ctrl with Z, with Shift+Z or with Y. None in a text field, which has its own, or in a dialog. */
export function stepKey(e: KeyboardEvent): Step | undefined {
  if (!(e.ctrlKey || e.metaKey) || e.altKey || e.defaultPrevented) return undefined;
  if (inField(e)) return undefined;
  const k = e.key.toLowerCase();
  if (k === "z") return e.shiftKey ? "redo" : "undo";
  return k === "y" && !e.shiftKey ? "redo" : undefined;
}

export function App() {
  const { state, dispatch, open, create, step, toggleTheme } = useStore();
  const [naming, setNaming] = useState(false);
  const [name, setName] = useState("");
  const [selected, setSelected] = useState<string>();
  const [dragFrom, setDragFrom] = useState<{ block: string; port: string }>();
  const [picked, setPicked] = useState<string[]>([]);
  const [kinds, setKinds] = useState(false);
  const [sim, setSim] = useState(false);
  const [importing, setImporting] = useState(false);
  // Hardware mode is off on every page load, and off again whenever the run ends or another diagram opens
  const [hardware, setHardware] = useState(false);
  useEffect(() => setHardware(false), [state.open?.name, state.run === undefined]);
  const hasHardware = !!state.open?.diagram.blocks.some((b) => state.registry.find((t) => t.name === b.type)?.group === "hardware");
  const [templating, setTemplating] = useState(false);
  const [lessons, setLessons] = useState(false);
  const [tutor, setTutor] = useState(false);
  const [analyze, setAnalyze] = useState(false);
  // with no run it has the Safety part only. The rest belongs to one run, so it closes when that run ends
  useEffect(() => { if (!state.run) setAnalyze(false); }, [state.run]);
  // a run takes the bottom drawer, and its plots stay there after Stop until Simulate or their own close
  useEffect(() => { if (state.run) setSim(false); }, [state.run === undefined]); // eslint-disable-line react-hooks/exhaustive-deps
  // Range mode swaps the diagram editor for the range network; it is a mode, not a route
  const [rangeMode, setRangeMode] = useState(false);
  const [rangeHost, setRangeHost] = useState<string>();
  const [focusedWrite, setFocusedWrite] = useState<WriteRow>();
  const { state: range, setConnected, openRange } = useRange();
  const arm = useArm();
  // the server ends the arm with the range it was for
  const pickRange = (dir: string) => openRange(dir).then(() => (arm.lost(), setRangeHost(undefined), setFocusedWrite(undefined)));
  // a link can name what to show: a diagram, or the Range view as it is. A reload shows the diagram that was open, whose run went on
  const [last] = useState(() => sessionStorage.getItem(OPEN) ?? undefined);
  useEffect(() => (state.open ? sessionStorage.setItem(OPEN, state.open.name) : sessionStorage.removeItem(OPEN)), [state.open?.name]); // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => {
    const follow = (e?: Event) => {
      const { diagram = e ? undefined : last, range } = linked();
      if (diagram) void open(diagram);
      // a link shows the view only: opening and connecting a range is for a person to press
      if (diagram || range) setRangeMode(range);
    };
    follow();
    window.addEventListener("hashchange", follow);
    return () => window.removeEventListener("hashchange", follow);
  }, [open, last]);
  const sync = useSync(range.range, range.connected);
  const drift = useMemo(() => driftCounts(sync.report), [sync.report]);
  const alerts = useMemo(() => decoyAlerts(range), [range.range, range.contacts, range.writes]); // eslint-disable-line react-hooks/exhaustive-deps
  // a block id means nothing in another diagram, and the simulate drawer belongs to one
  useEffect(() => {
    setSelected(undefined);
    setPicked([]);
    setSim(false);
  }, [state.open?.name]);
  const toast = (text: string) => dispatch({ type: "toast", text });
  const connectRange = (on: boolean) => void setConnected(on).catch((e) => toast(say(e)));
  // from the empty write feed to a tag that takes a value
  const [sendAsk, setSendAsk] = useState(0);
  const startSend = () => {
    setRangeHost(range.range ? sendHost(range.range, rangeHost) : undefined);
    setSendAsk((n) => n + 1);
  };
  // double-click, Enter on a node: select just that block and land on its parameters
  const [editRequest, setEditRequest] = useState(0);
  const editSeen = useRef(0);
  const editParameters = (id: string) => {
    setSelected(id);
    if (state.run) return toast("Stop the run to edit parameters.");
    // these panels sit over the inspector
    setAnalyze(false);
    setTutor(false);
    setLessons(false);
    setEditRequest((n) => n + 1);
  };
  // the ladder editor, opened from the header, a plc node or the block menu
  const [ladder, setLadder] = useState<{ block: string; program: string }>();
  const [ladderMenu, setLadderMenu] = useState(false);
  const openLadder = (id: string) => {
    const program = state.open?.diagram.blocks.find((b) => b.id === id)?.params?.program;
    if (typeof program === "string") setLadder({ block: id, program });
    else toast(`${id} has no ladder program.`);
  };
  // what the canvas shows in place of the diagram: the inside of its feeder. A run-only model has no block to open, so its feeder has a plain name
  const [entered, setEntered] = useState<string>();
  useEffect(() => setEntered(undefined), [state.open?.name]);
  const feederOf = (o: typeof state.open) => (o?.model !== undefined ? (/^[^#\n]*\bfeeder:/m.test(o.model) ? "feeder" : undefined) : o?.diagram.blocks.find((b) => b.type === "feeder")?.id);
  const inside = !rangeMode && entered !== undefined && entered === feederOf(state.open) ? entered : undefined;
  // the subsystem on show. One that is gone (an undo, another diagram) is the outer canvas
  const [box, setBox] = useState<string>();
  useEffect(() => setBox(undefined), [state.open?.name]);
  const d = state.open?.diagram;
  const scope = d && boxOf(d, box) ? box : undefined;
  /** Show the inside of `to`, or the outer canvas; `at` is selected there. */
  const goTo = (to: string | undefined, at?: string) => {
    setBox(to);
    setSelected(at);
    setPicked(at === undefined ? [] : [at]);
  };
  // from a list or a result: the block can be on another canvas
  const select = (id: string | undefined) => (id !== undefined && d ? goTo(homeOf(d, id), id) : setSelected(id));
  const openInside = (id: string) => (d && boxOf(d, id) ? goTo(id) : id === feederOf(state.open) ? setEntered(id) : openLadder(id));
  const plcs = !rangeMode && canvasOf(state.open) ? plcWithProgram(state.open!.diagram.blocks) : [];
  useEffect(() => setLadder(undefined), [state.open?.name]);
  const running = state.open?.name;
  // a run-only model has no canvas: it runs, but there is nothing to validate, simulate or arrange
  const canvas = !rangeMode && !inside && state.open !== undefined && state.open.model === undefined;
  useEffect(() => {
    if (!canvas) return;
    const onKey = (e: KeyboardEvent) => {
      const s = stepKey(e);
      if (!s) return;
      e.preventDefault();
      void step(s);
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [canvas, step]);
  const go = async () => {
    if (!running) return;
    try {
      dispatch({ type: "run", run: await startRun(running, hardware) });
    } catch (e) {
      // a diagram that does not load: mark where
      const issues = issuesOf(e);
      if (issues.length) dispatch({ type: "issues", name: running, issues });
      toast(issues[0]?.message ?? say(e));
      // a refused start must not leave the mode on for the next Run live: the operator confirms again
      setHardware(false);
    }
  };

  // the header folds and unfolds at 700px (a phone turned on its side), which remounts its buttons: what they open is held here
  const bundle = useBundle(rangeMode ? undefined : running);
  const hwShown = !rangeMode && !!state.open && !state.run && hasHardware;
  const [asking, setAsking] = useState(false);
  const [coords, setCoords] = useState(false);
  const [devices, setDevices] = useState(false);
  useEffect(() => setDevices(false), [canvas, running]);
  // a dialog goes when its button does, and does not come back with it
  useEffect(() => setAsking(false), [hwShown, running]);
  useEffect(() => setCoords(false), [canvas, running]);

  // the header's buttons, in groups: a small screen keeps run and issues in sight and puts the rest under More
  const small = useSmallScreen();
  const folded = small && !rangeMode;
  const history = (
    <>
      {canvas && (
        <>
          <button className="btn" aria-label="Undo" title="Undo your last edit (Cmd or Ctrl+Z)" disabled={!snapshot(state, "undo")} onClick={() => void step("undo")}>
            ↶
          </button>
          <button className="btn" aria-label="Redo" title="Redo (Shift+Cmd or Ctrl+Z)" disabled={!snapshot(state, "redo")} onClick={() => void step("redo")}>
            ↷
          </button>
        </>
      )}
    </>
  );
  const pill = (
    <>
      {canvas && <IssuePill issues={state.open!.issues} select={select} />}
    </>
  );
  const tools = (
    <>
      {canvas && (
        <button
          className="btn"
          onClick={() =>
            void api<{ issues: Issue[] }>("POST", `/api/diagrams/${encodeURIComponent(state.open!.name)}/validate`)
              .then((v) => dispatch({ type: "issues", name: state.open!.name, issues: v.issues }))
              .catch((e) => dispatch({ type: "toast", text: say(e) }))
          }
        >
          Validate
        </button>
      )}
      {canvas && (
        <button className="btn" aria-pressed={sim} disabled={!!state.run} onClick={() => setSim(!sim)}>
          Simulate
        </button>
      )}
      {plcs.length > 0 && (
        <span
          className="menu"
          onKeyDown={(e) => {
            if (e.key !== "Escape" || !ladderMenu) return;
            setLadderMenu(false);
            e.currentTarget.querySelector("button")?.focus();
          }}
        >
          <button
            className="btn"
            aria-haspopup={plcs.length > 1 ? "menu" : undefined}
            aria-expanded={plcs.length > 1 ? ladderMenu : undefined}
            onClick={() => (plcs.length > 1 ? setLadderMenu(!ladderMenu) : openLadder(plcs[0]!))}
          >
            Ladder{plcs.length > 1 ? " ▾" : ""}
          </button>
          {ladderMenu && plcs.length > 1 && (
            <div ref={keepInView} className="drop" role="menu">
              {plcs.map((id) => (
                <button
                  key={id}
                  role="menuitem"
                  className="btn"
                  autoFocus={id === plcs[0]}
                  onClick={() => {
                    setLadderMenu(false);
                    openLadder(id);
                  }}
                >
                  {id}
                </button>
              ))}
            </div>
          )}
        </span>
      )}
    </>
  );
  const hw = (
    <>
      {hwShown && <HardwareToggle on={hardware} onChange={setHardware} onAsk={() => setAsking(true)} />}
    </>
  );
  const run = (
    <>
      {!rangeMode && state.open &&
        (state.run ? (
          <button className="btn red" onClick={() => void stopRun(state.open!.name).catch((e) => toast(say(e)))}>
            ■ Stop
          </button>
        ) : (
          <button className="btn pri" onClick={() => void go()}>
            ▶ Run live
          </button>
        ))}
    </>
  );
  const rest = (
    <>
      {canvas && <ArrangeMenu picked={picked} scope={scope} kinds={kinds} onKinds={setKinds} onGeographic={() => setCoords(true)} />}
      {!rangeMode && state.open && <Bundle key={state.open.name} {...bundle} />}
      {canvas && (
        <button className="btn" onClick={() => setDevices(true)}>
          Devices…
        </button>
      )}
      {!rangeMode && (
        <>
          <button className="btn" onClick={() => setTemplating(true)}>
            New from template…
          </button>
          <button className="btn" aria-pressed={lessons} onClick={() => setLessons(!lessons)}>
            Lessons
          </button>
          <button className="btn" aria-pressed={tutor} onClick={() => setTutor(!tutor)}>
            Tutor
          </button>
          {state.open && (
            <button className="btn" aria-pressed={analyze} onClick={() => setAnalyze(!analyze)}>
              Analyze
            </button>
          )}
          <button className="btn" onClick={() => setImporting(true)}>
            Import…
          </button>
        </>
      )}
    </>
  );
  const theme = (
    <button className="theme" title="Dark / light" aria-label="Toggle theme" onClick={toggleTheme}>
      ◐
    </button>
  );
  return (
    <OpenContext.Provider value={openInside}>
      <header>
        <h1 className="logo">
          <b>ferro</b>fire studio
        </h1>
        <select
          className="sel"
          aria-label="Diagram"
          value={naming ? NEW : (state.open?.name ?? "")}
          onChange={(e) => {
            if (e.target.value === NEW) setNaming(true);
            else {
              setNaming(false);
              if (e.target.value) void open(e.target.value);
            }
          }}
        >
          <option value="" disabled>
            Choose a diagram
          </option>
          {state.diagrams.map((d) => (
            <option key={d.name} value={d.name}>
              {d.name}
            </option>
          ))}
          <option value={NEW}>New…</option>
        </select>
        {naming && (
          <form
            onSubmit={(e) => {
              e.preventDefault();
              void create(name).then(() => setNaming(false));
              setName("");
            }}
          >
            <input className="sel" autoFocus aria-label="New diagram name" placeholder="name" value={name} onChange={(e) => setName(e.target.value)} />
          </form>
        )}
        {state.open && <span className="sub">rev {state.open.rev}</span>}
        {folded ? (
          <>
            {pill}
            {/* an armed Hardware mode stays in sight next to Run */}
            {hardware && hw}
            {run}
            <MoreMenu>
              {history}
              {tools}
              {!hardware && hw}
              {rest}
              {theme}
            </MoreMenu>
          </>
        ) : (
          <>
            {history}
            {pill}
            {tools}
            {hw}
            {run}
            {rest}
          </>
        )}
        <button className="btn" aria-pressed={rangeMode} onClick={() => setRangeMode(!rangeMode)}>
          Range
        </button>
        <LiveStatus />
        {!folded && theme}
      </header>
      {!rangeMode && state.run && state.run.hardware !== "off" && (
        <div className={state.run.hardware === "armed" ? "hwbar" : "hwbar off"} role="status" aria-label="Hardware">
          {state.run.hardware === "armed" ? (
            <>
              <span>HARDWARE LIVE</span>
              <button className="btn" onClick={() => void disarmRun(state.open!.name).catch((e) => toast(say(e)))}>
                Disarm
              </button>
            </>
          ) : (
            <span>
              {state.run.hardware === "disarming"
                ? "Disarming: a device is not answering, it gets its safe values when it is back"
                : "Hardware disarmed: outputs hold their safe values"}
            </span>
          )}
        </div>
      )}
      {/* these panels and the Range view take the place of the live panel, which counts the forces */}
      {state.run && (rangeMode || analyze || tutor || lessons) && (
        <div className="forcebar">
          <Forces />
        </div>
      )}
      <main>
        {!rangeMode && !inside && <Palette selected={d && boxOf(d, selected) ? undefined : selected} scope={scope} from={dragFrom} />}
        <div className="center">
          {canvas && scope !== undefined && <Crumbs open={state.open!} scope={scope} goTo={goTo} />}
          <div className="canvas" aria-label={rangeMode ? "Range" : undefined}>
            {rangeMode ? (
              <RangeView state={range} theme={state.theme} selected={rangeHost} onSelect={setRangeHost} onConnect={connectRange} drift={drift} arm={arm} alerts={alerts} onOpen={pickRange} />
            ) : inside ? (
              <FeederView key={state.open!.name} block={inside} onBack={() => setEntered(undefined)} />
            ) : state.open?.model !== undefined ? (
              <>
                {feederOf(state.open) && <button className="btn goinside" onClick={() => setEntered("feeder")}>Look inside the feeder</button>}
                <pre className="sub" aria-label="Model text">
                  {state.open.model}
                </pre>
              </>
            ) : state.open ? (
              <Canvas key={scope ?? ""} open={state.open} scope={scope} selected={selected} onSelect={setSelected} onDragFrom={setDragFrom} onPick={setPicked} onEditParameters={editParameters} onLadder={openLadder} onInside={openInside} onOut={() => goTo(undefined)} kinds={kinds} />
            ) : (
              <p className="sub empty">Choose or create a diagram.</p>
            )}
          </div>
          {rangeMode && range.range && (
            <>
              <WriteFeed
                writes={range.writes}
                missed={range.missed}
                alerts={alerts}
                connected={range.connected}
                blind={range.range.nodes.filter((n) => n.role.startsWith("fd-") && !n.endpoints.control).map((n) => n.host)}
                onConnect={() => connectRange(true)}
                onSend={sendHost(range.range) ? startSend : undefined}
                onPick={setRangeHost}
                focused={focusedWrite}
                onFocus={(w) => (setFocusedWrite(w), setRangeHost(w.host))}
              />
              <ImpactPlot writes={range.writes} trace={range.trace} row={focusedWrite && range.writes.find((w) => w.host === focusedWrite.host && w.seq === focusedWrite.seq)} />
            </>
          )}
          {!rangeMode && state.run && (
            <>
              <LockView />
              <TimeBar key={state.run.name} />
            </>
          )}
          {!rangeMode && state.open && (state.run || (!sim && state.plot.name === state.open.name && state.plot.hist.length > 0)) && <LivePlots key={state.open.name} />}
          {canvas && !state.run && sim && <RunPanel key={state.open!.name} onClose={() => setSim(false)} />}
        </div>
        {rangeMode ? <RangePanel state={range} host={rangeHost} sync={sync} arm={arm} onConnect={connectRange} onSelect={setRangeHost} send={sendAsk} /> : analyze && state.open ? <AnalyzePanel key={state.open.name} name={state.open.name} live={state.run !== undefined} selected={selected} onMark={canvas ? select : undefined} onClose={() => setAnalyze(false)} /> : tutor ? <TutorPanel onClose={() => setTutor(false)} /> : lessons ? <LessonsPanel onClose={() => setLessons(false)} /> : state.run ? <LivePanel /> : canvas ? <Inspector selected={selected} editRequest={editRequest} editSeen={editSeen} /> : inside ? null : <aside />}
      </main>
      {asking && hwShown && <HardwareAsk name={state.open!.name} onChange={setHardware} onClose={() => setAsking(false)} />}
      {coords && canvas && <GeographicDialog picked={picked} scope={scope} onClose={() => setCoords(false)} />}
      {devices && canvas && <DevicesDialog onClose={() => setDevices(false)} />}
      {importing && <ImportDialog onClose={() => setImporting(false)} />}
      {templating && <TemplateDialog onClose={() => setTemplating(false)} />}
      {ladder && <Ladder key={ladder.block} name={ladder.program} block={ladder.block} onClose={() => setLadder(undefined)} />}
      <Toasts />
    </OpenContext.Provider>
  );
}

/** Where the canvas is when it shows the inside of a subsystem, and the ways out. */
function Crumbs({ open, scope, goTo }: { open: Open; scope: string; goTo(to: string | undefined, at?: string): void }) {
  const [here, ...above] = around(open.diagram, scope);
  return (
    <nav className="crumbs where" aria-label="Where you are">
      <button className="btn" onClick={() => goTo(above[0]?.id, scope)}>← Back</button>
      <button className="crumb" onClick={() => goTo(undefined)}>{open.name}</button>
      {above.reverse().map((s) => (
        <span key={s.id}>
          <span aria-hidden="true">› </span>
          <button className="crumb" onClick={() => goTo(s.id)}>{nameOf(s)}</button>
        </span>
      ))}
      <span aria-hidden="true">›</span>
      <b aria-current="page">{here && nameOf(here)}</b>
    </nav>
  );
}

function IssuePill({ issues: all, select }: { issues: Issue[]; select(id: string): void }) {
  const issues = all.filter((i) => i.severity !== "warning");
  if (issues.length === 0) return <span className="pill ok">valid</span>;
  const first = issues.find((i) => i.block !== null);
  const where = first?.block ? ` · ${first.path ?? first.block}${first.port ? "." + first.port : ""}` : "";
  const label = `${issues.length} ${issues.length === 1 ? "issue" : "issues"}${where}`;
  // the header cuts a long label off, so the title carries it too
  return (
    <button className="pill warn" title={[label, ...issues.map((i) => i.message)].join("\n")} onClick={() => first?.block && select(first.block)}>
      {label}
    </button>
  );
}
