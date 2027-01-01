import { useEffect, useMemo, useState } from "react";
import { pendingPrograms, say, useStore } from "./store";
import { insideOf } from "./boxes";
import { blockLabel, boxBadge, controls, faultBadge, PAST, readings, sig, switchWord, useTags, writeTags, type Control } from "./live";
import { forcedTags } from "./ladder";
import { Ladder } from "./LadderDialog";
import { normalize, NORMALIZE_UNIT, ratingTag, type Normalize } from "./normalize";
import { spans } from "./plot";
import { defaultTags, Lanes, MAX_LANES, NormalizeSelect, Plot, PlotTagPicker } from "./PlotChart";
import { PlotWindow } from "./PlotWindow";
import { tagGroups } from "./tagGroups";

/** `● LIVE t=… · step x ms of dt ms · overruns n`, for the header. */
export function LiveStatus() {
  const { state } = useStore();
  const r = state.run;
  if (!r || !state.open) return null;
  const { speed, paused } = (state.live ?? r).clock ?? { speed: 1, paused: false };
  return (
    <span className="status">
      <span className="pill live">{state.live ? "◀◀ THE PAST" : paused ? "❚❚ PAUSED" : "● LIVE"}</span>
      <span className="mono">
        {" "}
        t={r.t.toFixed(1)} · step {sig(r.step_ms, 2)} ms of {sig((state.open.diagram.dt * 1000) / speed)} ms · overruns {r.overruns}
      </span>
    </span>
  );
}

function Num({ c, value, write }: { c: Extract<Control, { kind: "number" }>; value: number | undefined; write(v: number): void }) {
  const [text, setText] = useState<string>();
  const done = () => {
    const n = Number(text);
    if (text?.trim() && Number.isFinite(n) && n !== value) write(n);
    setText(undefined);
  };
  return (
    <input
      className="in"
      type="number"
      step="any"
      aria-label={c.tag}
      min={c.min ?? undefined}
      max={c.max ?? undefined}
      value={text ?? (value === undefined ? "" : sig(value, 6))}
      onFocus={() => setText(value === undefined ? "" : sig(value, 6))}
      onChange={(e) => setText(e.target.value)}
      onBlur={done}
      onKeyDown={(e) => e.key === "Enter" && e.currentTarget.blur()}
    />
  );
}

/** How many forces are on and the button that clears them; nothing with none. Without a `log`, a refusal is a toast. */
export function Forces({ log }: { log?(line: string): void }) {
  const { state, dispatch } = useStore();
  const o = state.open;
  const forced = forcedTags(state.run?.values ?? {});
  if (!o || forced.length === 0) return null;
  const toast = (text: string) => dispatch({ type: "toast", text });
  const clear = async () => {
    for (const tag of forced) log?.(`write ${tag} = 0`);
    try {
      for (const r of (await writeTags(o.name, forced.map((tag) => ({ tag, value: 0 })))).refused) (log ?? toast)(`refused ${r.tag}: ${r.reason}`);
    } catch (e) {
      toast(say(e));
    }
  };
  return (
    <div className="row">
      <span className="pill forced">{forced.length} forced</span>
      <button className="btn" onClick={() => void clear()}>
        Clear all forces
      </button>
    </div>
  );
}

/** The inspector while a run goes: a control for every writable tag the run has, and the event log. */
export function LivePanel() {
  const { state, dispatch } = useStore();
  const o = state.open;
  const run = state.run;
  const tags = useTags(o?.name ?? "", o?.rev ?? 0);
  const [log, setLog] = useState<string[]>([]);
  const [find, setFind] = useState("");
  const [ladder, setLadder] = useState<{ block: string; program: string }>();
  // a log belongs to one run of one diagram
  useEffect(() => setLog([]), [o?.name]);
  if (!o || !run) return <aside className="insp" />;

  const add = (line: string) => setLog((l) => [...l.slice(-199), `t=${run.t.toFixed(1)} ${line}`]);
  const write = async (tag: string, value: number | boolean) => {
    add(`write ${tag} = ${value}`);
    try {
      for (const r of (await writeTags(o.name, [{ tag, value }])).refused) add(`refused ${r.tag}: ${r.reason}`);
    } catch (e) {
      dispatch({ type: "toast", text: say(e) });
    }
  };
  // nothing is written to an earlier moment
  const past = state.live !== undefined;
  // the run's own tags: the diagram may have changed since it started
  // switches first, as breakers come before setpoints; a long list can be filtered by name
  const mine = controls(tags.filter((t) => t.tag in run.values && t.tag.includes(find.trim())))
    .sort((a, b) => Number(b.kind === "switch") - Number(a.kind === "switch"));
  return (
    <aside className="insp">
      {run.rev < o.rev && <div className="banner">Diagram changed since start: restart to apply{pendingPrograms(state) && ", or use Apply to run in the ladder"}</div>}
      <h2>Live controls</h2>
      <div className="sub">{past ? "You are looking at the past. Go on from here, or go back to now, to change something." : "Writes go through the same path an RTU uses"}</div>
      <fieldset disabled={past}>{!ladder && <Forces log={add} />}</fieldset>
      <input className="search" aria-label="Filter controls" placeholder="Filter tags…" value={find} onChange={(e) => setFind(e.target.value)} />
      <fieldset disabled={past}>
        {mine.length === 0 && <p className="sub">No writable tags.</p>}
        {mine.map((c) => (
          <div className="row" key={c.tag}>
            <span className="tag">{c.tag}</span>
            {c.kind === "switch" ? (
              <span className="swt">
                <span aria-hidden="true">{switchWord(c.tag, run.values[c.tag] === 1)}</span>
                <button
                  role="switch"
                  aria-label={c.tag}
                  aria-checked={run.values[c.tag] === 1}
                  className={`sw${run.values[c.tag] === 1 ? "" : " off"}`}
                  onClick={() => void write(c.tag, run.values[c.tag] !== 1)}
                />
              </span>
            ) : c.kind === "mode" ? (
              <select
                className="pick"
                aria-label={c.tag}
                value={Math.floor((run.values[c.tag] ?? 0) + 0.5)}
                onChange={(e) => void write(c.tag, Number(e.target.value))}
              >
                {c.modes.map((m, i) => (
                  <option key={m} value={i}>
                    {m}
                  </option>
                ))}
                {!(run.values[c.tag]! >= 0 && Math.floor(run.values[c.tag]! + 0.5) < c.modes.length) && (
                  <option value={Math.floor((run.values[c.tag] ?? 0) + 0.5)} hidden>
                    {`? (${sig(run.values[c.tag] ?? NaN)})`}
                  </option>
                )}
              </select>
            ) : (
              <Num c={c} value={run.values[c.tag]} write={(v) => void write(c.tag, v)} />
            )}
          </div>
        ))}
      </fieldset>
      {o.diagram.blocks.flatMap((b) => {
        const program = b.params?.program;
        return b.type === "plc" && typeof program === "string"
          ? [
              <button key={b.id} className="btn" onClick={() => setLadder({ block: b.id, program })}>
                View ladder {b.id}
              </button>,
            ]
          : [];
      })}
      {ladder && <Ladder key={ladder.block} name={ladder.program} block={ladder.block} onClose={() => setLadder(undefined)} />}
      <h3>Event log</h3>
      <div className="log" aria-label="Event log">
        {log.length === 0 ? <span className="sub">Nothing written yet.</span> : log.map((l, i) => <div key={i}>{l}</div>)}
      </div>
    </aside>
  );
}

/** The picked tags of a diagram outlive a reload of the page, as the run does. */
const picksKey = (name: string) => `ferrofire-plot:${name}`;
export function savedPicks(name: string): string[] | undefined {
  try {
    const p: unknown = JSON.parse(sessionStorage.getItem(picksKey(name)) ?? "null");
    return Array.isArray(p) ? p.filter((x) => typeof x === "string") : undefined;
  } catch {
    return undefined; // no storage, or not ours
  }
}
function savePicks(name: string, tags: string[]) {
  try {
    sessionStorage.setItem(picksKey(name), JSON.stringify(tags));
  } catch {
    // no storage: the picks last as long as the page
  }
}

/** The bottom drawer: rolling plots of the picked tags while a run goes, and the last run's until they are closed. */
export function LivePlots() {
  const { state, dispatch } = useStore();
  const o = state.open!;
  const run = state.run;
  const tags = useTags(o.name, o.rev);
  const { hist, picked } = state.plot;
  const [view, setView] = useState<"drawer" | "full" | "window">("drawer");
  // after Stop the last sample stands in for the run
  const end = hist[hist.length - 1];
  const values = run?.values ?? end?.v ?? {};
  const now = (state.live ?? run)?.t ?? end?.t ?? 0;
  // the moment that is looked at, when it is not now
  const at = state.live && run?.t;
  const live = useMemo(() => tags.filter((x) => x.tag in values), [tags, values]); // eslint-disable-line react-hooks/exhaustive-deps
  const groups = useMemo(() => tagGroups(live, o.diagram.blocks, state.registry), [live, o.diagram.blocks, state.registry]);
  // a fast run fills more of its past into the same width, and the last run all of it; a moment in the past is kept in the middle
  const long = Math.min(Math.max(run ? 120 * ((state.live ?? run).clock?.speed ?? 1) : now - (hist[0]?.t ?? 0), 120), PAST);
  const to = Math.max(long, at === undefined ? now : Math.min(now, at + long / 2));
  const range: [number, number] = [to - long, to];
  const shown = hist.filter((s) => s.t >= range[0] && s.t <= range[1]);
  const t = shown.map((s) => s.t);
  const series = (n: string) => shown.map((s) => s.v[n] ?? NaN);
  // the breakers and switches that did something, for the tag list; once a second is enough
  const flipped = useMemo(() => tags.filter((x) => x.kind === "binary" && spans(t, series(x.tag)).flips > 0).map((x) => x.tag), [tags, Math.floor(now), Math.floor(to)]); // eslint-disable-line react-hooks/exhaustive-deps
  const saved = useMemo(() => savedPicks(o.name), [o.name]);
  useEffect(() => {
    if (picked) savePicks(o.name, picked);
  }, [o.name, picked]);
  const chosen = picked ?? saved?.filter((n) => n in values) ?? defaultTags(live);
  // one that flipped is what a person looks for, so it is not left out in silence
  const missed = flipped.filter((n) => !chosen.includes(n));
  const [norm, setNorm] = useState<Normalize>("none");
  const kinds = useMemo(() => new Map(tags.map((x) => [x.tag, x.kind])), [tags]);
  const of = (kind: "analog" | "binary") => chosen.filter((n) => (kinds.get(n) ?? "analog") === kind);
  const rating = (n: string) => {
    const r = ratingTag(n, (x) => x in values);
    return r ? series(r) : undefined;
  };
  const analog = normalize(of("analog").map((n) => readings(o.diagram, tags, n, series(n), series)), norm, rating);
  const binary = of("binary").map((n) => ({ name: n, y: series(n) }));
  const fill = view !== "drawer";
  const content = (
    <div className={view === "drawer" ? "plots" : "plots fill"}>
      <div className="bar">
        <b>{state.live ? "The past" : run ? "Live" : "Last run"}</b>
        <PlotTagPicker
          tags={live}
          picked={chosen}
          groups={flipped.length ? [{ label: "flipped in this plot", tags: flipped }, ...groups] : groups}
          onChange={(tags) => dispatch({ type: "plotTags", tags })}
        />
        <NormalizeSelect value={norm} onChange={setNorm} />
        {missed.length > 0 && (
          <button className="btn" title={missed.slice(0, 20).join("\n")} onClick={() => dispatch({ type: "plotTags", tags: [...chosen, ...missed.slice(0, MAX_LANES)] })}>
            {missed.length} on/off {missed.length === 1 ? "tag" : "tags"} flipped: show {missed.length === 1 ? "it" : "them"}
          </button>
        )}
        {view !== "window" && (
          <>
            <button className="btn" onClick={() => setView(view === "full" ? "drawer" : "full")}>
              {view === "full" ? "Shrink plots" : "Expand plots"}
            </button>
            <button className="btn" onClick={() => setView("window")}>
              Open plots in a new window
            </button>
          </>
        )}
        {!run && (
          <button className="x" aria-label="Close plots" onClick={() => dispatch({ type: "plotClear" })}>
            ×
          </button>
        )}
      </div>
      <div className="plotrow">
        {analog.lines.length + binary.length === 0 && <p className="sub">Pick a tag to plot.</p>}
        {analog.lines.length > 0 && <Plot title="Analog tags" unit={NORMALIZE_UNIT[norm]} t={t} lines={analog.lines} range={range} fill={fill} at={at} />}
        {binary.length > 0 && <Lanes title="On/off tags" t={t} lines={binary} range={range} fill={fill} at={at} />}
      </div>
      {analog.skipped.length > 0 && <p className="sub">No rating, so not shown: {analog.skipped.join(", ")}</p>}
    </div>
  );
  return (
    <div className={view === "full" ? "drawer full" : "drawer"}>
      {view === "window" ? (
        <>
          <div className="plots">
            <p className="sub">Plots are open in another window.</p>
            <button className="btn" onClick={() => setView("drawer")}>
              Bring back
            </button>
          </div>
          <PlotWindow
            title={`Plots: ${o.name}`}
            onClose={(blocked) => {
              setView("drawer");
              if (blocked) dispatch({ type: "toast", text: "The browser blocked the plot window." });
            }}
          >
            {content}
          </PlotWindow>
        </>
      ) : (
        content
      )}
    </div>
  );
}

/** The mode name of a block's `<id>.fault` tag while it is not `ok`, for the node badge. Only a block with that tag in the run asks for tags. */
export function useFaultBadge(id: string): string | undefined {
  const { state } = useStore();
  const has = !!state.run && `${id}.fault` in state.run.values;
  const tags = useTags(has ? state.open?.name ?? "" : "", state.open?.rev ?? 0);
  return has && state.run ? faultBadge(tags, state.run.values, id) : undefined;
}

/** The worst state inside a subsystem during a run. */
export function useBoxBadge(id: string): string | undefined {
  const { state } = useStore();
  const { run, open } = state;
  const has = !!run && !!open && insideOf(open.diagram, id).some((b) => `${b}.fault` in run.values);
  const tags = useTags(has ? open.name : "", open?.rev ?? 0);
  return run && open ? boxBadge(open.diagram, tags, run, id) : undefined;
}

/** The values under a block, from the latest run event. */
export function useBlockLabel(id: string): string[] {
  const { state } = useStore();
  const order = state.open?.ports[id]?.filter((p) => p.dir === "Out").map((p) => p.name);
  return state.run ? blockLabel(state.run.ports, id, order) : [];
}
