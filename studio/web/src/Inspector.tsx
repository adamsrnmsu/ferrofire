import { useContext, useEffect, useId, useRef, useState, type RefObject } from "react";
import { api, ApiError, type Block, type Param, type ParamSpec, type TagInfo } from "./api";
import { OpenContext } from "./BlockMenu";
import { paramOp } from "./graph";
import { Ladder } from "./LadderDialog";
import { matches } from "./PlotChart";
import { useStore, type Open } from "./store";

/** the allowed words of a Text param with a fixed vocabulary */
const VOCAB: Record<string, string> = { noise: "none, jitter or gaussian" };

/** `Num` params that validation reads as literals, so no expression either (`literal` in ibr.rs, `check_belt` in industrial.rs). */
const LITERAL = new Set(["soc_min", "soc_max", "rrpwr", "rrpwr_dn", "length", "pitch", "eye_window"]);

const shown = (v: Param | undefined) =>
  v === undefined ? "" : Array.isArray(v) ? v.map((x) => (typeof x === "object" ? JSON.stringify(x) : x)).join(", ") : String(v);

/** `names`: what an expression may refer to, from /api/suggest; shown as the input's suggestions. */
function ParamRow({ spec, value, commit, o, block, hidden }: { spec: ParamSpec; value: Param | undefined; commit(text: string): void; o: Open; block: string; hidden?: boolean }) {
  const [text, setText] = useState(shown(value));
  const [names, setNames] = useState<string[]>([]);
  useEffect(() => {
    let live = true;
    if (spec.kind === "Expr")
      api<{ names: string[] }>("GET", `/api/suggest?kind=param&diagram=${encodeURIComponent(o.name)}&block=${encodeURIComponent(block)}&param=${encodeURIComponent(spec.name)}`)
        .then((r) => live && setNames(r.names))
        .catch(() => live && setNames([]));
    return () => {
      live = false;
    };
  }, [spec.kind, spec.name, o.name, o.rev, block]);
  const [refused, setRefused] = useState<string>();
  const why = useId();
  const what = useId();
  const done = () => {
    const t = text.trim();
    if (t === shown(value)) return; // no edit: a refusal stays on screen
    // text that validation would call "must be a number" is not saved; other `Num` text is an expression
    const bad = t !== "" && (spec.kind === "Const" || LITERAL.has(spec.name)) && !Number.isFinite(Number(t));
    setRefused(bad ? `"${t}" is not a number. ${spec.name} did not change.` : undefined);
    if (bad) setText(shown(value));
    else commit(text);
  };
  return (
    <>
    <tr hidden={hidden} className={spec.help ? "helped" : undefined}>
      <td>
        {spec.name}
        {spec.required && <span className="sub"> *</span>}
      </td>
      <td>
        <input
          className="in"
          aria-label={spec.name}
          placeholder={VOCAB[spec.name]}
          title={VOCAB[spec.name]}
          list={names.length ? `names-${block}-${spec.name}` : undefined}
          value={text}
          readOnly={spec.kind === "Points" || spec.kind === "Channels"}
          onChange={(e) => setText(e.target.value)}
          onBlur={done}
          onKeyDown={(e) => e.key === "Enter" && e.currentTarget.blur()}
          aria-invalid={refused !== undefined || undefined}
          aria-describedby={[refused !== undefined && why, spec.help && what].filter(Boolean).join(" ") || undefined}
        />
        {refused !== undefined && (
          <p id={why} className="err" role="alert">
            {refused}
          </p>
        )}
        {names.length > 0 && (
          <datalist id={`names-${block}-${spec.name}`}>
            {names.map((n) => (
              <option key={n} value={n} />
            ))}
          </datalist>
        )}
      </td>
    </tr>
    {spec.help && (
      <tr hidden={hidden} className="help">
        <td colSpan={2} id={what}>{spec.help}</td>
      </tr>
    )}
    </>
  );
}

export function Explain({ o, block, filter = "" }: { o: Open; block: Block; filter?: string }) {
  const [tags, setTags] = useState<TagInfo[]>([]);
  const [shownTag, setShownTag] = useState<string>();
  const [text, setText] = useState<string>();
  useEffect(() => {
    let live = true;
    setText(undefined);
    api<{ tags: TagInfo[] }>("GET", `/api/diagrams/${encodeURIComponent(o.name)}/tags`)
      .then((r) => live && setTags(r.tags))
      .catch(() => live && setTags([])); // a diagram that does not load has no tags; the issues say why
    return () => {
      live = false;
    };
  }, [o.name, o.rev]);
  // an output or input block names its tag in its `tag` parameter; any other tag is named `block.port`
  const mine = tags.filter((t) => t.tag === block.params?.tag || t.tag.startsWith(`${block.id}.`));
  if (mine.length === 0) return null;
  const go = (t: string) =>
    api<{ text: string }>("GET", `/api/diagrams/${encodeURIComponent(o.name)}/explain?tag=${encodeURIComponent(t)}`)
      .then((r) => (setShownTag(t), setText(r.text)))
      .catch((e) => (setShownTag(t), setText(e instanceof ApiError ? e.error : String(e))));
  return (
    <>
      {mine
        .filter((t) => t.modes?.length && matches(`fault tag ${t.tag} ${t.modes.join(" ")}`, filter))
        .map((t) => (
          <p key={t.tag} className="sub">
            Fault tag <span className="mono">{t.tag}</span>: {t.modes!.map((m, i) => `${i} ${m}`).join(", ")}
          </p>
        ))}
      <h3>Explain</h3>
      {mine.map((t) => (
        <button key={t.tag} className="btn" onClick={() => void go(t.tag)}>
          Explain {t.tag}
        </button>
      ))}
      {text !== undefined && <pre className="explain" aria-label={`Explanation of ${shownTag}`}>{text}</pre>}
    </>
  );
}

/** A table longer than this gets a filter box: about where the 340 px inspector starts to scroll (unverified). */
const FILTER_FROM = 9;

function BlockInfo({ o, block, request, seen }: { o: Open; block: Block; request: number; seen: RefObject<number> }) {
  const { state, edit } = useStore();
  const spec = state.registry.find((b) => b.name === block.type);
  const [ladder, setLadder] = useState(false);
  const openInside = useContext(OpenContext);
  const program = block.params?.program;
  const [filter, setFilter] = useState("");
  const [announce, setAnnounce] = useState("");
  const table = useRef<HTMLTableElement>(null);
  // a double-click (or Enter) asks for the parameters: focus the first field, once per request, whichever block it lands on
  useEffect(() => {
    if (seen.current === request) return;
    seen.current = request;
    const first = table.current?.querySelector("input");
    first?.focus();
    table.current?.scrollIntoView?.({ block: "nearest" });
    setAnnounce(`Editing ${block.id}${request % 2 ? "" : "\u00a0"}`); // the alternating no-break space makes a repeat a DOM change, so it is read again
  }, [request, seen, block.id]);
  const ports = o.ports[block.id] ?? [];
  const wired = (port: string) => {
    const end = `${block.id}.${port}`;
    return o.diagram.wires.flatMap((w) => (w.from === end ? [`→ ${w.to}`] : w.to === end ? [`← ${w.from}`] : []));
  };
  return (
    <>
      <h2>{block.id}</h2>
      <div className="sub">
        {block.type}
        {spec ? ` · ${spec.group}` : ""}
      </div>
      {spec && <p className="about">{spec.about ?? spec.doc}</p>}
      {spec?.connects && (
        <>
          <h3>Connects to</h3>
          <p className="about">{spec.connects}</p>
        </>
      )}
      {block.type === "feeder" && <button className="btn" onClick={() => openInside(block.id)}>Look inside</button>}
      <h3>Parameters</h3>
      {(spec?.params.length ?? 0) >= FILTER_FROM && (
        <input className="in" aria-label="Filter parameters" placeholder="Filter parameters" value={filter} onChange={(e) => setFilter(e.target.value)} />
      )}
      <div role="status" className="sr">
        {announce}
      </div>
      <table ref={table}>
        <tbody>
          {(spec?.params ?? []).map((p) => (
            <ParamRow
              hidden={!matches(p.name, filter)}
              key={`${block.id}.${p.name}=${shown(block.params?.[p.name])}`}
              spec={p}
              o={o}
              block={block.id}
              value={block.params?.[p.name]}
              commit={(t) => void edit([paramOp(block.id, p.name, t, p.kind === "List")])}
            />
          ))}
        </tbody>
      </table>
      <h3>Ports</h3>
      <table>
        <tbody>
          {ports.map((p) => (
            <tr key={p.name}>
              <td>
                {p.name} · {p.dir.toLowerCase()}
              </td>
              <td className="sub">{wired(p.name).join(", ") || (p.optional ? "optional" : "not wired")}</td>
            </tr>
          ))}
        </tbody>
      </table>
      {block.type === "plc" && typeof program === "string" && (
        <>
          <button className="btn" onClick={() => setLadder(true)}>
            Edit ladder
          </button>
          {ladder && <Ladder key={program} name={program} block={block.id} onClose={() => setLadder(false)} />}
        </>
      )}
      <Explain o={o} block={block} filter={filter} />
    </>
  );
}

function ModelInfo({ o }: { o: Open }) {
  const d = o.diagram;
  return (
    <>
      <h2>{o.name}</h2>
      <div className="sub">{d.blocks.length} blocks · {d.wires.length} wires</div>
      <h3>Model</h3>
      <table>
        <tbody>
          <tr><td>dt (s)</td><td><span className="val">{d.dt}</span></td></tr>
          <tr><td>substeps</td><td><span className="val">{d.substeps ?? "–"}</span></td></tr>
          {Object.entries(d.params ?? {}).map(([k, v]) => (
            <tr key={k}><td>{k}</td><td><span className="val">{v}</span></td></tr>
          ))}
        </tbody>
      </table>
      <h3>Published tags</h3>
      {(d.publish ?? []).length === 0 ? <div className="sub">Every output block.</div> : (d.publish ?? []).map((t) => <div key={t}><span className="tag">{t}</span></div>)}
    </>
  );
}

/** `editRequest` counts requests to edit parameters; `editSeen` holds the last one acted on, so a plain click never takes focus. */
export function Inspector({ selected, editRequest, editSeen }: { selected?: string; editRequest: number; editSeen: RefObject<number> }) {
  const { state } = useStore();
  const o = state.open;
  if (!o) return <aside className="insp" />;
  const block = o.diagram.blocks.find((b) => b.id === selected);
  return <aside className="insp">{block ? <BlockInfo key={`${o.name}.${block.id}`} o={o} block={block} request={editRequest} seen={editSeen} /> : <ModelInfo o={o} />}</aside>;
}
