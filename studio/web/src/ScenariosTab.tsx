import { useState } from "react";
import type { Delta, Edit, PowerReport, ScenarioReply, TagInfo } from "./api";
import { byChange, comparePlots, editLabel, failBanner, fmtChange, fmtLoading, fmtNum, powerElements } from "./analyze";
import { scenarioAnswer } from "./answers";
import { Answer, Fold, Rows, type Marking } from "./Pictures";
import { Violations } from "./Violations";
import { Plot } from "./PlotChart";
import { parseValue } from "./RunPanel";

export interface Scen {
  tags: TagInfo[];
  list: Edit[][];
  /** the last replies of this session, by `key` of the edits */
  results: Record<string, ScenarioReply>;
  shown: string | undefined;
  busy: boolean;
  err: string | undefined;
  runScenario(edits: Edit[]): void;
  rerun(edits: Edit[]): void;
  show(key: string): void;
  remove(i: number): void;
  plot(tags: string[]): void;
  on?: Marking;
}

export const keyOf = (edits: Edit[]): string => JSON.stringify(edits);

type EditKind = "Outage" | "Generator out" | "Load growth" | "Tag write";

function Form({ tags, busy, run }: Pick<Scen, "tags" | "busy"> & { run(edits: Edit[]): void }) {
  const branches = powerElements(tags, "branch");
  const gens = powerElements(tags, "generator");
  const writable = tags.filter((t) => t.writable).map((t) => t.tag);
  const kinds: EditKind[] = [...(branches.length ? (["Outage", ...(gens.length ? ["Generator out" as const] : []), "Load growth"] as EditKind[]) : []), "Tag write"];
  const [kind, setKind] = useState<EditKind>("Outage");
  const [element, setElement] = useState("");
  const [factor, setFactor] = useState("1.1");
  const [tag, setTag] = useState("");
  const [value, setValue] = useState("");
  const [draft, setDraft] = useState<Edit[]>([]);
  const [bad, setBad] = useState<string>();
  const k = kinds.includes(kind) ? kind : kinds[0]!;
  const elements = k === "Outage" ? branches : gens;
  const target = tag || writable[0];
  const modes = tags.find((t) => t.tag === target)?.modes;
  const add = () => {
    const f = Number(factor);
    const v = modes?.length ? (modes.includes(value) ? value : undefined) : parseValue(value);
    const e: Edit | string =
      k === "Load growth" ? (Number.isFinite(f) && f > 0 ? { kind: "load_scale", factor: f } : "The load factor must be a number above 0.")
      : k === "Tag write" ? (!target ? "This diagram has no writable tag." : v === undefined ? (modes?.length ? `Choose a mode: ${modes.join(", ")}.` : "The value must be a number, true or false.") : { kind: "write", tag: target, value: v })
      : { kind: "outage", element: element || elements[0]! };
    if (typeof e === "string") return setBad(e);
    setBad(undefined);
    setDraft([...draft, e]);
  };
  return (
    <form onSubmit={(ev) => { ev.preventDefault(); run(draft); setDraft([]); }}>
      <label>Edit <select aria-label="Edit" value={k} onChange={(e) => { setKind(e.target.value as EditKind); setElement(""); }}>{kinds.map((x) => <option key={x}>{x}</option>)}</select></label>{" "}
      {(k === "Outage" || k === "Generator out") && <label>Element <select aria-label="Element" value={element} onChange={(e) => setElement(e.target.value)}>{elements.map((x) => <option key={x}>{x}</option>)}</select></label>}
      {k === "Load growth" && <label>Load factor <input aria-label="Load factor" value={factor} size={5} onChange={(e) => setFactor(e.target.value)} /></label>}
      {k === "Tag write" && (
        <>
          <label>Tag <select aria-label="Tag" value={tag} onChange={(e) => { setTag(e.target.value); setValue(""); }}>{writable.map((x) => <option key={x}>{x}</option>)}</select></label>{" "}
          <label>Value {modes?.length
            ? <select aria-label="Value" value={value} onChange={(e) => setValue(e.target.value)}><option value="">mode…</option>{modes.map((m) => <option key={m}>{m}</option>)}</select>
            : <input aria-label="Value" value={value} size={8} onChange={(e) => setValue(e.target.value)} />}</label>
        </>
      )}{" "}
      <button type="button" className="btn" onClick={add}>Add edit</button>
      {bad !== undefined && <p className="err" role="alert">{bad}</p>}
      <ul>
        {draft.map((e, i) => (
          <li key={i}>{editLabel(e)} <button type="button" className="btn" aria-label={`Remove ${editLabel(e)} from the draft`} onClick={() => setDraft(draft.filter((_, j) => j !== i))}>remove</button></li>
        ))}
      </ul>
      <button className="btn" disabled={busy || draft.length === 0}>Run scenario</button>
    </form>
  );
}

const ROW = (cells: (string | number)[]) => cells.map((c, i) => <td key={i}>{c}</td>);

function PowerCompare({ base, scenario, delta, plot, on }: { base: PowerReport; scenario: PowerReport; delta: Delta | null; plot(tags: string[]): void; on?: Marking }) {
  if (delta === null) {
    const [bad, text] = scenario.converged ? [base, "the base case"] : [scenario, "the scenario"];
    return (
      <>
        <p className="err" role="alert">{failBanner(bad.error)}</p>
        <p className="sub">No change table: {text} did not converge.</p>
      </>
    );
  }
  const t = delta.totals;
  const buses = delta.buses.map((d, i) => ({ name: base.buses[i]!.tag, b: base.buses[i]!.vm, s: scenario.buses[i]!.vm, d: d.vm }));
  const branches = delta.branches.map((d, i) => ({ name: d.device, b: base.branches[i]!.mva, s: scenario.branches[i]!.mva, d: d.mva, loading: scenario.branches[i]!.loading }));
  const full = byChange(branches, (r) => r.d).filter((r) => r.loading !== null);
  const was = new Map(base.branches.map((b) => [b.device, b.loading]));
  const volts = byChange(buses, (r) => r.d);
  const [lo, hi] = [Math.min(...volts.flatMap((v) => [v.b, v.s])) - 0.005, Math.max(...volts.flatMap((v) => [v.b, v.s])) + 0.005];
  const key = <><i className="was" />before &nbsp;</>;
  return (
    <>
      <Answer a={scenarioAnswer(base, scenario, delta.added, delta.removed)} />
      {volts.length > 0 && (
        <Rows title="Voltage, the largest change first" dots span={[lo, hi]} ends={[`${fmtNum(lo, 2)} pu`, `${fmtNum(hi, 2)} pu`]} on={on} legend={<>{key}<i className="dot" />after</>}
          rows={volts.map((v) => ({ name: v.name.replace(/\.voltage$/, ""), text: `${fmtNum(v.s)} pu (${fmtChange(v.d)})`, at: v.s, was: v.b }))} />
      )}
      {full.length > 0 && (
        <Rows title="Loading, the largest change first" hue="warm" span={[0, Math.max(100, ...full.map((r) => r.loading!))]} ends={["0 %", ""]} line={{ at: 100, name: "100 %" }} on={on} legend={key}
          rows={full.map((r) => ({ name: r.name, text: fmtLoading(r.loading), at: r.loading, was: was.get(r.name) ?? undefined, bad: r.loading! > 100 ? "over its rating" : undefined }))} />
      )}
      <Fold>
      <p className="sub">
        Load {fmtNum(base.totals.load_mw, 1)} MW to {fmtNum(scenario.totals.load_mw, 1)} MW ({fmtChange(t.load_mw, 1)}), loss {fmtNum(base.totals.loss_mw, 2)} MW to {fmtNum(scenario.totals.loss_mw, 2)} MW ({fmtChange(t.loss_mw, 2)}). Loading is against RATE_A.
      </p>
      <table aria-label="Bus changes">
        <thead><tr><th>Bus</th><th>V base</th><th>V scenario</th><th>Change</th></tr></thead>
        <tbody>{byChange(buses, (r) => r.d).map((r) => <tr key={r.name}>{ROW([r.name, fmtNum(r.b), fmtNum(r.s), fmtChange(r.d)])}</tr>)}</tbody>
      </table>
      <table aria-label="Branch changes">
        <thead><tr><th>Branch</th><th>MVA base</th><th>MVA scenario</th><th>Change</th><th>Loading</th></tr></thead>
        <tbody>{byChange(branches, (r) => r.d).map((r) => <tr key={r.name}>{ROW([r.name, fmtNum(r.b, 1), fmtNum(r.s, 1), fmtChange(r.d, 1), fmtLoading(r.loading)])}</tr>)}</tbody>
      </table>
      </Fold>
      <h3>New violations</h3>
      <Violations rep={{ violations: delta.added }} plot={plot} label="New violations" />
      <h3>Cleared violations</h3>
      <Violations rep={{ violations: delta.removed }} plot={plot} label="Cleared violations" />
    </>
  );
}

function Result({ r, plot, on }: { r: ScenarioReply; plot(tags: string[]): void; on?: Marking }) {
  if (r.path === "power") return <PowerCompare base={r.base} scenario={r.scenario} delta={r.delta} plot={plot} on={on} />;
  return (
    <>
      <p className="sub">Preview from the initial state: {r.seconds} s of model time on the saved diagram. The live run does not change.</p>
      {comparePlots(r.base, r.scenario).map((p) => <Plot key={p.tag} title={p.tag} t={r.scenario.t} lines={p.lines} />)}
      {r.scenario.refused.length > 0 && <p className="sub">Refused writes: {r.scenario.refused.join(", ")}</p>}
    </>
  );
}

/** The Scenarios tab: build a what-if, run it, and compare it with the base case. */
export function ScenariosTab(s: Scen) {
  const reply = s.shown === undefined ? undefined : s.results[s.shown];
  return (
    <>
      <Form tags={s.tags} busy={s.busy} run={s.runScenario} />
      <p className="sub" role="status" aria-live="polite" style={s.busy ? undefined : { margin: 0 }}>{s.busy ? "Running scenario..." : ""}</p>
      {s.err !== undefined && <p className="err" role="alert">{s.err}</p>}
      <h3>Scenarios</h3>
      {s.list.length === 0 && <p className="sub">No scenarios yet</p>}
      <ul>
        {s.list.map((edits, i) => {
          const name = edits.map(editLabel).join(", ");
          const key = keyOf(edits);
          return (
            <li key={i}>
              {name}{" "}
              <button className="btn" aria-label={`Show ${name}`} disabled={!(key in s.results)} onClick={() => s.show(key)}>Show</button>{" "}
              <button className="btn" aria-label={`Run again ${name}`} disabled={s.busy} onClick={() => s.rerun(edits)}>Run again</button>{" "}
              <button className="btn" aria-label={`Remove ${name}`} onClick={() => s.remove(i)}>Remove</button>
            </li>
          );
        })}
      </ul>
      {reply !== undefined && <Result r={reply} plot={s.plot} on={s.on} />}
    </>
  );
}
