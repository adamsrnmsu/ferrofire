import { useEffect, useRef, useState } from "react";
import { api, download, saveText, type LadderVar, type Node, type Program } from "./api";
import { Modal } from "./Modal";
import { checkIl, printIl } from "./il";
import { LadderSvg } from "./LadderSvg";
import { StView } from "./StView";
import { type Cell, clearAllWrites, clearWrites, forceOf, forceWrites, importError, layout, live, parsePath, parseProgram, pathOf, setProgramOp } from "./ladder";
import {
  addLeg, addRung, addVar, blank, branch, type Edited, insertAfter, insertAt, leafAt, moveRung, needsTag, OPS, parallelOf, remove, removeRung, roleOf,
  setOperand, setPreset, slotOffered, type Tool,
} from "./ladderEdit";
import { writeTags } from "./live";
import { pendingPrograms, say, useStore } from "./store";
import { TagPicker } from "./TagPicker";

const TOOLS: [Tool, string][] = [
  ["no", "NO contact"], ["nc", "NC contact"], ["coil", "Coil"], ["set", "Set coil"], ["reset", "Reset coil"], ["TON", "TON"], ["TOF", "TOF"], ["TP", "TP"],
  ["CTU", "CTU"], ["CTD", "CTD"], ["compare", "Compare"], ["move", "Move"], ["math", "Math"],
];
const MATH = ["ADD", "SUB", "MUL", "DIV"];
const ST_TEMPLATE = `PROGRAM main
VAR
  start : BOOL;
  motor AT %QX0.0 : BOOL;
END_VAR
motor := start;
END_PROGRAM
`;
const stProgram = (st: string): Program => ({ vars: [], rungs: [], st });
/** A program is never undrawable: no rungs draws (and edits as) one empty rung. */
const padded = (p: Program): Program => (p.rungs.length > 0 ? p : { ...p, rungs: [[]] });

const leaf = (p: Program, path: string): Node | undefined => {
  try {
    return leafAt(p, path);
  } catch {
    return undefined;
  }
};

/** One program drawn as a ladder and edited by clicking: every gesture is one `set_program` through the store. */
export function Ladder({ name: first, block, onClose }: { name: string; block: string; onClose(): void }) {
  const { state, edit } = useStore();
  // an import opens the first program it brought in
  const [name, setName] = useState(first);
  const o = state.open;
  const running = state.run !== undefined;
  // while edits wait for Apply to run, the live paths and readings belong to another program: no power flow, no forcing
  const pending = pendingPrograms(state);
  const stored: Program = o?.diagram.programs?.[name] ?? { vars: [], rungs: [] };
  const shown = padded(stored);
  const il = printIl(stored.rungs);
  const st = stored.st;
  // the text a draft is typed over: the Structured Text, or the rungs printed as Instruction List
  const printed = st ?? ("text" in il ? il.text : undefined);
  // text typed over it is a draft; a new print or another program drops it
  const [typed, setTyped] = useState<string>();
  const printKey = JSON.stringify([name, printed]);
  const [typedOver, setTypedOver] = useState(printKey);
  // why Apply of the Structured Text was refused; gone on the next keystroke
  const [stError, setStError] = useState<string>();
  // reset while rendering: with text still typed, an effect would first draw one frame of it as a draft
  if (typedOver !== printKey) (setTypedOver(printKey), setTyped(undefined), setStError(undefined));
  const dirty = printed !== undefined && typed !== undefined && typed !== printed;
  // a stored text with an error (a hand-edited file) is marked from the block's issue, until the first keystroke
  const storedError = typed === undefined ? o?.issues?.find((i) => i.block === block && i.message.includes(`${block}.${name}: line `))?.message : undefined;
  const checked = dirty && st === undefined ? checkIl(stored, typed) : undefined;
  // the rungs of the last draft that passed; a draft with an error keeps that drawing
  const good = useRef<Node[][]>(undefined);
  if (!dirty) good.current = undefined;
  else if (checked && "program" in checked) good.current = checked.program.rungs;
  // what the picture shows; every edit still starts from `shown`
  const drawn = dirty ? padded({ ...stored, rungs: good.current ?? stored.rungs }) : shown;
  const ilError = "error" in il ? il.error : checked && "error" in checked ? checked.error : undefined;
  const l = layout(drawn);
  const view = running && !pending && !dirty ? live(l, state.run?.ladder, block) : undefined;
  const navs = l.cells.filter((c) => c.kind !== "slot" || slotOffered(drawn, c.path));
  const json = JSON.stringify(stored, null, 2);
  const [text, setText] = useState(json);
  useEffect(() => setText(json), [json]);
  const [error, setError] = useState<string>();
  const [busy, setBusy] = useState(false);
  // why Apply to run was refused; shown beside its button, gone on the next edit
  const [refusal, setRefusal] = useState<string>();
  useEffect(() => setRefusal(undefined), [json]);
  const [sel, setSel] = useState<string>();
  const [anchor, setAnchor] = useState<string>();
  const [message, setMessage] = useState<string>();
  const [picker, setPicker] = useState<Tool>();
  const [lastTool, setLastTool] = useState<Tool>("no");
  const [past, setPast] = useState<Program[]>([]);
  const [future, setFuture] = useState<Program[]>([]);
  const appRef = useRef<HTMLDivElement>(null);
  const propsRef = useRef<HTMLDivElement>(null);
  if (!o) return null;

  const cell = (path?: string) => l.cells.find((c) => c.path === path);
  const here = cell(sel);
  const off = busy || dirty;
  // the selected range, in drawing order, for the highlight and for Branch
  const range = (() => {
    if (here === undefined) return [] as Cell[];
    const a = navs.findIndex((c) => c.path === anchor);
    const b = navs.findIndex((c) => c.path === sel);
    return a < 0 || b < 0 ? [here] : navs.slice(Math.min(a, b), Math.max(a, b) + 1);
  })();
  const selected = new Set(range.map((c) => c.path));
  const run = state.run;
  // the run's own tags: a variable is forcible iff the run has force tags for it
  const forced = forceOf({ ...run?.values, ...run?.ladder }, Object.keys(run?.values ?? {}), block);
  const reading = (v: string) => run?.ladder?.[`${block}.${v}`] ?? 0;
  const send = async (w: Record<string, number>) => {
    try {
      const r = await writeTags(o.name, Object.entries(w).map(([tag, value]) => ({ tag, value })));
      if (r.refused.length > 0) setMessage(r.refused.map((x) => `${x.tag}: ${x.reason}`).join("; "));
    } catch (e) {
      setMessage(say(e));
    }
  };
  const force =
    running && view
      ? { forced, can: new Set(Object.keys(forced)), onClick: (v: string) => void send(forceWrites(block, v, reading(v))), onClear: (v: string) => void send(clearWrites(block, v)) }
      : undefined;
  const slotPaths = new Set(navs.filter((c) => c.kind === "slot").map((c) => c.path));

  const go = (path: string | undefined, extend = false) => {
    setMessage(undefined);
    setAnchor(extend ? (anchor ?? sel) : undefined);
    setSel(path);
    if (path) appRef.current?.focus();
  };

  /** Send `next` as one `set_program`; `select` is picked afterwards when it still names a place in the new drawing. */
  const commit = async (next: Edited, select?: (p: Program) => string | undefined, hist?: "undo" | "redo", refused: (why: string) => void = setMessage) => {
    if ("error" in next) return setMessage(next.error);
    if (next === shown) return;
    setBusy(true);
    setMessage(undefined);
    // through the store, so its rev tracking sees the edit; a refusal or a 409 shows in the status line
    await edit([setProgramOp(name, next)], {
      done: () => {
        if (hist === "undo") (setPast((p) => p.slice(0, -1)), setFuture((f) => [...f, stored]));
        else if (hist === "redo") (setFuture((f) => f.slice(0, -1)), setPast((p) => [...p, stored]));
        else (setPast((p) => [...p, stored]), setFuture([]));
        const want = select?.(next);
        setAnchor(undefined);
        const to = want !== undefined && layout(next).cells.some((c) => c.path === want) ? want : undefined;
        // a place the user picked while the edit was saved stays picked
        setSel((now) => (now === sel ? to : now));
      },
      onError: (e) => refused(say(e)),
    });
    setBusy(false);
  };

  /** Insert `el` at the selected slot, after the selected element, or at the tail of the last rung. */
  const insert = async (base: Program, el: Node) => {
    const slot = here?.kind === "slot" ? here.path : undefined;
    const last = base.rungs.length - 1;
    const target = slot ?? (here ? undefined : `r${last}.s${base.rungs[last]?.length ?? 0}`);
    const next = target ? insertAt(base, target, el) : insertAfter(base, here?.path ?? "", el);
    const q = parsePath(target ?? here?.path ?? "r0");
    const next2 = target ? pathOf(q.rung, [...q.steps, q.slot ?? 0]) : pathOf(q.rung, [...q.steps.slice(0, -1), (q.steps[q.steps.length - 1] ?? 0) + 1]);
    await commit(next, () => next2);
    // keyboard gestures (b, l, Delete, arrows) carry on from the drawing, not from the toolbar button or picker
    appRef.current?.focus();
  };

  const useTool = (t: Tool) => {
    setLastTool(t);
    if (needsTag(t)) setPicker(t);
    else void insert(shown, blank(shown, t));
  };
  const picked = (name: string) => {
    if (picker === undefined) return;
    setPicker(undefined);
    void insert(shown, blank(shown, picker, name));
  };
  const created = (v: LadderVar): string | undefined => {
    const withVar = addVar(shown, v);
    if ("error" in withVar) return (setMessage(withVar.error), withVar.error);
    const t = picker;
    setPicker(undefined);
    if (t !== undefined) void insert(withVar, blank(withVar, t, v.name));
    return undefined;
  };

  const rungOf = () => (here ? parsePath(here.path).rung : shown.rungs.length - 1);
  const del = () => {
    if (!here) return setMessage("Select an element to delete");
    const q = parsePath(here.path);
    void commit(remove(shown, here.path), () => (q.slot === undefined ? pathOf(q.rung, q.steps.slice(0, -1), q.steps[q.steps.length - 1]) : undefined));
  };
  const doBranch = () => {
    const els = range.filter((c) => c.kind !== "slot");
    const [first, last] = [els[0], els[els.length - 1]];
    if (!first || !last) return setMessage("Select an element to branch");
    const q = parsePath(first.path);
    const lo = Math.min(q.steps[q.steps.length - 1] ?? 0, parsePath(last.path).steps.at(-1) ?? 0);
    void commit(branch(shown, first.path, last.path), () => pathOf(q.rung, [...q.steps.slice(0, -1), lo, 1], 0));
  };
  const doLeg = () => {
    if (!here) return setMessage("Select an element inside a branch");
    const host = parallelOf(here.path) ?? here.path;
    const count = (() => {
      const n = leaf(shown, host);
      return n && "parallel" in n ? n.parallel.length : 0;
    })();
    void commit(addLeg(shown, here.path), () => `${host}.${count}.s0`);
  };
  const rungGo = (dir: -1 | 1) => {
    const i = rungOf();
    void commit(moveRung(shown, i, dir), () => `r${i + dir}.s0`);
  };
  const undo = () => {
    const prev = past[past.length - 1];
    if (prev) void commit(prev, () => undefined, "undo");
  };
  const redo = () => {
    const next = future[future.length - 1];
    if (next) void commit(next, () => undefined, "redo");
  };

  const applyIl = () => {
    if (!checked || !("program" in checked)) return setTyped(undefined);
    const next = printIl(checked.program.rungs);
    // only comments, case or spacing changed: nothing to save
    if ("text" in next && next.text === printed) return setTyped(undefined);
    void commit(checked.program, () => undefined);
  };

  const applySt = () => {
    setStError(undefined);
    if (typed !== undefined) void commit(stProgram(typed), undefined, undefined, setStError);
  };

  const move = (dir: -1 | 1, extend: boolean) => {
    const i = navs.findIndex((c) => c.path === sel);
    const n = i < 0 ? (dir > 0 ? 0 : navs.length - 1) : Math.min(Math.max(i + dir, 0), navs.length - 1);
    go(navs[n]?.path, extend);
  };
  const moveRow = (dir: -1 | 1) => {
    if (!here) return move(dir, false);
    const mid = (c: Cell) => c.x + c.w / 2;
    const cand = navs.filter((c) => (dir > 0 ? c.y > here.y : c.y < here.y));
    const row = dir > 0 ? Math.min(...cand.map((c) => c.y)) : Math.max(...cand.map((c) => c.y));
    const best = cand.filter((c) => c.y === row).sort((a, b) => Math.abs(mid(a) - mid(here)) - Math.abs(mid(b) - mid(here)))[0];
    if (best) go(best.path);
  };

  const onKey = (e: React.KeyboardEvent) => {
    if (e.ctrlKey || e.metaKey || e.altKey) return;
    const k = e.key;
    const handled = ["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown", "Enter", "Delete", "Backspace", "Escape", "b", "l"].includes(k);
    // with nothing selected, Escape is the dialog's: it closes
    if (!handled || (k === "Escape" && sel === undefined)) return;
    e.preventDefault();
    // the canvas listens on the document and would delete the selected block on Delete
    e.stopPropagation();
    if (k === "Escape") return go(undefined);
    if (k === "ArrowLeft" || k === "ArrowRight") return move(k === "ArrowRight" ? 1 : -1, e.shiftKey);
    if (k === "ArrowUp" || k === "ArrowDown") return moveRow(k === "ArrowDown" ? 1 : -1);
    if (off) return;
    if (k === "Delete" || k === "Backspace") return del();
    if (k === "b") return doBranch();
    if (k === "l") return doLeg();
    if (here?.kind === "slot") return useTool(needsTag(lastTool) ? lastTool : "no");
    if (here) propsRef.current?.querySelector<HTMLElement>("input,select")?.focus();
  };

  const fileRef = useRef<HTMLInputElement>(null);
  const importFile = async (f: File) => {
    setError(undefined);
    // an ST file replaces the program this dialog edits
    if (/\.st$/i.test(f.name)) {
      const imported = () => (setMessage(`Imported ${f.name} as ${name}. Undo restores the old one.`), undefined);
      return commit(stProgram(await f.text()), imported, undefined, (why) => setError(`${f.name}: ${why}`));
    }
    setBusy(true);
    const xml = await f.text();
    const doc = new DOMParser().parseFromString(xml, "text/xml");
    // the server lowercases names (IEC identifiers ignore case); one LD pou goes into the program this dialog edits
    const pous = [...doc.getElementsByTagName("pou")].filter((p) => p.querySelector(":scope > body > LD"));
    const into = pous.length === 1 ? name : undefined;
    const runs = o?.diagram.blocks?.find((b) => b.id === block)?.params?.program;
    await edit([{ op: "import_tc6", xml, ...(into !== undefined && { into }) }], {
      done: () => {
        const names = pous.map((p) => p.getAttribute("name")!.toLowerCase());
        if (names.length === 0) return;
        setPast(into !== undefined ? (p) => [...p, stored] : []);
        (setFuture([]), setSel(undefined));
        const switchTo = (to: string) => (runs !== undefined && runs !== to ? ` ${block} runs ${runs}, not ${to}: set its program to ${to} (Inspector) to run it.` : "");
        if (into !== undefined) return setMessage(`Imported ${pous[0]!.getAttribute("name")} as ${into}. Undo restores the old one.${switchTo(into)}`);
        setName(names[0]!);
        setMessage(`Imported ${names.join(", ")}.${switchTo(names[0]!) || ` Set ${block}'s program to one of them to run it.`}`);
      },
      onError: (e) => setError(importError(f.name, say(e))),
    });
    setBusy(false);
  };
  const exportProgram = () => {
    // TC6 has no form for Structured Text: the file is the saved text
    if (st !== undefined) return saveText(st, `${name}.st`, "text/plain");
    void download(`/api/diagrams/${encodeURIComponent(o.name)}/programs/${encodeURIComponent(name)}/tc6`, `${name}.xml`).catch((e) => setError(say(e)));
  };

  const applyToRun = async () => {
    setBusy(true);
    setRefusal(undefined);
    try {
      await api("POST", `/api/diagrams/${encodeURIComponent(o.name)}/run/apply`);
    } catch (e) {
      setRefusal(say(e));
    }
    setBusy(false);
  };

  const apply = async () => {
    const r = parseProgram(name, text);
    if ("error" in r) return setError(r.error);
    setBusy(true);
    setError(undefined);
    // during a run the dialog stays, so Apply to run is in reach
    await edit([r.op], { done: running || dirty ? undefined : onClose, onError: (e) => setError(say(e)) });
    setBusy(false);
  };

  // a press beside the box must not drop a typed program
  return (
    <Modal label={`Ladder ${name}`} className="ladder" onClose={onClose} outside={st === undefined || !dirty}>
      <h2>{st === undefined ? "Ladder" : "Structured Text"}: {name}</h2>
      {pending && (
        <div className="banner ladder-pending">
          <span>Pending changes: the run {state.runPrograms ? "still has its" : "may have"} older logic.</span>
          <button className="btn pri" disabled={busy} onClick={() => void applyToRun()}>
            Apply to run
          </button>
          {refusal && <div className="err" role="alert">{refusal}</div>}
        </div>
      )}
      <div className="ladder-tools" role="toolbar" aria-label={st === undefined ? "Ladder tools" : "Program tools"}>
        {st === undefined && (
          <>
            {force && <span className="sub">Running: click a contact or coil to force it, its name to edit it</span>}
            {TOOLS.map(([t, label]) => (
              <button key={t} className="btn" aria-label={label} disabled={off} onClick={() => useTool(t)}>
                {label}
              </button>
            ))}
            <span className="sep" />
            <button className="btn" aria-label="Branch" disabled={off} onClick={doBranch}>Branch</button>
            <button className="btn" aria-label="Add leg" disabled={off} onClick={doLeg}>Add leg</button>
            <button className="btn" aria-label="Delete" disabled={off} onClick={del}>Delete</button>
            <span className="sep" />
            <button className="btn" aria-label="Add rung" disabled={off} onClick={() => { const i = rungOf(); void commit(addRung(shown, i), () => `r${i + 1}.s0`); }}>Add rung</button>
            <button className="btn" aria-label="Delete rung" disabled={off} onClick={() => void commit(removeRung(shown, rungOf()))}>Delete rung</button>
            <button className="btn" aria-label="Rung up" disabled={off} onClick={() => rungGo(-1)}>Rung up</button>
            <button className="btn" aria-label="Rung down" disabled={off} onClick={() => rungGo(1)}>Rung down</button>
            <span className="sep" />
          </>
        )}
        <button className="btn" aria-label="Undo" disabled={off || past.length === 0} onClick={undo}>Undo</button>
        <button className="btn" aria-label="Redo" disabled={off || future.length === 0} onClick={redo}>Redo</button>
        <span className="sep" />
        <button className="btn" aria-label="Import" disabled={off} onClick={() => fileRef.current?.click()}>Import</button>
        <input ref={fileRef} type="file" accept=".xml,.st,text/xml" hidden aria-label="Import file" onChange={(e) => { const f = e.target.files?.[0]; e.target.value = ""; if (f) void importFile(f); }} />
        <button className="btn" aria-label="Export" onClick={exportProgram}>Export</button>
        {st === undefined && stored.vars.length === 0 && stored.rungs.length === 0 && (
          <button className="btn" disabled={off} onClick={() => void commit(stProgram(ST_TEMPLATE))}>Write as Structured Text</button>
        )}
        {running && (
          <button className="btn" aria-label="Clear all forces" onClick={() => void send(clearAllWrites(block, Object.keys(forced)))}>Clear all forces</button>
        )}
      </div>
      {picker !== undefined && !off && (
        <TagPicker program={shown} role={roleOf(picker)} onPick={picked} onNew={created} onCancel={() => setPicker(undefined)} />
      )}
      {st === undefined ? (
        <>
          <div
            ref={appRef}
            className="ladder-draw"
            role="application"
            aria-label="Ladder editor"
            tabIndex={0}
            aria-activedescendant={here ? `ld-${here.path}` : undefined}
            onKeyDown={onKey}
          >
            <LadderSvg program={drawn} view={view} force={force} selected={selected} slots={slotPaths} onSelect={(p) => go(p)} />
          </div>
          {here && !off && <Props key={here.path} p={shown} path={here.path} refEl={propsRef} send={(e) => void commit(e, () => here.path)} />}
        </>
      ) : (
        <StView
          text={typed ?? st}
          dirty={dirty}
          busy={busy}
          error={stError ?? storedError}
          // while edits wait for Apply to run, the readings belong to another program
          values={running && !pending ? Object.entries(state.run?.ladder ?? {}).filter(([k]) => k.startsWith(`${block}.`)).map(([k, v]) => [k.slice(block.length + 1), v]) : undefined}
          onChange={(v) => (setMessage(undefined), setStError(undefined), setTyped(v))}
          onApply={applySt}
          onRevert={() => (setStError(undefined), setTyped(undefined))}
        />
      )}
      <div className="ladder-status" role="status" aria-live="polite">
        {message ??
          (here
            ? `${range.length > 1 ? `${range.length} places selected, ending at ` : ""}${here.label}`
            : `${st === undefined ? `${drawn.rungs.length} rung${drawn.rungs.length === 1 ? "" : "s"}` : "Structured Text"}, ${stored.vars.length} variable${stored.vars.length === 1 ? "" : "s"}`)}
      </div>
      {st === undefined && (
        <details>
          <summary>Advanced: Instruction List</summary>
          <textarea
            className="paste"
            aria-label="Instruction List"
            readOnly={printed === undefined || busy}
            value={printed === undefined ? "" : (typed ?? printed)}
            onChange={(e) => (setMessage(undefined), setTyped(e.target.value))}
          />
          {ilError && <div className="err" role="alert">{ilError}</div>}
          {printed !== undefined && (
            <div className="acts">
              <button className="btn pri" disabled={busy || ilError !== undefined} onClick={applyIl}>
                Apply
              </button>
              <button className="btn" disabled={busy} onClick={() => setTyped(undefined)}>
                Revert
              </button>
            </div>
          )}
        </details>
      )}
      <details>
        <summary>Advanced: JSON</summary>
        <textarea className="paste" aria-label="Program text" value={text} onChange={(e) => setText(e.target.value)} />
        <div className="acts">
          <button className="btn pri" disabled={busy} onClick={() => void apply()}>
            {busy ? "Applying…" : "Apply"}
          </button>
        </div>
      </details>
      {error && <div className="err">{error}</div>}
      <div className="acts">
        <button className="btn" onClick={onClose}>
          Close
        </button>
      </div>
    </Modal>
  );
}

/** The fields of the selected element, edited in place: Enter or leaving the field sends it. */
function Props({ p, path, refEl, send }: { p: Program; path: string; refEl: React.RefObject<HTMLDivElement | null>; send(e: Edited): void }) {
  const n = leaf(p, path);
  if (!n || "parallel" in n) return null;
  const text = (label: string, value: string | number | undefined, set: (v: string) => Edited, number = false) => (
    <label key={label}>
      {label}{" "}
      <input
        key={`${label}=${value}`}
        className="in"
        aria-label={label}
        inputMode={number ? "decimal" : undefined}
        defaultValue={value ?? ""}
        onKeyDown={(e) => e.key === "Enter" && (e.preventDefault(), send(set(e.currentTarget.value)))}
        onBlur={(e) => e.currentTarget.value !== String(value ?? "") && send(set(e.currentTarget.value))}
      />
    </label>
  );
  const pick = (label: string, value: string, opts: string[], set: (v: string) => Edited) => (
    <label key={label}>
      {label}{" "}
      <select className="in" aria-label={label} value={value} onChange={(e) => send(set(e.target.value))}>
        {opts.map((x) => (
          <option key={x}>{x}</option>
        ))}
      </select>
    </label>
  );
  const f = (field: string) => (v: string) => setOperand(p, path, field, v);
  let fields: React.ReactNode = null;
  if ("timer" in n) fields = text("Preset (ms or TIME tag)", n.preset_ms, (v) => setPreset(p, path, v)); // a number or a TIME variable
  else if ("counter" in n) fields = [text("Preset", n.preset, (v) => setPreset(p, path, Number(v)), true), text("Reset", n.reset, f("reset"))];
  else if ("compare" in n) fields = [text("A", n.a, f("a")), pick("Operator", n.compare, OPS, f("compare")), text("B", n.b, f("b"))];
  else if ("move" in n) fields = [text("From", n.move, f("move")), text("To", n.to, f("to"))];
  else if ("math" in n) fields = [text("A", n.a, f("a")), pick("Operator", n.math, MATH, f("math")), text("B", n.b, f("b")), text("To", n.to, f("to"))];
  else if ("contact" in n)
    fields = [text("Tag", n.contact, f("contact")), pick("Edge", n.edge ?? "none", ["none", "p", "n"], f("edge"))];
  else if ("coil" in n) fields = text("Tag", n.coil, f("coil"));
  return (
    <div className="ladder-props" ref={refEl}>
      {fields}
    </div>
  );
}
