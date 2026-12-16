import { useEffect, useState } from "react";
import { api } from "./api";
import { loadProgress } from "./lessons";
import { say, useStore } from "./store";

export const DISCLOSURE =
  "Asking sends your open diagram, your question and the lesson text up to your current step to Anthropic (api.anthropic.com), using your own API key. The key stays in this server's memory and is never shown again. Nothing is sent until you ask.";

export interface TutorState { acked: boolean; buildForMe: boolean }
/** The disclosure is read before the first call, and the tutor never edits unless asked to. */
export const initialTutor: TutorState = { acked: false, buildForMe: false };
export const showDisclosure = (s: TutorState): boolean => !s.acked;
export const canAsk = (s: TutorState, configured: boolean, question: string): boolean => configured && s.acked && question.trim() !== "";

/** The lesson a `lesson-<name>` diagram belongs to. */
export const lessonOf = (diagram: string): string | undefined => (diagram.startsWith("lesson-") ? diagram.slice(7) : undefined);

/** The optional AI tutor: a key you bring, an explanation or a hint, and (only if you turn it on) edits. */
export function TutorPanel({ onClose }: { onClose(): void }) {
  const { state, dispatch } = useStore();
  const [t, setT] = useState(initialTutor);
  const [configured, setConfigured] = useState(false);
  const [key, setKey] = useState("");
  const [question, setQuestion] = useState("");
  const [answer, setAnswer] = useState<string>();
  const [busy, setBusy] = useState(false);
  const toast = (e: unknown) => dispatch({ type: "toast", text: say(e) });
  useEffect(() => void api<{ configured: boolean }>("GET", "/api/tutor/key").then((r) => setConfigured(r.configured), toast), []); // eslint-disable-line react-hooks/exhaustive-deps

  const diagram = state.open?.name;
  const lesson = diagram ? lessonOf(diagram) : undefined;
  const setKeyNow = async () => {
    try {
      setConfigured((await api<{ configured: boolean }>("POST", "/api/tutor/key", { key })).configured);
    } catch (e) {
      toast(e);
    } finally {
      setKey("");
    }
  };
  const removeKey = () => api<{ configured: boolean }>("DELETE", "/api/tutor/key").then((r) => setConfigured(r.configured), toast);
  const ask = async () => {
    if (!diagram) return;
    setBusy(true);
    try {
      const step = lesson ? loadProgress(lesson).step : 0;
      const r = await api<{ answer: string }>("POST", "/api/tutor", { diagram, lesson, step, question, build_for_me: t.buildForMe });
      setAnswer(r.answer);
    } catch (e) {
      toast(e);
    } finally {
      setBusy(false);
    }
  };

  return (
    <aside className="lessons" aria-label="Tutor">
      <h2>
        Tutor{" "}
        <button className="btn" onClick={onClose} aria-label="Close tutor">
          ×
        </button>
      </h2>
      {showDisclosure(t) && (
        <p className="sub">
          {DISCLOSURE}{" "}
          <button className="btn" onClick={() => setT({ ...t, acked: true })}>
            I understand
          </button>
        </p>
      )}
      {configured ? (
        <p className="sub">
          API key set.{" "}
          <button className="btn" onClick={() => void removeKey()}>
            Remove key
          </button>
        </p>
      ) : (
        <p>
          <input type="password" autoComplete="off" placeholder="Your Anthropic API key" value={key} onChange={(e) => setKey(e.target.value)} />{" "}
          <button className="btn" disabled={key === ""} onClick={() => void setKeyNow()}>
            Use key
          </button>
        </p>
      )}
      <label>
        <input type="checkbox" checked={t.buildForMe} onChange={(e) => setT({ ...t, buildForMe: e.target.checked })} /> Build for me (the tutor may edit this diagram; Undo still works)
      </label>
      <textarea aria-label="Question" rows={4} value={question} onChange={(e) => setQuestion(e.target.value)} placeholder={diagram ? "Ask about your diagram" : "Open a diagram first"} />
      <button className="btn pri" disabled={busy || !diagram || !canAsk(t, configured, question)} onClick={() => void ask()}>
        {busy ? "Asking…" : "Ask"}
      </button>
      {answer !== undefined && <p style={{ whiteSpace: "pre-wrap" }}>{answer}</p>}
    </aside>
  );
}
