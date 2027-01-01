import { useMemo, useState } from "react";
import { api, type Trace } from "./api";
import { issuesOf, readings, sensorFault, useTags } from "./live";
import { normalize, NORMALIZE_UNIT, ratingTag, type Normalize } from "./normalize";
import { defaultTags, Lanes, NormalizeSelect, Plot, PlotTagPicker } from "./PlotChart";
import { say, useStore } from "./store";
import { tagGroups } from "./tagGroups";

interface Write { t: string; tag: string; value: string }

/** `true` and `false` are bools, anything else a number; undefined when it is neither. */
export const parseValue = (s: string): number | boolean | undefined => {
  const v = s.trim();
  if (v === "true" || v === "false") return v === "true";
  return v !== "" && Number.isFinite(Number(v)) ? Number(v) : undefined;
};

/** The bottom drawer for Simulate: seconds, timed writes and tags in; one plot per kind of tag out. */
export function RunPanel({ onClose }: { onClose(): void }) {
  const { state, dispatch } = useStore();
  const o = state.open!;
  const tags = useTags(o.name, o.rev);
  const [seconds, setSeconds] = useState("60");
  const [writes, setWrites] = useState<Write[]>([]);
  const [picked, setPicked] = useState<string[]>();
  const [busy, setBusy] = useState(false);
  const [trace, setTrace] = useState<Trace & { tags: string[] }>();
  const [norm, setNorm] = useState<Normalize>("none");
  const groups = useMemo(() => tagGroups(tags, o.diagram.blocks, state.registry), [tags, o.diagram.blocks, state.registry]);
  const chosen = picked ?? defaultTags(tags);
  const writable = tags.filter((t) => t.writable);
  const edit = (i: number, w: Partial<Write>) => setWrites((ws) => ws.map((x, j) => (j === i ? { ...x, ...w } : x)));

  const run = async () => {
    const secs = Number(seconds);
    const sent = [];
    for (const w of writes.filter((x) => x.tag)) {
      const value = parseValue(w.value);
      if (value === undefined || w.t.trim() === "" || !Number.isFinite(Number(w.t))) {
        dispatch({ type: "toast", text: `Write to ${w.tag}: t and value must be numbers (value may be true or false)` });
        return;
      }
      sent.push({ t: Number(w.t), tag: w.tag, value });
    }
    setBusy(true);
    try {
      // the ratings ride along, so Percent of rating works without a new run, and the fault tag of a sensor, so its gaps show
      const known = (x: string) => tags.some((t) => t.tag === x);
      const more = chosen.flatMap((n) => [ratingTag(n, known), sensorFault(o.diagram, n)].filter((x) => x !== undefined)).filter((r, i, a) => !chosen.includes(r) && a.indexOf(r) === i);
      const r = await api<Trace>("POST", `/api/diagrams/${encodeURIComponent(o.name)}/simulate`, { seconds: secs, writes: sent, tags: [...chosen, ...more] });
      setTrace({ ...r, tags: chosen });
    } catch (e) {
      const issues = issuesOf(e);
      // a diagram that does not load: show where on the canvas
      if (issues.length) dispatch({ type: "issues", name: o.name, issues });
      dispatch({ type: "toast", text: issues[0]?.message ?? say(e) });
    } finally {
      setBusy(false);
    }
  };

  const kind = (n: string) => tags.find((x) => x.tag === n)?.kind ?? "analog";
  const names = trace ? trace.tags.filter((n) => n in trace.series) : [];
  const rating = (n: string) => {
    const r = ratingTag(n, (x) => !!trace && x in trace.series);
    return r ? trace!.series[r] : undefined;
  };
  const numbers = names.filter((n) => kind(n) === "analog").map((n) => readings(o.diagram, tags, n, trace!.series[n]!, (x) => trace!.series[x]));
  const analog = normalize(numbers, norm, rating);
  const binary = names.filter((n) => kind(n) === "binary").map((n) => ({ name: n, y: trace!.series[n]! }));
  return (
    <div className="drawer sim">
      <div className="simin">
        <div className="bar">
          <b>Simulate</b>
          <button className="x" aria-label="Close" onClick={onClose}>
            ×
          </button>
        </div>
        <label className="fld">
          seconds
          <input className="in" type="number" min="0" step="any" value={seconds} onChange={(e) => setSeconds(e.target.value)} aria-label="Seconds" />
        </label>
        <PlotTagPicker tags={tags} picked={chosen} groups={groups} onChange={setPicked} />
        <NormalizeSelect value={norm} onChange={setNorm} />
        <h2>Timed writes</h2>
        {writes.map((w, i) => (
          <div className="wr" key={i}>
            <input className="in" aria-label="Write time" placeholder="t" value={w.t} onChange={(e) => edit(i, { t: e.target.value })} />
            <select className="pick" aria-label="Write tag" value={w.tag} onChange={(e) => edit(i, { tag: e.target.value, value: "" })}>
              <option value="">tag…</option>
              {writable.map((t) => (
                <option key={t.tag}>{t.tag}</option>
              ))}
            </select>
            {(() => {
              const modes = writable.find((t) => t.tag === w.tag)?.modes;
              return modes?.length ? (
                <select className="pick" aria-label="Write value" value={w.value} onChange={(e) => edit(i, { value: e.target.value })}>
                  <option value="">mode…</option>
                  {modes.map((m, k) => (
                    <option key={m} value={String(k)}>
                      {m}
                    </option>
                  ))}
                </select>
              ) : (
                <input className="in" aria-label="Write value" placeholder="value" value={w.value} onChange={(e) => edit(i, { value: e.target.value })} />
              );
            })()}
            <button className="x" aria-label="Remove write" onClick={() => setWrites(writes.filter((_, j) => j !== i))}>
              ×
            </button>
          </div>
        ))}
        <button className="btn" onClick={() => setWrites([...writes, { t: "", tag: "", value: "" }])}>
          + write
        </button>{" "}
        <button className="btn pri" disabled={busy} onClick={() => void run()}>
          {busy ? "Running…" : "Run"}
        </button>
      </div>
      <div className="plots">
        {!trace && <p className="sub">Pick tags and press Run.</p>}
        {trace && (
          <div className="plotrow">
            {analog.lines.length > 0 && <Plot title="Analog tags" unit={NORMALIZE_UNIT[norm]} t={trace.t} lines={analog.lines} />}
            {binary.length > 0 && <Lanes title="On/off tags" t={trace.t} lines={binary} />}
          </div>
        )}
        {analog.skipped.length > 0 && <p className="sub">No rating, so not shown: {analog.skipped.join(", ")}</p>}
        {trace && trace.refused.length > 0 && (
          <div className="refused" aria-label="Refused writes">
            <b>Refused</b>
            {trace.refused.map((r, i) => (
              <div key={i}>{r}</div>
            ))}
          </div>
        )}
      </div>
    </div>
  );
}
