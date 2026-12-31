import { afterEach, describe, expect, it, vi } from "vitest";
import type { Diagram, RunEvent, WsEvent } from "./api";
import { initial, loadOpen, reducer, restoreDiagram, snapshot, type Open, type State, pendingPrograms } from "./store";

const dg = (n: number): Diagram => ({
  version: 2,
  dt: 0.01,
  blocks: Array.from({ length: n }, (_, i) => ({ id: `b${i}`, type: "gain" })),
  wires: [],
});
const open = (rev: number): Open => ({ name: "a", rev, diagram: dg(1), ports: {}, issues: [] });
const issue = { block: "b0", port: null, message: "stale" };
const ev = (over: Partial<WsEvent>): WsEvent => ({
  name: "a",
  rev: 5,
  kind: "changed",
  form: "diagram",
  diagram: dg(2),
  ports: { b0: [] },
  error: null,
  text: null,
  dt: null,
  ...over,
});
const st = (over: Partial<State> = {}): State => ({ ...initial, open: open(4), diagrams: [{ name: "a", rev: 4, blocks: 1, kind: "diagram" }], ...over });

it("a model's change event keeps it a model with no blocks", () => {
  const s = reducer(initial, { type: "event", event: ev({ name: "m", form: "model", diagram: null, ports: null }) });
  expect(s.diagrams).toEqual([{ name: "m", rev: 5, blocks: 0, kind: "model" }]);
});

it("a model's change event refreshes the open model's text and dt", () => {
  const m: Open = { name: "m", rev: 2, diagram: { version: 1, dt: 0.1, blocks: [], wires: [] }, ports: {}, issues: [], model: "old" };
  const e = ev({ name: "m", rev: 3, form: "model", diagram: null, ports: null, text: "new", dt: 0.25 });
  const s = reducer(st({ open: m }), { type: "event", event: e });
  expect(s.open).toMatchObject({ rev: 3, model: "new", diagram: { dt: 0.25 } });
  expect(reducer(st({ open: m }), { type: "event", event: { ...e, rev: 2 } }).open).toBe(m);
});

describe("store", () => {
  it("event with a newer rev replaces the open diagram", () => {
    const s = reducer(st({ open: { ...open(4), issues: [issue] } }), { type: "event", event: ev({}) });
    expect(s.open).toMatchObject({ rev: 5, ports: { b0: [] } });
    expect(s.open?.diagram.blocks).toHaveLength(2);
    expect(s.open?.issues).toEqual([issue]); // kept; the provider revalidates after the event
    expect(s.diagrams).toEqual([{ name: "a", rev: 5, blocks: 2, kind: "diagram" }]);
  });

  it("event with an older or equal rev is ignored", () => {
    for (const rev of [4, 3]) {
      const s = reducer(st(), { type: "event", event: ev({ rev }) });
      expect(s.open).toEqual(open(4));
    }
  });

  it("an event for another diagram updates the list and not the canvas", () => {
    const s = reducer(st(), { type: "event", event: ev({ name: "b", rev: 1 }) });
    expect(s.open).toEqual(open(4));
    expect(s.diagrams.map((d) => d.name)).toEqual(["a", "b"]);
  });

  it("deleted event for the open diagram closes it with a toast", () => {
    const s = reducer(st({ run: { name: "a" } as State["run"] }), { type: "event", event: ev({ kind: "deleted", diagram: null, ports: null }) });
    expect(s.open).toBeUndefined();
    expect(s.run).toBeUndefined();
    expect(s.diagrams).toEqual([]);
    expect(s.toasts.map((t) => t.text)).toEqual(['"a" was deleted']);
  });

  it("deleted event for another diagram only drops it from the list", () => {
    const s = reducer(st({ diagrams: [{ name: "a", rev: 4, blocks: 1, kind: "diagram" }, { name: "b", rev: 1, blocks: 0, kind: "diagram" }] }), {
      type: "event",
      event: ev({ name: "b", kind: "deleted", diagram: null }),
    });
    expect(s.open).toEqual(open(4));
    expect(s.diagrams.map((d) => d.name)).toEqual(["a"]);
    expect(s.toasts).toEqual([]);
  });

  it("an error event toasts and keeps the diagram", () => {
    const s = reducer(st(), { type: "event", event: ev({ kind: "error", diagram: null, ports: null, error: "bad yaml" }) });
    expect(s.open).toEqual(open(4));
    expect(s.diagrams).toEqual([{ name: "a", rev: 4, blocks: 1, kind: "diagram" }]);
    expect(s.toasts.map((t) => t.text)).toEqual(["a: bad yaml"]);
  });

  it("run events show only for the open diagram", () => {
    const r = { name: "a", t: 1 } as NonNullable<State["run"]>;
    expect(reducer(st(), { type: "run", run: r }).run).toBe(r);
    expect(reducer(st(), { type: "run", run: { ...r, name: "b" } }).run).toBeUndefined();
    expect(reducer(st({ run: r }), { type: "run", run: undefined }).run).toBeUndefined();
  });

  it("loaded replaces what it carries; a conflict reload toasts", () => {
    let s = reducer(initial, { type: "loaded", registry: [], diagrams: [{ name: "z", rev: 1, blocks: 0, kind: "diagram" }] });
    expect(s.diagrams).toHaveLength(1);
    s = reducer(s, { type: "loaded", open: open(9) });
    expect(s.open?.rev).toBe(9);
    expect(s.diagrams).toHaveLength(1);
    s = reducer(s, { type: "loaded", open: null });
    expect(s.open).toBeUndefined();
    s = reducer(s, { type: "conflictReloaded", open: open(10) });
    expect(s.open?.rev).toBe(10);
    expect(s.toasts.map((t) => t.text)).toEqual(["Changed elsewhere, reloaded"]);
  });

  it("issues, toast, dismiss and theme", () => {
    let s = reducer(st(), { type: "issues", name: "a", issues: [{ block: "b0", port: null, message: "x" }] });
    expect(s.open?.issues).toHaveLength(1);
    expect(reducer(initial, { type: "issues", name: "a", issues: [] })).toEqual(initial);
    s = reducer(s, { type: "toast", text: "hi" });
    const id = s.toasts[0]!.id;
    expect(reducer(s, { type: "dismiss", id }).toasts).toEqual([]);
    expect(reducer(s, { type: "theme", theme: "dark" }).theme).toBe("dark");
  });

  it("drawing_uses_run_program", () => {
    const withProg = (rungs: number): Open => ({ ...open(4), diagram: { ...dg(1), programs: { p: { vars: [], rungs: Array.from({ length: rungs }, () => []) } } } });
    const r = { name: "a", rev: 4 } as NonNullable<State["run"]>;
    let s = reducer(st({ open: withProg(1) }), { type: "run", run: r });
    expect(s.runPrograms?.p?.rungs).toHaveLength(1);
    s = reducer(s, { type: "event", event: ev({ rev: 5, diagram: { ...dg(1), programs: { p: { vars: [], rungs: [[], []] } } } }) });
    expect(s.open?.diagram.programs?.p?.rungs).toHaveLength(2);
    expect(s.runPrograms?.p?.rungs).toHaveLength(1); // an edit after Run does not change the drawn program
    s = reducer(s, { type: "run", run: { ...r, t: 1 } });
    expect(s.runPrograms?.p?.rungs).toHaveLength(1); // later events keep it
    expect(pendingPrograms(s)).toBe(true);
    // an apply: the run now steps the saved revision
    s = reducer(s, { type: "run", run: { ...r, rev: 5 } });
    expect(s.runPrograms?.p?.rungs).toHaveLength(2);
    expect(pendingPrograms(s)).toBe(false);
    s = reducer(s, { type: "run", run: undefined });
    expect(s.runPrograms).toBeUndefined();
    s = reducer(reducer(st({ open: withProg(1) }), { type: "run", run: r }), { type: "run", run: { ...r, stopped: "x" } });
    expect(s.runPrograms).toBeUndefined();
    expect(pendingPrograms(s)).toBe(false);
    // a run of an older revision than the one open: what it steps is not known
    s = reducer(st({ open: withProg(1) }), { type: "run", run: { ...r, rev: 3 } });
    expect([s.runPrograms, pendingPrograms(s)]).toEqual([undefined, true]);
  });
});

describe("lesson undo", () => {
  afterEach(() => vi.unstubAllGlobals());

  it("undoLesson_uses_current_rev_and_refuses_stale", async () => {
    const f = vi.fn(async (_u: string, init: RequestInit) => new Response(JSON.stringify({ rev: 9 }), { status: 200, headers: init.headers }));
    vi.stubGlobal("fetch", f);
    expect(await restoreDiagram("lesson-x", dg(1), 8)).toBe(9);
    expect(f.mock.calls[0]![0]).toBe("/api/diagrams/lesson-x");
    expect(f.mock.calls[0]![1]).toMatchObject({ method: "PUT" });
    expect(JSON.parse(f.mock.calls[0]![1].body as string)).toMatchObject({ base_rev: 8 });
    vi.stubGlobal("fetch", vi.fn(async () => new Response(JSON.stringify({ error: "stale", current: 12 }), { status: 409 })));
    expect(await restoreDiagram("lesson-x", dg(1), 8)).toBe("stale");
    vi.stubGlobal("fetch", vi.fn(async () => new Response("{}", { status: 500 })));
    await expect(restoreDiagram("lesson-x", dg(1), 8)).rejects.toThrow();
  });

  it("an undo never reaches past an edit from elsewhere", () => {
    const at = (s: State, rev: number): State => ({ ...s, open: { ...open(rev), name: "d" } });
    const push = (s: State, n: number, base: number) => reducer(s, { type: "pushUndo", name: "d", diagram: dg(n), base, rev: base + 1 });
    const two = push(push(at(initial, 1), 1, 1), 2, 2);
    expect(two.undoStack.stack).toEqual([dg(1), dg(2)]);
    expect(snapshot(at(two, 3), "undo")).toEqual(dg(2));
    expect(snapshot(at(two, 3), "redo")).toBeUndefined();
    // revision 4 came from elsewhere: no undo, and the next edit starts a new stack
    expect(snapshot(at(two, 4), "undo")).toBeUndefined();
    expect(push(at(two, 4), 4, 4).undoStack.stack).toEqual([dg(4)]);
    // undo moves the snapshot to redo, and a new edit drops the redo
    const undone = reducer(at(two, 3), { type: "stepped", name: "d", step: "undo", diagram: dg(3), rev: 4 });
    expect(snapshot(at(undone, 4), "redo")).toEqual(dg(3));
    const redone = reducer(undone, { type: "stepped", name: "d", step: "redo", diagram: dg(2), rev: 5 });
    expect(redone.undoStack).toEqual({ name: "d", stack: [dg(1), dg(2)], redo: [], rev: 5 });
    expect(push(undone, 5, 4).undoStack.redo).toEqual([]);
    expect(snapshot({ ...at(two, 3), open: { ...open(3), name: "other" } }, "undo")).toBeUndefined();
  });

  it("the undo stack goes when the revisions start again", () => {
    const o = { ...open(5), name: "d" };
    const s = reducer({ ...initial, open: o }, { type: "pushUndo", name: "d", diagram: dg(1), base: 4, rev: 5 });
    expect(reducer(s, { type: "loaded", open: o }).undoStack.stack).toHaveLength(1);
    expect(reducer(s, { type: "loaded", open: { ...o, rev: 1 } }).undoStack.stack).toHaveLength(0);
    const gone = (name: string) => reducer(s, { type: "event", event: ev({ name, kind: "deleted", rev: 5 }) }).undoStack.stack;
    expect(gone("d")).toHaveLength(0);
    expect(gone("other")).toHaveLength(1);
  });

  it("loadOpen gives a model the dt the server sent", async () => {
    vi.stubGlobal("fetch", vi.fn(async () => new Response(JSON.stringify({ kind: "model", rev: 2, text: "t", dt: 0.25 }), { status: 200 })));
    expect((await loadOpen("m")).diagram.dt).toBe(0.25);
  });

  it("the undo stack is per diagram, popped from the top, and marks reset when another diagram opens", () => {
    const push = (s: State, name: string, n: number, base: number) => reducer(s, { type: "pushUndo", name, diagram: dg(n), base, rev: base + 1 });
    const s = push(push(initial, "lesson-a", 1, 1), "lesson-a", 2, 7); // a lesson keeps its stack over an edit from elsewhere
    expect(s.undoStack.stack).toEqual([dg(1), dg(2)]);
    expect(reducer(s, { type: "stepped", name: "lesson-a", step: "undo", diagram: dg(3), rev: 9 }).undoStack).toEqual({ name: "lesson-a", stack: [dg(1)], redo: [dg(3)], rev: 9 });
    expect(reducer(s, { type: "stepped", name: "other", step: "undo", diagram: dg(3), rev: 9 })).toBe(s);
    expect(push(s, "lesson-b", 3, 1).undoStack).toMatchObject({ name: "lesson-b", stack: [dg(3)] });
    const m = reducer(st(), { type: "marks", marks: { b0: "ok" } });
    expect(reducer(m, { type: "loaded", open: { ...open(1), name: "other" } }).marks).toEqual({});
    expect(reducer(m, { type: "loaded", open: open(5) }).marks).toEqual({ b0: "ok" });
  });

  describe("plot", () => {
    const r = (t: number, name = "a"): RunEvent => ({ name, rev: 4, t, step_ms: 10, overruns: 0, values: { x: t }, ports: {}, hardware: "off", stopped: null });
    const times = (s: State) => s.plot.hist.map((x) => x.t);
    it("run events build the plot history", () => {
      const s = [r(1), r(2)].reduce((acc, run) => reducer(acc, { type: "run", run }), st());
      expect(times(s)).toEqual([1, 2]);
    });
    it("the server's record of the run goes before what the page saw, for this run only", () => {
      const s = reducer(st(), { type: "run", run: r(9) });
      const history = { tags: ["x"], t: [7, 8, 9], rows: [[7], [8], [9]] };
      expect(times(reducer(s, { type: "history", name: "a", history }))).toEqual([7, 8, 9]);
      expect(times(reducer(s, { type: "history", name: "z", history }))).toEqual([9]);
      expect(times(reducer(reducer(s, { type: "run", run: undefined }), { type: "history", name: "a", history }))).toEqual([9]);
    });
    it("a run that starts over starts the history over", () => {
      const s = [r(5), r(1)].reduce((acc, run) => reducer(acc, { type: "run", run }), st());
      expect(times(s)).toEqual([1]);
    });
    it("plotTags sets the pick and undefined restores the default", () => {
      let s = reducer(reducer(st(), { type: "run", run: r(1) }), { type: "plotTags", tags: ["x"] });
      expect(s.plot.picked).toEqual(["x"]);
      s = reducer(s, { type: "plotTags", tags: undefined });
      expect(s.plot.picked).toBeUndefined();
    });
    it("a stopped run keeps the plot", () => {
      let s = reducer(st(), { type: "run", run: r(1) });
      s = reducer(s, { type: "run", run: { ...r(2), stopped: "done" } });
      expect(times(s)).toEqual([1]);
    });
    it("plotClear drops the history and keeps the pick", () => {
      const s = reducer(reducer(st(), { type: "run", run: r(1) }), { type: "plotTags", tags: ["x"] });
      expect(reducer(s, { type: "plotClear" }).plot).toEqual({ name: "a", hist: [], picked: ["x"] });
    });
    it("opening another diagram drops its history and pick", () => {
      let s = reducer(reducer(st(), { type: "run", run: r(1) }), { type: "plotTags", tags: ["x"] });
      s = reducer(s, { type: "loaded", open: { ...open(1), name: "b" } });
      expect(s.plot).toEqual({ name: "b", hist: [] });
    });
    it("a run of another diagram does not touch the plot", () => {
      const s = reducer(reducer(st(), { type: "run", run: r(1) }), { type: "run", run: r(2, "z") });
      expect(times(s)).toEqual([1]);
    });
  });
});
