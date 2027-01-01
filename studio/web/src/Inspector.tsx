import { useContext, useEffect, useId, useRef, useState, type CSSProperties, type ReactNode, type RefObject } from "react";
import { api, ApiError, type Block, type Param, type ParamSpec, type TagInfo } from "./api";
import { OpenContext } from "./BlockMenu";
import { boxOf, homeOf, insideOf, nameOf, viewOf } from "./boxes";
import { groupColor, paramOp } from "./graph";
import { Ladder } from "./LadderDialog";
import { matches } from "./PlotChart";
import { useStore, type Open } from "./store";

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
  const called = useId();
  const done = () => {
    const t = text.trim();
    if (t === shown(value)) return; // no edit: a refusal stays on screen
    // text that validation would call "must be a number" is not saved; other `Num` text is an expression
    const bad = t !== "" && (spec.kind === "Const" || LITERAL.has(spec.name)) && !Number.isFinite(Number(t));
    setRefused(bad ? `"${t}" is not a number. ${spec.name} did not change.` : undefined);
    if (bad) setText(shown(value));
    else commit(text);
  };
  const field = {
    className: "in",
    "aria-label": spec.name,
    "aria-invalid": refused !== undefined || undefined,
    "aria-describedby": [refused !== undefined && why, spec.label && called, spec.help && what].filter(Boolean).join(" ") || undefined,
  };
  return (
    <>
      <tr hidden={hidden} className={[spec.help && "helped", !spec.choices && !["Num", "Const"].includes(spec.kind) && "wide"].filter(Boolean).join(" ") || undefined}>
        <td>
          <span id={called} className="lbl">
            {spec.label ?? spec.name}
          </span>
          {spec.required && value === undefined && <span className="need">needed</span>}
          {spec.label && <span className="code">{spec.name}</span>}
        </td>
        <td>
          <span className="field">
            {spec.choices ? (
              <select {...field} value={shown(value)} onChange={(e) => commit(e.target.value)}>
                {/* an empty field keeps the default; a stored word that is not allowed stays in sight */}
                {(value === undefined || !spec.required) && <option value="">{spec.empty ? `${spec.empty} (default)` : "choose"}</option>}
                {[...new Set([...spec.choices, ...(value === undefined ? [] : [shown(value)])])].map((c) => (
                  <option key={c}>{c}</option>
                ))}
              </select>
            ) : (
              <input
                {...field}
                placeholder={spec.empty}
                list={names.length ? `names-${block}-${spec.name}` : undefined}
                value={text}
                readOnly={spec.kind === "Points" || spec.kind === "Channels"}
                onChange={(e) => setText(e.target.value)}
                onBlur={done}
                onKeyDown={(e) => e.key === "Enter" && e.currentTarget.blur()}
              />
            )}
            {spec.unit && <span className="unit">{spec.unit}</span>}
          </span>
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
          <td colSpan={2} id={what}>
            {spec.help}
            {spec.empty && !spec.choices && <span className="dflt"> Empty means {spec.empty}.</span>}
          </td>
        </tr>
      )}
    </>
  );
}

/** One group of the inspector as a card that folds. `force` holds it open while a filter looks inside. */
function Card({ title, note, start = true, force = false, hidden, children }: { title: string; note?: string; start?: boolean; force?: boolean; hidden?: boolean; children: ReactNode }) {
  const [open, setOpen] = useState(start);
  return (
    <details className="group" hidden={hidden} open={force || open} onToggle={(e) => !force && setOpen(e.currentTarget.open)}>
      <summary>
        {title}
        {note && <span className="sub">{note}</span>}
      </summary>
      {children}
    </details>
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
  const settings = useRef<HTMLDivElement>(null);
  // a double-click (or Enter) asks for the parameters: focus the first field, once per request, whichever block it lands on
  useEffect(() => {
    if (seen.current === request) return;
    seen.current = request;
    const first = settings.current?.querySelector<HTMLElement>("table input, table select");
    const card = first?.closest("details");
    if (card) card.open = true; // a folded field takes no focus
    first?.focus();
    settings.current?.scrollIntoView?.({ block: "nearest" });
    setAnnounce(`Editing ${block.id}${request % 2 ? "" : "\u00a0"}`); // the alternating no-break space makes a repeat a DOM change, so it is read again
  }, [request, seen, block.id]);
  const ports = o.ports[block.id] ?? [];
  const params = spec?.params ?? [];
  const long = params.length >= FILTER_FROM;
  // the filter reads what the row shows; a wildcard is for the short name alone
  const found = (p: ParamSpec) => matches(p.name, filter) || matches(`${p.name} ${p.label ?? ""} ${p.section ?? ""} ${p.help ?? ""}`, filter);
  const isSet = (p: ParamSpec) => block.params?.[p.name] !== undefined;
  const sections = [...new Set(params.map((p) => p.section ?? "Parameters"))].map((title) => ({ title, of: params.filter((p) => (p.section ?? "Parameters") === title) }));
  const wired = (port: string) => {
    const end = `${block.id}.${port}`;
    return o.diagram.wires.flatMap((w) => (w.from === end ? [`→ ${w.to}`] : w.to === end ? [`← ${w.from}`] : []));
  };
  return (
    <>
      <h2>{block.id}</h2>
      <div className="kind" style={{ "--hue": groupColor(spec?.group ?? "") } as CSSProperties}>
        {block.type.replaceAll("_", " ")}
        {spec && <span className="sub">{spec.group}</span>}
      </div>
      {spec && <p className="about">{spec.about ?? spec.doc}</p>}
      {spec?.connects && (
        <div className="connects">
          <h3>Connects to</h3>
          <p>{spec.connects}</p>
        </div>
      )}
      {block.type === "feeder" && <button className="btn" onClick={() => openInside(block.id)}>Look inside</button>}
      {params.length > 0 && <h3>Settings</h3>}
      {long && (
        <input className="in" aria-label="Filter parameters" placeholder="Find a setting" value={filter} onChange={(e) => setFilter(e.target.value)} />
      )}
      <div role="status" className="sr">
        {announce}
      </div>
      <div ref={settings}>
        {sections.map(({ title, of }, i) => (
          <Card
            key={title}
            title={title}
            // a long list starts with the groups that matter: the first, what is set, and what is still needed
            start={i === 0 || !long || of.some((p) => isSet(p) || p.required)}
            note={of.some((p) => isSet(p) || p.required) ? undefined : "all on default"}
            force={filter !== ""}
            hidden={!of.some(found)}
          >
            <table>
              <tbody>
                {of.map((p) => (
                  <ParamRow
                    hidden={!found(p)}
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
          </Card>
        ))}
      </div>
      {ports.length > 0 && <h3>Wiring</h3>}
      {ports.length > 0 && (
        <Card title="Ports" note={`${ports.length}`}>
          <table>
            <tbody>
              {ports.map((p) => (
                <tr key={p.name}>
                  <td>
                    {p.name} <span className="code">{p.dir.toLowerCase()}</span>
                  </td>
                  <td className="sub">{wired(p.name).join(", ") || (p.optional ? "optional" : "not wired")}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </Card>
      )}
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

/** A selected subsystem: what it holds, and what each port on its edge is wired to. */
function BoxInfo({ o, id }: { o: Open; id: string }) {
  const openInside = useContext(OpenContext);
  const n = insideOf(o.diagram, id).length;
  const v = viewOf(o.diagram, o.ports, homeOf(o.diagram, id));
  const b = v.boxes.find((x) => x.id === id)!;
  const wired = (end: string) => v.wires.flatMap(({ wire: w }) => (w.from === end ? [`→ ${w.to}`] : w.to === end ? [`← ${w.from}`] : []));
  const ports = [...b.left, ...b.right, ...b.both];
  return (
    <>
      <h2>{nameOf(b)}</h2>
      <div className="sub">subsystem · {n} {n === 1 ? "block" : "blocks"}</div>
      <p className="sub">A box that groups blocks on the canvas. The tags and values of the blocks do not change.</p>
      <button className="btn" onClick={() => openInside(id)}>Look inside</button>
      <h3>Ports</h3>
      {ports.length === 0 && <div className="sub">No wire goes over the edge of this box.</div>}
      <table>
        <tbody>
          {ports.map((p) => (
            <tr key={p.name}>
              <td>{p.name} · {p.dir.toLowerCase()}</td>
              <td className="sub">{wired(p.name).join(", ")}</td>
            </tr>
          ))}
        </tbody>
      </table>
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
  return <aside className="insp">{block ? <BlockInfo key={`${o.name}.${block.id}`} o={o} block={block} request={editRequest} seen={editSeen} /> : boxOf(o.diagram, selected) ? <BoxInfo o={o} id={selected!} /> : <ModelInfo o={o} />}</aside>;
}
