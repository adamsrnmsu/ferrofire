import { createContext, createElement, useCallback, useContext, useEffect, useReducer, useRef, type Dispatch, type ReactNode } from "react";
import { api, ApiError, type ArrangeReq, type BlockType, type Diagram, type Issue, type Kind, type Moved, type Op, type Ports, type Program, type RunEvent, type RunHistory, type Summary, type WsEvent } from "./api";
import { connect } from "./events";
import { push, resume, type Sample } from "./live";
import type { Paint } from "./paint";
import { insideOf } from "./boxes";
import { undoOps } from "./graph";
import { emitRange } from "./rangeStore";
import { lessonDiagram, pushUndo } from "./lessons";
import { initTheme, toggleTheme, type Theme } from "./theme";

/** `model` is the text of a run-only model: it has no blocks, and `diagram` is an empty stand-in. */
export interface Open { name: string; rev: number; diagram: Diagram; ports: Ports; issues: Issue[]; model?: string }
/** What Undo of an arrange needs: the diagram, the arrange's rev (the `base_rev` of the undo) and what moved. */
export interface Undo { name: string; rev: number; ops: Op[] }
export interface Toast { id: number; text: string; undo?: Undo }
export interface State {
  registry: BlockType[];
  diagrams: Summary[];
  open?: Open;
  /** what is on show: the newest event, or an earlier moment of the run while `live` holds the newest one */
  run?: RunEvent;
  live?: RunEvent;
  /** the programs the live run steps, taken when its revision was the one open (a start or an apply); undefined when not known */
  runPrograms?: Record<string, Program>;
  toasts: Toast[];
  theme: Theme;
  /** green or red per block from the last lesson check of the open diagram */
  marks: Record<string, "ok" | "fail">;
  /** the snapshots of diagram `name` from before each accepted edit, and those an undo took back, newest last; `rev` is the revision they belong to */
  undoStack: { name: string; stack: Diagram[]; redo: Diagram[]; rev: number };
  /** bumped after an arrange, so the canvas fits the new layout */
  fit: number;
  /** the live plot's history and picked tags; `picked` undefined means the default pick */
  plot: { name: string; hist: Sample[]; picked?: string[] };
  /** the result of an analysis, drawn on the blocks */
  paint?: Paint;
}
export type Step = "undo" | "redo";
export type Action =
  | { type: "loaded"; registry?: BlockType[]; diagrams?: Summary[]; open?: Open | null }
  | { type: "event"; event: WsEvent }
  | { type: "run"; run: RunEvent | undefined }
  /** show an earlier moment of the run, or with none the newest one again */
  | { type: "look"; run: RunEvent | undefined }
  /** what the server kept of the live run of `name` */
  | { type: "history"; name: string; history: RunHistory }
  | { type: "plotTags"; tags: string[] | undefined }
  /** close the plots of a run that ended; the picked tags stay */
  | { type: "plotClear" }
  /** draw a result on the blocks, or with none take it off */
  | { type: "paint"; paint: Paint | undefined }
  | { type: "issues"; name: string; issues: Issue[] }
  | { type: "conflictReloaded"; open: Open }
  | { type: "toast"; text: string }
  | { type: "arranged"; text: string; undo: Undo }
  | { type: "dismiss"; id: number }
  | { type: "dismissUndo"; name: string; rev: number }
  | { type: "marks"; marks: Record<string, "ok" | "fail"> }
  /** an edit took `diagram` from revision `base` to `rev` */
  | { type: "pushUndo"; name: string; diagram: Diagram; base: number; rev: number }
  /** an undo or a redo put a snapshot in place of `diagram`, which made revision `rev` */
  | { type: "stepped"; name: string; step: Step; diagram: Diagram; rev: number }
  | { type: "theme"; theme: Theme };

export const initial: State = { registry: [], diagrams: [], toasts: [], theme: "light", marks: {}, undoStack: { name: "", stack: [], redo: [], rev: 0 }, fit: 0, plot: { name: "", hist: [] } };

let nextToast = 1;
const withToast = (s: State, text: string): State => ({ ...s, toasts: [...s.toasts, { id: nextToast++, text }] });

/** The summary list after `e`: the diagram's row is replaced or added, or dropped when it was deleted. */
/** The empty diagram a run-only model has in place of one; only its dt is real. */
const standIn = (dt?: number | null): Diagram => ({ version: 1, dt: dt ?? 0.1, blocks: [], wires: [] });

function summaries(list: Summary[], e: WsEvent): Summary[] {
  const rest = list.filter((d) => d.name !== e.name);
  if (e.kind === "deleted") return rest;
  const old = list.find((d) => d.name === e.name);
  const row = { name: e.name, rev: e.rev, blocks: e.diagram?.blocks.length ?? old?.blocks ?? 0, kind: e.form };
  return e.kind === "error" && old ? list : [...rest, row].sort((a, b) => a.name.localeCompare(b.name));
}

function onEvent(s: State, e: WsEvent): State {
  const diagrams = summaries(s.diagrams, e);
  const here = s.open?.name === e.name;
  if (e.kind === "deleted") {
    const next = { ...s, undoStack: s.undoStack.name === e.name ? initial.undoStack : s.undoStack, diagrams, open: here ? undefined : s.open, run: here ? undefined : s.run };
    return here ? withToast(next, `"${e.name}" was deleted`) : next;
  }
  if (e.kind === "error") return withToast({ ...s, diagrams }, `${e.name}: ${e.error ?? "error"}`);
  if (here && s.open?.model !== undefined && e.text !== null && e.rev > s.open.rev) {
    return { ...s, diagrams, open: { ...s.open, rev: e.rev, model: e.text, diagram: standIn(e.dt) } };
  }
  if (here && s.open && e.diagram && e.ports && e.rev > s.open.rev) {
    return { ...s, diagrams, open: { ...s.open, rev: e.rev, diagram: e.diagram, ports: e.ports } };
  }
  return { ...s, diagrams };
}

export function reducer(s: State, a: Action): State {
  const n = settle(apply(s, a));
  if (n.run === undefined) return n.runPrograms === undefined ? n : { ...n, runPrograms: undefined };
  if (n.runPrograms !== undefined && n.run.rev === s.run?.rev) return n;
  return { ...n, runPrograms: n.run.rev === n.open?.rev ? (n.open.diagram.programs ?? {}) : undefined };
}

/** No run, no earlier moment of it. */
const settle = (s: State): State => (s.run === undefined && s.live !== undefined ? { ...s, live: undefined } : s);

/** A run is live and the saved ladder programs are not, or are not known to be, the ones it steps. */
export const pendingPrograms = (s: State): boolean =>
  s.run !== undefined && (s.runPrograms === undefined || JSON.stringify(s.runPrograms) !== JSON.stringify(s.open?.diagram.programs ?? {}));

function apply(s: State, a: Action): State {
  switch (a.type) {
    case "marks":
      return { ...s, marks: a.marks };
    case "pushUndo": {
      // an edit from elsewhere lies between: the older snapshots would take it back too
      const old = s.undoStack.name === a.name && (isLesson(a.name) || s.undoStack.rev === a.base) ? s.undoStack.stack : [];
      return { ...s, undoStack: { name: a.name, stack: pushUndo(old, a.diagram), redo: [], rev: a.rev } };
    }
    case "stepped": {
      if (s.undoStack.name !== a.name) return s;
      const { stack, redo } = s.undoStack;
      const next = a.step === "undo" ? { stack: stack.slice(0, -1), redo: [...redo, a.diagram] } : { stack: [...stack, a.diagram], redo: redo.slice(0, -1) };
      return { ...s, undoStack: { name: a.name, ...next, rev: a.rev } };
    }
    case "loaded":
      return {
        ...s,
        // check marks belong to the diagram they were computed for
        marks: a.open && a.open.name !== s.open?.name ? {} : s.marks,
        registry: a.registry ?? s.registry,
        diagrams: a.diagrams ?? s.diagrams,
        open: a.open === undefined ? s.open : (a.open ?? undefined),
        // a run belongs to the open diagram
        run: a.open === undefined || s.run?.name === a.open?.name ? s.run : undefined,
        // a restarted server counts revisions from 1 again, so the stack's revision means nothing any more
        undoStack: a.open && a.open.name === s.undoStack.name && a.open.rev < s.undoStack.rev && !isLesson(a.open.name) ? initial.undoStack : s.undoStack,
        plot: a.open && a.open.name !== s.open?.name ? { name: a.open.name, hist: [] } : s.plot,
      };
    case "event":
      return onEvent(s, a.event);
    case "run": {
      // only the open diagram's run is shown
      if (a.run !== undefined && a.run.name !== s.open?.name) return s;
      // the last event of a run ends the live view, and says why
      if (a.run?.stopped) return withToast({ ...s, run: undefined }, `Run stopped: ${a.run.stopped}`);
      if (!a.run) return { ...s, run: undefined };
      // a new run starts its plots over; the ones of the last run are shown until then
      const hist = s.run === undefined || s.plot.name !== a.run.name ? [] : s.plot.hist;
      const plot = { ...(s.plot.name === a.run.name ? s.plot : { name: a.run.name }), hist: push(hist, a.run) };
      // an earlier moment stays on show, until the run goes on from it
      return s.live && a.run.t >= s.live.t ? { ...s, live: a.run, plot } : { ...s, run: a.run, live: undefined, plot };
    }
    case "look":
      if (!a.run) return { ...s, run: s.live ?? s.run, live: undefined };
      return s.run?.name === a.run.name ? { ...s, run: a.run, live: s.live ?? s.run } : s;
    case "history":
      return s.run?.name === a.name && s.plot.name === a.name ? { ...s, plot: { ...s.plot, hist: resume(a.history, s.plot.hist) } } : s;
    case "plotTags":
      return { ...s, plot: { ...s.plot, picked: a.tags } };
    case "plotClear":
      return { ...s, plot: { ...s.plot, hist: [] } };
    case "paint":
      return { ...s, paint: a.paint };
    case "issues":
      // a validation of a diagram that is no longer the open one is dropped
      return s.open?.name === a.name ? { ...s, open: { ...s.open, issues: a.issues } } : s;
    case "conflictReloaded":
      return withToast({ ...s, open: a.open }, "Changed elsewhere, reloaded");
    case "toast":
      return withToast(s, a.text);
    case "arranged":
      return { ...s, fit: s.fit + 1, toasts: [...s.toasts, { id: nextToast++, text: a.text, undo: a.undo }] };
    case "dismiss":
      return { ...s, toasts: s.toasts.filter((t) => t.id !== a.id) };
    case "dismissUndo":
      return { ...s, toasts: s.toasts.filter((t) => t.undo?.name !== a.name || t.undo.rev !== a.rev) };
    case "theme":
      return { ...s, theme: a.theme };
  }
}

/** What the last write did to a block of the canvas, or to one inside a box: it was switched, or it changed because of that. */
export function rippleOf(s: State, id: string): "switched" | "changed" | undefined {
  const r = s.run?.ripple;
  if (!r) return undefined;
  const ids = [id, ...(s.open ? insideOf(s.open.diagram, id) : [])];
  const any = (xs: string[]) => ids.some((x) => xs.includes(x));
  return any(r.cause) ? "switched" : any(r.effect) ? "changed" : undefined;
}

const isLesson = (name: string) => name.startsWith(lessonDiagram(""));

/** The snapshot an undo or a redo of the open diagram puts back. None after an edit from elsewhere, which it would take back too. A
 *  lesson keeps its snapshots: its diagram is only the learner's. */
export function snapshot(s: State, step: Step): Diagram | undefined {
  const { name, stack, redo, rev } = s.undoStack;
  if (s.open?.name !== name || !(isLesson(name) || rev === s.open.rev)) return undefined;
  return (step === "undo" ? stack : redo).at(-1);
}

/** Load a diagram with its ports and validation issues. */
export async function loadOpen(name: string): Promise<Open> {
  const d = await api<{ kind: Kind; text?: string; dt?: number; diagram: Diagram; rev: number; ports: Ports }>("GET", `/api/diagrams/${enc(name)}`);
  if (d.kind === "model") return { name, rev: d.rev, diagram: standIn(d.dt), ports: {}, issues: [], model: d.text };
  const v = await api<{ issues: Issue[] }>("POST", `/api/diagrams/${enc(name)}/validate`);
  return { name, rev: d.rev, diagram: d.diagram, ports: d.ports, issues: v.issues };
}

/** Put `d` back as the whole diagram of `name` at `base`. "stale" when the server has moved on (409): nothing is written. */
export async function restoreDiagram(name: string, d: Diagram, base: number): Promise<number | "stale"> {
  try {
    return (await api<{ rev: number }>("PUT", `/api/diagrams/${enc(name)}`, { diagram: d, base_rev: base })).rev;
  } catch (e) {
    if (e instanceof ApiError && e.status === 409) return "stale";
    throw e;
  }
}

/** `done` runs after a successful edit; `onError` also gets the failure (a 409 still reloads, any other failure then raises no toast). */
export interface EditOpts { done?(): void; onError?(e: unknown): void }
/** The reply of `ops`; `moved` only when an arrange ran. */
interface Edited { rev: number; moved?: Moved[] }

interface Store {
  state: State;
  dispatch: Dispatch<Action>;
  open(name: string): Promise<void>;
  create(name: string): Promise<void>;
  /** One `ops` POST with the open diagram's rev as `base_rev`. */
  edit(ops: Op[], opts?: EditOpts): Promise<void>;
  /** Arrange the open diagram; the toast it leaves carries the Undo. */
  arrange(req: ArrangeReq): Promise<void>;
  /** Put an arrange back, if nothing else has been edited since. */
  undo(u: Undo): Promise<void>;
  /** Undo or redo one edit of the open diagram; a stale rev is refused with a toast. */
  step(step: Step): Promise<void>;
  /** Lesson diagram: replace the whole diagram (Reset to step start); the diagram it replaces goes on the undo stack. */
  restore(d: Diagram): Promise<void>;
  toggleTheme(): void;
}

const enc = encodeURIComponent;

const Ctx = createContext<Store | null>(null);

export function useStore(): Store {
  const s = useContext(Ctx);
  if (!s) throw new Error("useStore outside StoreProvider");
  return s;
}

export const say = (e: unknown) => (e instanceof ApiError ? e.error : String(e));

export function StoreProvider({ children }: { children: ReactNode }) {
  const [state, dispatch] = useReducer(reducer, initial);
  const fail = useCallback((e: unknown) => dispatch({ type: "toast", text: say(e) }), []);

  const latest = useRef(state);
  latest.current = state;
  // only the latest open() shows: a slower earlier one (or a reload racing a pick) is dropped
  const seq = useRef(0);
  // a run outlives the page: when the diagram is running, pick it up; when it is not, drop one that ended meanwhile
  const attach = useCallback(async (name: string, mine: number) => {
    try {
      const running = await api<string[]>("GET", "/api/runs");
      if (mine !== seq.current) return;
      if (running.includes(name)) {
        const run = await api<RunEvent>("GET", `/api/diagrams/${enc(name)}/run`);
        if (mine !== seq.current) return;
        dispatch({ type: "run", run });
        const history = await api<RunHistory>("GET", `/api/diagrams/${enc(name)}/run/history`);
        if (mine === seq.current) dispatch({ type: "history", name, history });
      } else if (latest.current.run?.name === name) dispatch({ type: "run", run: undefined });
    } catch {
      // not running any more, or the server is away; the next event or reload says
    }
  }, []);

  const open = useCallback(
    async (name: string) => {
      const mine = ++seq.current;
      try {
        const o = await loadOpen(name);
        if (mine === seq.current) {
          dispatch({ type: "loaded", open: o });
          void attach(name, mine);
        }
      } catch (e) {
        if (mine === seq.current) fail(e);
      }
    },
    [fail, attach],
  );
  const create = useCallback(
    async (name: string) => {
      try {
        await api("POST", "/api/diagrams", { name });
        dispatch({ type: "loaded", diagrams: await api<Summary[]>("GET", "/api/diagrams") });
        await open(name);
      } catch (e) {
        fail(e);
      }
    },
    [fail, open],
  );

  // what edit() and the event handler need to know without re-subscribing the stream
  const inflight = useRef(0);
  const own = useRef(new Set<number>());
  // edits run one at a time, each from the rev the last reply gave, so a user's own edits never conflict
  const queue = useRef<Promise<void>>(Promise.resolve());
  const known = useRef<{ name: string; rev: number } | undefined>(undefined);
  // the previous edit's reload may not have been rendered yet: wait for the canvas to reach its rev, so a snapshot is the diagram the next edit starts from
  const settled = useCallback(async () => {
    for (let i = 0; i < 50 && known.current && latest.current.open?.name === known.current.name && latest.current.open.rev < known.current.rev; i++) await new Promise((r) => setTimeout(r, 0));
    return latest.current.open;
  }, []);
  const run = useCallback(
    async (ops: Op[], opts: { base?: number; conflict?: string; done?(r: Edited, o: Open): void; onError?(e: unknown): void } = {}) => {
      const o = await settled();
      if (!o) return;
      const here = () => latest.current.open?.name === o.name;
      const base = opts.base ?? (known.current?.name === o.name ? Math.max(known.current.rev, o.rev) : o.rev);
      try {
        const r = await api<Edited>("POST", `/api/diagrams/${enc(o.name)}/ops`, { ops, base_rev: base });
        known.current = { name: o.name, rev: r.rev };
        own.current = new Set([...own.current].filter((x) => x >= r.rev - 20)).add(r.rev);
        // a canvas that never reached `base` does not show what this edit started from: no snapshot, and the next edit starts a new stack
        if (o.rev === base || isLesson(o.name)) dispatch({ type: "pushUndo", name: o.name, diagram: o.diagram, base, rev: r.rev });
        // normally the change event has brought the canvas to r.rev already; if not, fetch it
        if (here() && (latest.current.open?.rev ?? 0) < r.rev) await open(o.name);
        opts.done?.(r, o);
        const v = await api<{ issues: Issue[] }>("POST", `/api/diagrams/${enc(o.name)}/validate`);
        dispatch({ type: "issues", name: o.name, issues: v.issues });
      } catch (e) {
        opts.onError?.(e);
        if (e instanceof ApiError && e.status === 409 && opts.conflict) {
          known.current = undefined;
          fail(new ApiError(409, opts.conflict));
        } else if (e instanceof ApiError && e.status === 409) {
          known.current = undefined;
          const fresh = await loadOpen(o.name).catch(fail);
          if (fresh && here()) dispatch({ type: "conflictReloaded", open: fresh });
        } else if (opts.onError) {
          // the caller shows it
        } else {
          fail(e);
          // a new identity makes the canvas redraw from the diagram, undoing a drag or a delete that was refused
          if (here()) dispatch({ type: "loaded", open: { ...latest.current.open! } });
        }
      }
    },
    [fail, open, settled],
  );
  const enqueue = useCallback(
    (ops: Op[], opts?: Parameters<typeof run>[1]) => {
      inflight.current++;
      const p = queue.current.then(() => run(ops, opts)).finally(() => void inflight.current--);
      queue.current = p;
      return p;
    },
    [run],
  );
  const edit = useCallback(
    (ops: Op[], o?: EditOpts) => (ops.length === 0 ? Promise.resolve() : enqueue(ops, o && { done: o.done, onError: o.onError })),
    [enqueue],
  );
  const arrange = useCallback(
    (req: ArrangeReq) =>
      enqueue([{ op: "arrange", ...req }], {
        done: (r, o) => {
          const moved = r.moved ?? [];
          const n = moved.length;
          // the undo is worked out now, from the diagram as it was drawn before the arrange
          if (n === 0) return dispatch({ type: "toast", text: "Already arranged." });
          const ops = undoOps(o.diagram, moved, req.in);
          dispatch({ type: "arranged", text: `Arranged ${n} ${n === 1 ? "block" : "blocks"}.`, undo: { name: o.name, rev: r.rev, ops } });
        },
      }),
    [enqueue],
  );
  const undo = useCallback(
    (u: Undo) =>
      latest.current.open?.name !== u.name || u.ops.length === 0
        ? Promise.resolve(dispatch({ type: "dismissUndo", rev: u.rev, name: u.name }))
        : enqueue(u.ops, {
            base: u.rev,
            conflict: "Can't undo: the diagram changed since it was arranged",
            done: () => dispatch({ type: "dismissUndo", rev: u.rev, name: u.name }),
          }),
    [enqueue],
  );

  // whole-diagram writes, one at a time with the ops, from the rev the editor knows
  const replaceWith = useCallback(
    (pick: (s: State) => Diagram | undefined, after: (o: Open, rev: number) => void) => {
      inflight.current++;
      const p = queue.current.then(async () => {
        const o = await settled();
        const d = pick(latest.current);
        if (!o || !d) return;
        try {
          const base = known.current?.name === o.name ? Math.max(known.current.rev, o.rev) : o.rev;
          const r = await restoreDiagram(o.name, d, base);
          if (r === "stale") return fail(new ApiError(409, "Can't undo: the diagram changed elsewhere since"));
          known.current = { name: o.name, rev: r };
          own.current = new Set([...own.current].filter((x) => x >= r - 20)).add(r);
          after(o, r);
          await open(o.name);
        } catch (e) {
          fail(e);
        }
      }).finally(() => void inflight.current--);
      queue.current = p;
      return p;
    },
    [fail, open, settled],
  );
  const step = useCallback(
    (step: Step) => replaceWith((s) => snapshot(s, step), (o, rev) => dispatch({ type: "stepped", name: o.name, step, diagram: o.diagram, rev })),
    [replaceWith],
  );
  const restore = useCallback(
    (d: Diagram) => replaceWith((s) => (s.open && isLesson(s.open.name) ? d : undefined), (o, rev) => dispatch({ type: "pushUndo", name: o.name, diagram: o.diagram, base: o.rev, rev })),
    [replaceWith],
  );

  // the whole picture again: on first load, after a resync and after a reconnect
  const reload = useCallback(
    async (name?: string) => {
      try {
        const [registry, diagrams] = await Promise.all([
          api<BlockType[]>("GET", "/api/blocks"),
          api<Summary[]>("GET", "/api/diagrams"),
        ]);
        dispatch({ type: "loaded", registry, diagrams });
        if (!name) return;
        if (diagrams.some((d) => d.name === name)) await open(name);
        else {
          // deleted while the stream was down
          seq.current++;
          dispatch({ type: "loaded", open: null });
          dispatch({ type: "toast", text: `"${name}" was deleted` });
        }
      } catch (e) {
        fail(e);
      }
    },
    [fail, open],
  );

  // the stream outlives the open diagram, so its reset handler reads the current one from a ref
  const current = useRef<string | undefined>(undefined);
  current.current = state.open?.name;
  useEffect(() => {
    dispatch({ type: "theme", theme: initTheme() });
  }, []);
  useEffect(
    () =>
      connect(
        (e) => {
          if (e.type === "run") return dispatch({ type: "run", run: e.run });
          if (e.type === "range") return emitRange(e.range);
          const ev = e.event;
          // a change above the editor's own rev that the editor did not make itself
          if (e.type === "change" && ev.name === current.current && ev.rev > (latest.current.open?.rev ?? Infinity) && inflight.current === 0 && !own.current.has(ev.rev)) {
            dispatch({ type: "toast", text: `Edited elsewhere (rev ${ev.rev})` });
          }
          dispatch({ type: "event", event: ev });
          // the change may have come from elsewhere, so the shown issues are stale
          const name = e.event.name;
          if (e.type === "change" && name === current.current) {
            api<{ issues: Issue[] }>("POST", `/api/diagrams/${enc(name)}/validate`)
              .then((v) => name === current.current && dispatch({ type: "issues", name, issues: v.issues }))
              .catch(fail);
          }
        },
        () => {
          void reload(current.current);
          emitRange({ kind: "resync", n: 0 });
        },
        () => emitRange({ kind: "lost", n: 0 }),
      ),
    [reload, fail],
  );

  const value: Store = {
    state,
    dispatch,
    open,
    create,
    edit,
    arrange,
    undo,
    step,
    restore,
    toggleTheme: () => dispatch({ type: "theme", theme: toggleTheme() }),
  };
  return createElement(Ctx.Provider, { value }, children);
}
