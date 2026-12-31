import { useEffect, useMemo, useState } from "react";
import { findMargin, loadSafety, proveRules, type Margin, type MarginAsk, type Proofs, type ProofReply, type Safety, type SafetyRtus } from "./api";
import { easier, marginAnswer, names, personOf, proveAnswer, secs, weakCount, weakMoments } from "./answers";
import { sig } from "./live";
import { paintOf, type Paint } from "./paint";
import { Answer, Fold } from "./Pictures";
import { Plot } from "./PlotChart";
import { blockOf, casesFor, limitLine, rulesFor, spelled, type Rule } from "./safety";
import { say, useStore } from "./store";

const key = (name: string) => `ferrofire-safety:${name}`;
const stored = (name: string): Rule[] | undefined => {
  try {
    const v: unknown = JSON.parse(localStorage.getItem(key(name)) ?? "null");
    return Array.isArray(v) ? v.filter((r): r is Rule => typeof r?.name === "string" && typeof r?.rule === "string") : undefined;
  } catch {
    return undefined;
  }
};

/** Where the writes go through, and what was left out. */
function Through({ rtus }: { rtus: SafetyRtus }) {
  const from = { devices: `Writes go through ${names(rtus.names)}, from the devices of this diagram.`, files: `Writes go through ${names(rtus.names)}, from the config files beside the model.`, made: "This model has no RTU, so the test uses one that can write every input. Add your RTU under Devices to test the real one." }[rtus.from];
  return <p className="sub">{from}{rtus.left.length > 0 && ` Left out: ${rtus.left.join("; ")}.`}</p>;
}

/** One rule: a cell for each moment, tall and red where one write is enough. */
function Strip({ rule, proof, picked, pick }: { rule: Rule; proof: ProofReply; picked: boolean; pick(): void }) {
  if ("error" in proof)
    return (
      <div className="strip">
        <b>{rule.name}</b> <span className="sub">{rule.means ?? rule.rule}</span>
        <p className="err" role="alert">{proof.error}</p>
      </div>
    );
  const cells = weakMoments(proof);
  const n = weakCount(proof);
  return (
    <button type="button" className="strip" aria-pressed={picked} onClick={pick}>
      <span className="striphead">
        <b>{rule.name}</b> <span className="sub">{rule.means ?? rule.rule}</span>
        <b className="count"><span className="sr-only">one write is enough: </span>{proof.result === "true without a write" ? "happens by itself" : `${n} of ${cells.length} moments`}</b>
      </span>
      <span className="cells" aria-hidden="true">
        {cells.map((weak, i) => <i key={i} className={weak ? "weak" : ""} title={`${secs(i * proof.searched.every)}: ${weak ? "one write is enough" : "no single write does it"}`} />)}
      </span>
    </button>
  );
}

/** The writes that break the picked rule, and when. */
function Writes({ rule, proof }: { rule: Rule; proof: Exclude<ProofReply, { error: string }> }) {
  return (
    <>
      <h3>How to break it: {rule.name}</h3>
      <p className="sub">Rule: <code>{proof.never}</code></p>
      {proof.result === "true without a write" && <p>The rule is true {secs(proof.without_a_write?.from ?? 0)} into the run with no write. Change the rule so that it is false in a normal run.</p>}
      {proof.result === "none found" && <p>{proof.searched.runs} runs, each with one write: none of them makes it true.</p>}
      {proof.findings.length > 0 && (
        <table aria-label={`Writes that break ${rule.name}`}>
          <thead><tr><th>One write</th><th>Works at</th><th>Through</th></tr></thead>
          <tbody>
            {proof.findings.map((f) => (
              <tr key={`${f.rtu_point} ${f.value}`}>
                <td>{f.provider_tag} = {sig(f.value)}</td>
                <td>{f.moments.map(([a, b]) => (a === b ? secs(a) : `${secs(a)} to ${secs(b)}`)).join(", ")}</td>
                <td className="wrap">{f.rtu_point}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
      <Fold label="What was tried">
        <p className="sub">{proof.searched.runs} runs of {secs(proof.searched.for)}, one write each, at {proof.searched.moments} moments. {proof.searched.points.length} points of the RTUs were tried.</p>
        {proof.not_searched.length > 0 && <p className="sub">Not tried: {proof.not_searched.join("; ")}</p>}
        {proof.note.split("\n").map((l) => <p key={l} className="sub">{l}</p>)}
      </Fold>
    </>
  );
}

/** The rules under each other on one time axis, and under them what the plant does with no write. */
function Compare({ asked, reply, pick, setPick }: { asked: Rule[]; reply: Proofs; pick: number; setPick(i: number): void }) {
  const rows = asked.map((rule, i) => ({ name: rule.name, rule, proof: reply.results[i]! }));
  const long = rows.flatMap((r) => ("error" in r.proof ? [] : [r.proof.searched.for]))[0] ?? 0;
  const moves = (reply.quiet?.lines ?? []).filter((l) => Math.max(...l.v) - Math.min(...l.v) > 1e-3 * Math.max(1, ...l.v.map(Math.abs)));
  const chosen = rows[pick];
  return (
    <>
      <Answer a={proveAnswer(rows)} />
      <p className="sub key2"><i className="weak" /> one write is enough &nbsp; <i /> no single write does it</p>
      <div className="strips">
        {rows.map((r, i) => <Strip key={i} rule={r.rule} proof={r.proof} picked={i === pick} pick={() => setPick(i)} />)}
        <div className="ticks sub" aria-hidden="true">{[0, 0.25, 0.5, 0.75, 1].map((f) => <span key={f}>{secs(long * f)}</span>)}</div>
      </div>
      {reply.quiet && moves.length > 0 && <Plot title="Why: what the plant does with no write" t={reply.quiet.t} lines={moves.map((l) => ({ name: l.tag, y: l.v }))} range={[0, long]} height={130} />}
      {reply.quiet && moves.length === 0 && <p className="sub">With no write nothing moves in this time, so each moment is like the next one.</p>}
      {chosen && !("error" in chosen.proof) && <Writes rule={chosen.rule} proof={chosen.proof} />}
    </>
  );
}

/** The time after the event: what a person has, what the command takes, and what is too late. */
export function Left({ m }: { m: Margin }) {
  if (m.result === "limit holds" || m.breaks === null) return null;
  const last = m.result === "last moment" ? (m.last ?? 0) : 0;
  const rows = m.layers.filter((l) => l.delay !== null && l.left !== null).map((l) => ({ name: l.layer === "HMI person" ? "A person" : l.layer === "RTU logic" ? "The RTU by itself" : l.layer, free: Math.max(0, l.left!), delay: l.delay!, left: l.left! }));
  const end = Math.max(m.breaks, last, ...rows.map((r) => r.free + r.delay)) * 1.04 || 1;
  const x = (v: number) => `${(v / end) * 100}%`;
  const bar = (r: { name: string; free: number; delay: number; left: number }) => (
    <div className="leftbar" key={r.name} role="img" aria-label={`${r.name}: ${r.left < 0 ? `${secs(-r.left)} too late` : `${secs(r.left)} to act`}`}>
      <span className="rn">{r.name}</span>
      <span className="time">
        <i className="late" style={{ left: x(last), width: x(m.breaks! - last) }} />
        {r.free > 0 && <i className="free" style={{ left: 0, width: x(r.free) }} />}
        <i className="way" style={{ left: x(r.free), width: x(r.delay) }} />
      </span>
      <b>{r.left < 0 ? `${secs(-r.left)} too late` : secs(r.left)}</b>
    </div>
  );
  return (
    <section className="lefts" aria-label="From the event to the broken limit">
      <h3>From the event to the broken limit</h3>
      <p className="sub key2"><i className="free" /> time to decide &nbsp; <i className="way" /> the command is on its way &nbsp; <i className="late" /> too late</p>
      {rows.length > 0 ? rows.map(bar) : (
        <div className="leftbar" role="img" aria-label="No time to act">
          <span className="rn">Anybody</span>
          <span className="time"><i className="late" style={{ left: 0, width: x(m.breaks) }} /></span>
          <b>no time</b>
        </div>
      )}
      <div className="leftbar ends" aria-hidden="true">
        <span />
        <span className="time">
          <span style={{ left: 0 }}>event</span>
          {last > 0 && <span className={last > end / 2 ? "at back" : "at"} style={{ left: x(last) }}>{secs(last)} last moment</span>}
          <span className="at back end" style={{ left: x(m.breaks) }}>{secs(m.breaks)} limit breaks</span>
        </span>
        <span />
      </div>
    </section>
  );
}

function MarginView({ m }: { m: Margin }) {
  const act = (a: number | null) => (a === null ? "nobody acts" : `${m.action} at ${secs(a)}`);
  const person = personOf(m);
  return (
    <>
      <Answer a={marginAnswer(m)} />
      <Left m={m} />
      {m.curve && <Plot title={m.curve.tag} t={m.curve.t} lines={m.curve.lines.map((l) => ({ name: act(l.act), y: l.v }))} height={170} limit={limitLine(m.limit)} />}
      <Fold label="What the time is made of">
        {person && (
          <table aria-label="Delays of a person">
            <thead><tr><th>On the way</th><th>At most</th></tr></thead>
            <tbody>{Object.entries(person.parts).map(([k, v]) => <tr key={k}><td>{k}</td><td>{v === null ? "-" : secs(v)}</td></tr>)}</tbody>
          </table>
        )}
        {m.note.split("\n").map((l) => <p key={l} className="sub">{l}</p>)}
        <p className="sub">An OPC script is not judged here. For that, use <code>ferrofire margin --opc</code> on the command line.</p>
      </Fold>
    </>
  );
}

const ASK: MarginAsk = { event: "", limit: "", action: "", hmi_poll: 5 };

/** The Safety tab: can one write break a rule, and when; and how long there is to act. Both run the saved model by itself, so the
 * live run and the range do not feel them. */
export function SafetyTab({ name, open, selected, onMark, onPaint }: { name: string; open: boolean; selected?: string; onMark?(block: string): void; onPaint(p: Paint | undefined): void }) {
  const { state } = useStore();
  const rev = state.open?.rev;
  const [look, setLook] = useState<Safety>();
  const [err, setErr] = useState<string>();
  const [busy, setBusy] = useState<"prove" | "margin">();
  const [rules, setRules] = useState<Rule[]>([]);
  const [draft, setDraft] = useState({ name: "", rule: "" });
  const [time, setTime] = useState("60");
  const [proofs, setProofs] = useState<{ asked: Rule[]; reply: Proofs }>();
  const [pick, setPick] = useState(0);
  const [ask, setAsk] = useState(ASK);
  const [margin, setMargin] = useState<Margin>();
  useEffect(() => {
    if (!open) return;
    let live = true;
    loadSafety(name).then(
      (l) => {
        if (!live) return;
        const tags = l.tags.map((t) => t.tag);
        setLook(l);
        setErr(undefined);
        setRules((r) => (r.length > 0 ? r : (stored(name) ?? rulesFor(tags, l.blocks))));
        setAsk((a) => (a === ASK ? (casesFor(tags)[0]?.ask ?? a) : a));
      },
      (e) => live && setErr(say(e)),
    );
    return () => void (live = false);
  }, [name, open, rev]);
  const save = (next: Rule[]) => {
    setRules(next);
    try {
      localStorage.setItem(key(name), JSON.stringify(next));
    } catch { /* a private window has no storage: the rules last as long as the tab */ }
  };
  const run = async <T,>(what: "prove" | "margin", call: () => Promise<T>, keep: (r: T) => void) => {
    setBusy(what);
    setErr(undefined);
    try {
      keep(await call());
    } catch (e) {
      setErr(say(e));
    } finally {
      setBusy(undefined);
    }
  };
  const blocks = look?.blocks ?? {};
  const prove = () =>
    run("prove", () => proveRules(name, rules.map((r) => spelled(r.rule, blocks)), Number(time)), (reply) => {
      setProofs({ asked: rules, reply });
      // the easiest one first
      setPick(reply.results.map((_, i) => i).sort((a, b) => easier(reply.results[a]!, reply.results[b]!))[0] ?? 0);
    });
  const act = () => run("margin", () => findMargin(name, { ...ask, event: ask.event.trim(), limit: spelled(ask.limit, blocks), action: ask.action.trim() }), setMargin);

  // where the picked rule is weak, on the canvas
  const proof = proofs?.reply.results[pick];
  const paint = useMemo(() => {
    if (!proof || "error" in proof) return undefined;
    const at = proof.findings.map((f) => [blockOf(f.provider_tag, blocks, state.open?.diagram.blocks ?? []), f] as const).filter((x) => x[0] !== undefined);
    return paintOf([{ title: "", values: at.map(([b, f]) => ({ name: b!, v: null, text: `= ${sig(f.value)}`, mark: "one write" })) }], Object.fromEntries(at.map(([b]) => [b!, b!])));
  }, [proof, look]); // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => void onPaint(paint), [paint]); // eslint-disable-line react-hooks/exhaustive-deps
  const choose = (i: number) => {
    setPick(i);
    const p = proofs?.reply.results[i];
    const b = p && !("error" in p) && p.findings[0] && blockOf(p.findings[0].provider_tag, blocks, state.open?.diagram.blocks ?? []);
    if (b && b !== selected) onMark?.(b);
  };

  const cases = casesFor(look?.tags.map((t) => t.tag) ?? []);
  const field = (label: string, k: "event" | "limit" | "action", hint: string) => (
    <label className="field">
      {label}
      <input className="in" aria-label={label} list="safety-tags" placeholder={hint} value={ask[k]} onChange={(e) => setAsk({ ...ask, [k]: e.target.value })} />
    </label>
  );
  return (
    <>
      <datalist id="safety-tags">{look?.tags.map((t) => <option key={t.tag} value={t.tag} />)}</datalist>
      {err !== undefined && <p className="err" role="alert">{err}</p>}
      <section aria-label="One write">
        <h3 className="ask">Can one write break it?</h3>
        <p className="sub">Say what must never happen. The test sends one false write at each moment, through the RTUs, and looks if it happens.</p>
        <ul className="rules">
          {rules.map((r, i) => (
            <li key={i}>
              <b>{r.name}</b> <code>{r.rule}</code>
              <button type="button" className="btn" aria-label={`Remove rule ${r.name}`} onClick={() => save(rules.filter((_, j) => j !== i))}>Remove</button>
            </li>
          ))}
        </ul>
        <form onSubmit={(e) => { e.preventDefault(); if (!draft.rule.trim()) return; save([...rules, { name: draft.name.trim() || draft.rule.trim(), rule: draft.rule.trim() }]); setDraft({ name: "", rule: "" }); }}>
          <input className="in short" aria-label="Rule name" placeholder="name" value={draft.name} onChange={(e) => setDraft({ ...draft, name: e.target.value })} />{" "}
          <input className="in" aria-label="Rule" list="safety-tags" placeholder="for example tank.level > 3" value={draft.rule} onChange={(e) => setDraft({ ...draft, rule: e.target.value })} />{" "}
          <button className="btn">Add rule</button>
        </form>
        <p>
          <button type="button" className="btn pri" disabled={busy !== undefined || rules.length === 0 || !(Number(time) > 0)} onClick={() => void prove()}>Find the weak moments</button>{" "}
          <label className="sub">in the first <input className="in secs" aria-label="Seconds to test" inputMode="decimal" value={time} onChange={(e) => setTime(e.target.value)} /> s</label>
        </p>
        <p className="sub" role="status">{busy === "prove" ? "Trying one write at a time..." : ""}</p>
        {proofs && <Compare asked={proofs.asked} reply={proofs.reply} pick={pick} setPick={choose} />}
      </section>
      <section aria-label="Time to act">
        <h3 className="ask">How long is there to act?</h3>
        <p className="sub">Something goes wrong. The test finds the last moment at which one action still saves the limit.</p>
        {cases.length > 0 && <p className="cases">{cases.map((c) => <button key={c.name} type="button" className="btn" onClick={() => (setAsk(c.ask), setMargin(undefined))}>{c.name}</button>)}</p>}
        <form onSubmit={(e) => { e.preventDefault(); void act(); }}>
          {field("What goes wrong", "event", "drain.open=0")}
          {field("What must stay true", "limit", "tank.level < 3.5")}
          {field("What a person can do", "action", "pump.run=false")}
          <label className="field">
            The HMI reads the plant every
            <span><input className="in secs" aria-label="HMI poll in seconds" inputMode="decimal" value={ask.hmi_poll ?? ""} onChange={(e) => setAsk({ ...ask, hmi_poll: e.target.value === "" ? undefined : Number(e.target.value) })} /> s</span>
          </label>
          <button className="btn pri" disabled={busy !== undefined || !ask.event || !ask.limit || !ask.action}>Find the time left</button>
        </form>
        <p className="sub" role="status">{busy === "margin" ? "Looking for the last moment..." : ""}</p>
        {margin && <MarginView m={margin} />}
      </section>
      {look && <Through rtus={look.rtus} />}
    </>
  );
}
