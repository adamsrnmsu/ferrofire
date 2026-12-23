import { useState } from "react";
import { api, download } from "./api";
import { keepInView } from "./ArrangeMenu";
import { say, useStore } from "./store";

const ARCHS = ["x86_64", "aarch64"] as const;

/** `Bundle ▾`: pick an architecture, then download the executable the server built. */
export function Bundle() {
  const { state, dispatch } = useStore();
  const [menu, setMenu] = useState(false);
  const [busy, setBusy] = useState(false);
  const [file, setFile] = useState<{ url: string; name: string }>();
  const name = state.open!.name;
  const fail = (e: unknown) => dispatch({ type: "toast", text: say(e) });
  const build = async (arch: string) => {
    setMenu(false);
    setBusy(true);
    try {
      const r = await api<{ path: string; url: string }>("POST", `/api/diagrams/${encodeURIComponent(name)}/bundle`, { arch });
      setFile({ url: r.url, name: r.url.split("/").pop() ?? `${name}-${arch}` });
    } catch (e) {
      fail(e);
    } finally {
      setBusy(false);
    }
  };
  return (
    <span
      className="menu bundle"
      onKeyDown={(e) => {
        if (e.key !== "Escape" || !menu) return;
        setMenu(false);
        e.currentTarget.querySelector("button")?.focus();
      }}
    >
      <button className="btn" disabled={busy} aria-haspopup="menu" aria-expanded={menu} onClick={() => setMenu(!menu)}>
        {busy ? "Bundling…" : "Bundle ▾"}
      </button>
      {menu && (
        <div ref={keepInView} className="drop" role="menu">
          {ARCHS.map((a) => (
            <button key={a} role="menuitem" className="btn" onClick={() => void build(a)}>
              {a}
            </button>
          ))}
        </div>
      )}
      {file && (
        // a plain link cannot send the token, so the click fetches the file itself
        <a
          className="btn pri"
          href={file.url}
          download={file.name}
          onClick={(e) => {
            e.preventDefault();
            void download(file.url, file.name).catch(fail);
          }}
        >
          Download {file.name}
        </a>
      )}
    </span>
  );
}
