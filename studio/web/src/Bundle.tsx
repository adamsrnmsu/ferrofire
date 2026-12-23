import { useMemo, useState } from "react";
import { api, download } from "./api";
import { keepInView } from "./ArrangeMenu";
import { say, useStore } from "./store";

const ARCHS = ["x86_64", "aarch64"] as const;

type Job = { of: object; busy: boolean; file?: { url: string; name: string } };

/** The build of diagram `name` and its download. The app holds it: the header remounts the button when it folds or
 * unfolds. `name` is undefined while there is no button (range mode). */
export function useBundle(name: string | undefined) {
  const { dispatch } = useStore();
  // a new one for another diagram or mode: it starts clean, and a late answer for the old one is dropped
  const of = useMemo(() => ({ name }), [name]);
  const [job, setJob] = useState<Job>();
  const mine = job?.of === of ? job : undefined;
  const update = (change: Partial<Job>) => setJob((j) => (j?.of === of ? { ...j, ...change } : j));
  const fail = (e: unknown) => dispatch({ type: "toast", text: say(e) });
  const build = async (arch: string) => {
    setJob({ of, busy: true, file: mine?.file });
    try {
      const r = await api<{ path: string; url: string }>("POST", `/api/diagrams/${encodeURIComponent(name!)}/bundle`, { arch });
      update({ busy: false, file: { url: r.url, name: r.url.split("/").pop() ?? `${name}-${arch}` } });
    } catch (e) {
      update({ busy: false });
      fail(e);
    }
  };
  return { busy: mine?.busy ?? false, file: mine?.file, build, fail };
}

/** `Bundle ▾`: pick an architecture, then download the executable the server built. */
export function Bundle({ busy, file, build, fail }: ReturnType<typeof useBundle>) {
  const [menu, setMenu] = useState(false);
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
            <button key={a} role="menuitem" className="btn" onClick={() => {
              setMenu(false);
              void build(a);
            }}>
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
