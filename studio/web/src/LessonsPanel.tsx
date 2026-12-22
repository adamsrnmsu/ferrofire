import { useEffect, useState } from "react";
import { api, type CheckResult, type Diagram, type LessonSummary, type LessonView, type Op, type ScoreResult, type Summary } from "./api";
import { lessonDiagram, loadProgress, markFor, nextHint, saveProgress, scoreLine, type Progress } from "./lessons";
import { say, snapshot, useStore } from "./store";

const enc = encodeURIComponent;

/** The Lessons side panel: it renders what the lesson API returns and holds no block semantics. */
export function LessonsPanel({ onClose }: { onClose(): void }) {
  const { state, dispatch, open, step: stepEdit, restore, edit } = useStore();
  const [list, setList] = useState<LessonSummary[]>([]);
  const [lesson, setLesson] = useState<LessonView>();
  const [progress, setProgress] = useState<Progress>();
  const [results, setResults] = useState<CheckResult[]>();
  // the rev of the open diagram that `results` were computed for
  const [checkedRev, setCheckedRev] = useState<number>();
  const [hints, setHints] = useState<string[]>([]);
  const [score, setScore] = useState<ScoreResult>();
  const toast = (e: unknown) => dispatch({ type: "toast", text: say(e) });
  useEffect(() => void api<LessonSummary[]>("GET", "/api/lessons").then(setList).catch(toast), []); // eslint-disable-line react-hooks/exhaustive-deps

  const diagram = lesson ? lessonDiagram(lesson.name) : "";
  const here = state.open?.name === diagram;
  const runOnly = lesson?.kind === "run_only";
  const step = progress?.step ?? 0;
  const base = lesson ? `/api/lessons/${enc(lesson.name)}` : "";
  const keep = (p: Progress) => {
    setProgress(p);
    if (lesson) saveProgress(lesson.name, p);
  };
  const clear = (marks = true) => {
    setResults(undefined);
    setScore(undefined);
    if (marks) dispatch({ type: "marks", marks: {} });
  };

  // an edit or Undo after a Check makes its rows, marks and Next stale
  useEffect(() => {
    if (results && checkedRev !== state.open?.rev) clear();
  }, [results, checkedRev, state.open?.rev]); // eslint-disable-line react-hooks/exhaustive-deps
  // revealed hints survive a reload or closing the panel: their texts are fetched again
  const usedHere = progress?.hintsUsed[step] ?? 0;
  useEffect(() => {
    if (!lesson || usedHere === 0) return;
    let live = true;
    Promise.all(Array.from({ length: usedHere }, (_, i) => api<{ hint: string }>("GET", `/api/lessons/${enc(lesson.name)}/steps/${step}/hints/${i + 1}`)))
      .then((hs) => live && setHints(hs.map((h) => h.hint)))
      .catch(toast);
    return () => void (live = false);
  }, [lesson?.name, step]); // eslint-disable-line react-hooks/exhaustive-deps

  const pick = async (name: string) => {
    try {
      const l = await api<LessonView>("GET", `/api/lessons/${enc(name)}`);
      setLesson(l);
      setProgress(loadProgress(name));
      setHints([]);
      clear();
    } catch (e) {
      toast(e);
    }
  };
  const start = async () => {
    if (!lesson) return;
    try {
      let p = progress!;
      if (!state.diagrams.some((d) => d.name === diagram)) {
        const s = await api<{ diagram: string; rev: number }>("POST", `${base}/start`, {});
        dispatch({ type: "loaded", diagrams: await api<Summary[]>("GET", "/api/diagrams") });
        // a run-only model has no diagram to snapshot
        const d = runOnly ? undefined : (await api<{ diagram: Diagram }>("GET", `/api/diagrams/${enc(s.diagram)}`)).diagram;
        p = { step: 0, hintsUsed: [], snapshots: d ? { 0: d } : {} };
        keep(p);
      }
      await open(diagram);
    } catch (e) {
      toast(e);
    }
  };
  const check = async () => {
    try {
      const rev = state.open?.rev;
      const r = await api<{ results: CheckResult[] }>("POST", `${base}/steps/${step}/check`, {});
      setCheckedRev(rev);
      setResults(r.results);
      dispatch({ type: "marks", marks: markFor(r.results) });
    } catch (e) {
      toast(e);
    }
  };
  const hint = async () => {
    const level = nextHint(progress!.hintsUsed[step] ?? 0);
    if (level === null) return;
    try {
      const h = await api<{ hint: string }>("GET", `${base}/steps/${step}/hints/${level}`);
      setHints([...hints, h.hint]);
      const used = [...progress!.hintsUsed];
      used[step] = level;
      keep({ ...progress!, hintsUsed: used });
    } catch (e) {
      toast(e);
    }
  };
  const show = async () => {
    if (!window.confirm("Show me applies this step's solution to your diagram (Undo takes it back). Go on?")) return;
    try {
      const r = await api<{ ops: Op[] }>("POST", `${base}/steps/${step}/show`, {});
      await edit(r.ops);
    } catch (e) {
      toast(e);
    }
  };
  const reset = async () => {
    try {
      let d = progress!.snapshots[step];
      if (!d) {
        if (!window.confirm("No snapshot of this step's start: use the lesson's own start for this step? Your work stays on the Undo stack.")) return;
        d = (await api<{ diagram: Diagram }>("POST", `${base}/steps/${step}/reset`, {})).diagram;
      }
      await restore(d);
      clear();
    } catch (e) {
      toast(e);
    }
  };
  const next = () => {
    if (!state.open || !progress) return;
    setHints([]);
    clear();
    keep({ ...progress, step: step + 1, snapshots: { ...progress.snapshots, [step + 1]: state.open.diagram } });
  };
  const finish = async () => {
    try {
      setScore(await api<ScoreResult>("POST", `${base}/score`, {}));
    } catch (e) {
      toast(e);
    }
  };

  const s = lesson?.steps[step];
  const passed = results !== undefined && results.length > 0 && results.every((r) => r.ok);
  const last = lesson !== undefined && step === lesson.steps.length - 1;
  const used = progress?.hintsUsed[step] ?? 0;
  const canUndo = state.open?.name === diagram && snapshot(state, "undo") !== undefined;
  return (
    <aside className="lessons" aria-label="Lessons">
      <div className="bar">
        <b>Lessons</b>
        <button className="x" aria-label="Close lessons" onClick={onClose}>
          ×
        </button>
      </div>
      {!lesson && (
        <ul>
          {list.map((l) => (
            <li key={l.name}>
              <button className="btn" onClick={() => void pick(l.name)}>
                {l.title}
              </button>
              <div className="sub">
                {l.steps} steps{l.unverified ? " · some numbers unverified" : ""}
              </div>
            </li>
          ))}
        </ul>
      )}
      {lesson && (
        <>
          <h2>{lesson.title}</h2>
          <p>{lesson.goal}</p>
          <button className="btn" onClick={() => setLesson(undefined)}>
            All lessons
          </button>{" "}
          {runOnly && <p className="sub">A run-only lesson: it has no canvas, you write inputs and read outputs.</p>}
          {!here && (
            <button className="btn pri" onClick={() => void start()}>
              {state.diagrams.some((d) => d.name === diagram) ? "Continue" : "Start"}
            </button>
          )}
          {here && s && (
            <>
              <h3>
                Step {step + 1} of {lesson.steps.length}: {s.title}
              </h3>
              <p>{s.say}</p>
              {(results ?? s.checks.map((c) => ({ id: c.text, text: c.text, ok: null, detail: "", unverified: c.source ? !!lesson.sources[c.source]?.unverified : false }))).map((r, i) => (
                <div key={i} className={`row ${r.ok === null ? "" : r.ok ? "ok" : "fail"}`}>
                  <span>{r.ok === null ? "○" : r.ok ? "✓" : "✗"}</span>
                  <span>
                    {r.text}
                    {r.unverified && <b title="the source for this number was not read"> [unverified]</b>}
                    {r.ok === false && r.detail && <small>{r.detail}</small>}
                  </span>
                </div>
              ))}
              <p>
                <button className="btn pri" onClick={() => void check()}>
                  Check
                </button>{" "}
                <button className="btn" disabled={used >= 3 || used >= s.hints} onClick={() => void hint()}>
                  Hint {used + 1 > 3 ? "" : used + 1}
                </button>{" "}
                {!runOnly && (
                  <>
                    <button className="btn" onClick={() => void show()}>
                      Show me
                    </button>{" "}
                    <button className="btn" disabled={!canUndo} onClick={() => void stepEdit("undo")}>
                      Undo
                    </button>{" "}
                    <button className="btn" onClick={() => void reset()}>
                      Reset to step start
                    </button>
                  </>
                )}
              </p>
              {hints.slice(0, used).map((h, i) => (
                <div key={i} className="hint">
                  {h}
                </div>
              ))}
              {passed && <p className="learn">{s.learn}</p>}
              {passed && !last && (
                <button className="btn pri" onClick={next}>
                  Next step
                </button>
              )}
              {passed && last && lesson.score && (
                <button className="btn pri" onClick={() => void finish()}>
                  Score
                </button>
              )}
              {score && <p>{scoreLine(score)}</p>}
            </>
          )}
        </>
      )}
    </aside>
  );
}
