import { useState } from "react";
import { api } from "./api";
import { say, useStore } from "./store";

type Format = "py" | "m";

/** Import a PYPOWER (`py`) or MATPOWER (`m`) case as a new diagram. */
export function ImportDialog({ onClose }: { onClose(): void }) {
  const { open, dispatch } = useStore();
  const [name, setName] = useState("");
  const [format, setFormat] = useState<Format>("py");
  const [text, setText] = useState("");
  const [error, setError] = useState<string>();
  const [warnings, setWarnings] = useState<string[]>();
  const [busy, setBusy] = useState(false);

  const pick = async (f: File | undefined) => {
    if (!f) return;
    setText(await f.text());
    // the extension says the format, and the file name a diagram name
    if (f.name.endsWith(".m")) setFormat("m");
    else if (f.name.endsWith(".py")) setFormat("py");
    if (!name) setName(f.name.replace(/\.[^.]*$/, "").toLowerCase().replace(/[^a-z0-9_-]+/g, "_").replace(/^[^a-z0-9]+/, ""));
  };
  const submit = async () => {
    setBusy(true);
    setError(undefined);
    try {
      const r = await api<{ rev: number; warnings: string[] }>("POST", "/api/import", { name, format, text });
      dispatch({ type: "loaded", diagrams: await api("GET", "/api/diagrams") });
      await open(name);
      // a clean import closes at once; warnings stay up to be read
      if (r.warnings.length === 0) onClose();
      else setWarnings(r.warnings);
    } catch (e) {
      setError(say(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="scrim" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <div className="dialog" role="dialog" aria-label="Import a case">
        <h2>Import a case</h2>
        {warnings ? (
          <>
            <p>
              Imported <b>{name}</b> with {warnings.length} {warnings.length === 1 ? "warning" : "warnings"}:
            </p>
            <ul className="warn" aria-label="Import warnings">
              {warnings.map((w, i) => (
                <li key={i}>{w}</li>
              ))}
            </ul>
            <button className="btn pri" onClick={onClose}>
              Done
            </button>
          </>
        ) : (
          <>
            <label className="fld">
              Name
              <input className="in wide" aria-label="Diagram name" placeholder="ieee9" value={name} onChange={(e) => setName(e.target.value)} />
            </label>
            <label className="fld">
              Format
              <select className="pick" aria-label="Format" value={format} onChange={(e) => setFormat(e.target.value as Format)}>
                <option value="py">PYPOWER (.py)</option>
                <option value="m">MATPOWER (.m)</option>
              </select>
            </label>
            <label className="fld">
              File
              <input type="file" aria-label="Case file" accept=".py,.m,text/plain" onChange={(e) => void pick(e.target.files?.[0])} />
            </label>
            <textarea className="paste" aria-label="Case text" placeholder="…or paste the case here" value={text} onChange={(e) => setText(e.target.value)} />
            {error && <div className="err">{error}</div>}
            <div className="acts">
              <button className="btn" onClick={onClose}>
                Cancel
              </button>
              <button className="btn pri" disabled={busy || !name || !text} onClick={() => void submit()}>
                {busy ? "Importing…" : "Import"}
              </button>
            </div>
          </>
        )}
      </div>
    </div>
  );
}
