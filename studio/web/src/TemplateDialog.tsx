import { useEffect, useState } from "react";
import { api, type Category, type Created, type Summary, type TemplateInfo } from "./api";
import { say, useStore } from "./store";

const TITLES: Record<Category, string> = { power: "Power", water: "Water", industrial: "Industrial" };

/** The templates by category, in the order given, empty categories left out. */
export function group(templates: TemplateInfo[]): Partial<Record<Category, TemplateInfo[]>> {
  const out: Partial<Record<Category, TemplateInfo[]>> = {};
  for (const t of templates) (out[t.category] ??= []).push(t);
  return out;
}

/** What the dialog says of a template that opens without a canvas. */
export const runOnlyLabel = (t: TemplateInfo): string | null => (t.form === "model" ? "run-only: no canvas" : null);

/** Make a diagram or a run-only model from a starter template, then open it. */
export function TemplateDialog({ onClose }: { onClose(): void }) {
  const { open, dispatch } = useStore();
  const [all, setAll] = useState<TemplateInfo[]>([]);
  const [picked, setPicked] = useState<TemplateInfo>();
  const [name, setName] = useState("");
  const [error, setError] = useState<string>();
  const [notice, setNotice] = useState<string>();
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    api<TemplateInfo[]>("GET", "/api/templates").then(setAll, (e) => setError(say(e)));
  }, []);

  const pick = (t: TemplateInfo) => {
    setPicked(t);
    setName(t.name);
    setError(undefined);
  };
  const submit = async () => {
    if (!picked) return;
    setBusy(true);
    setError(undefined);
    try {
      const r = await api<Created>("POST", `/api/templates/${encodeURIComponent(picked.name)}/new`, { name });
      dispatch({ type: "loaded", diagrams: await api<Summary[]>("GET", "/api/diagrams") });
      await open(name);
      // a notice (data to fetch first) stays up to be read
      if (r.notice === null) onClose();
      else setNotice(r.notice);
    } catch (e) {
      setError(say(e));
    } finally {
      setBusy(false);
    }
  };

  const groups = Object.entries(group(all)) as [Category, TemplateInfo[]][];
  return (
    <div className="scrim" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <div className="dialog" role="dialog" aria-label="New from template">
        <h2>New from template</h2>
        {notice !== undefined ? (
          <>
            <p>
              Created <b>{name}</b>. It needs data first:
            </p>
            <pre aria-label="Template notice">{notice}</pre>
            <button className="btn pri" onClick={onClose}>
              Done
            </button>
          </>
        ) : (
          <>
            {groups.map(([cat, ts]) => (
              <section key={cat}>
                <h3>{TITLES[cat]}</h3>
                {ts.map((t) => (
                  <button key={t.name} className="btn" aria-pressed={picked?.name === t.name} onClick={() => pick(t)}>
                    {t.title}
                    {runOnlyLabel(t) && <span className="sub"> ({runOnlyLabel(t)})</span>}
                  </button>
                ))}
              </section>
            ))}
            {picked && (
              <div aria-label="Template details">
                <p>{picked.description}</p>
                {runOnlyLabel(picked) && <p className="sub">{runOnlyLabel(picked)}: run, plot and write tags; there is no diagram to edit.</p>}
                <p className="sub">
                  Source: <a href={picked.source.url} target="_blank" rel="noreferrer">{picked.source.citation}</a>. Licence: {picked.source.licence}
                </p>
                <p className="sub">Try first: {picked.try_first.join(" ")}</p>
                <label className="fld">
                  Name
                  <input className="in wide" aria-label="Name" value={name} onChange={(e) => setName(e.target.value)} />
                </label>
              </div>
            )}
            {error && <div className="err">{error}</div>}
            <div className="acts">
              <button className="btn" onClick={onClose}>
                Cancel
              </button>
              <button className="btn pri" disabled={busy || !picked || !name} onClick={() => void submit()}>
                {busy ? "Creating…" : "Create"}
              </button>
            </div>
          </>
        )}
      </div>
    </div>
  );
}
