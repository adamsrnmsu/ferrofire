import "@xyflow/react/dist/style.css";
import { Background, Controls, Handle, MiniMap, Panel, Position, ReactFlow, ReactFlowProvider, useReactFlow, useStore as useFlow, type Edge, type EdgeProps, type Node, type NodeProps } from "@xyflow/react";
import { createContext, useContext, useEffect, useMemo, useRef, useState } from "react";
import { api } from "./api";
import { amps, counts, findBus, grouped, groupState, level, linkState, MOST, near, partName, phaseNames, places, power, tap, tree, volts, type Bus, type Cut, type Feeder, type Hung, type Link } from "./feeder";
import { sig } from "./live";
import { say, useStore } from "./store";

const COL = 160;
const ROW = 70;
/** the height of a bus bar; its line enters in the middle */
const BAR = 44;
/** under this zoom the words are too small to read: the bars get wide instead, for their colours */
const FAR = 0.5;
const FIT = { padding: 0.08, maxZoom: 1.1 };
/** a picture this big gets a map */
const MAP_FROM = 40;

const Inside = createContext<{ f: Feeder; hung: Map<number, Hung[]>; picked?: string; go(bus: number): void } | null>(null);
const useInside = () => ({ ...useContext(Inside)!, v: useStore().state.run?.values });
const busId = (i: number) => `bus-${i}`;
const linkId = (ls: Link[]) => ls.map((l) => l.device).join("+");
const pu = (x: number) => x.toFixed(3);
/** the picked part has its whole name on the card */
const short = (name: string) => (name.length > 10 ? `${name.slice(0, 9)}…` : name);

/** Where lines meet the bar of a bus: in on the left, on to the right, and down to the branches below. */
const Ends = () => (
  <>
    <Handle id="in" type="target" position={Position.Left} isConnectable={false} />
    <Handle id="on" type="source" position={Position.Right} isConnectable={false} />
    <Handle id="down" type="source" position={Position.Bottom} isConnectable={false} />
  </>
);

/** `▼ 1155 kW`: what hangs on a bus, one figure for all its loads and one for all its capacitors. */
function Hanging({ all }: { all: Hung[] }) {
  const { v } = useInside();
  const of = (kind: Hung["kind"], unit: string, draw: string) => {
    const mine = all.filter((h) => h.kind === kind);
    if (mine.length === 0) return null;
    const on = mine.some((h) => (v?.[`${h.device}.active`] ?? 1) !== 0);
    return (
      <span>
        <svg viewBox="0 0 12 12" aria-hidden="true"><path d={draw} /></svg>
        {on ? `${sig(mine.reduce((s, h) => s + power(h, v), 0), 3)} ${unit}` : "off"}
      </span>
    );
  };
  return (
    <div className="hang">
      {of("load", "kW", LOAD)}
      {of("capacitor", "kvar", CAP)}
    </div>
  );
}
const LOAD = "M6 0V4M1 4H11L6 11Z";
const CAP = "M6 0V4.5M1 4.5H11M1 7.5H11M6 7.5V12";

function BusNode({ data }: NodeProps<Node<{ bus: number }>>) {
  const { f, hung, picked, v } = useInside();
  const b = f.buses[data.bus]!;
  const l = level(b, f, v);
  return (
    <div className={`fbus ${l?.tone ?? "idle"}${picked === busId(data.bus) ? " picked" : ""}`}>
      <i />
      <Ends />
      <b className="id">{b.name}</b>
      <span className="pu">
        {l?.word !== "dark" && l && pu(l.pu)} {l?.word && <strong>{l.word}</strong>} {f.source === data.bus && <em>supply</em>}
      </span>
      <Hanging all={hung.get(data.bus) ?? []} />
    </div>
  );
}

function CutNode({ data }: NodeProps<Node<{ cut: Cut }>>) {
  const { go } = useInside();
  const { to, count, up } = data.cut;
  return (
    <div className="cutbox">
      <Ends />
      <button className="btn cut nodrag" onClick={() => go(to)}>
        {count.toLocaleString("en-US")} more {up && "toward the supply"}
      </button>
    </div>
  );
}

/** The sign of a part, drawn round 0,0 on its line. */
function Sign({ kind, open }: { kind: Link["kind"]; open: boolean }) {
  switch (kind) {
    case "switch":
      return <rect className={open ? "sign" : "sign full"} x={-7} y={-7} width={14} height={14} />;
    case "transformer":
      return <><circle className="sign" cx={-5} r={8} /><circle className="sign clear" cx={5} r={8} /></>;
    case "regulator":
      return <><circle className="sign" r={9} /><path className="sign" d="M-9 9L10 -10M4 -10H10V-4" /></>;
    case "reactor":
      return <rect className="sign" x={-11} y={-5} width={22} height={10} />;
    case "capacitor":
      return <path className="sign" d="M-3 -8V8M3 -8V8" />;
    default:
      return null;
  }
}

function LinkEdge({ data, sourceX: x, sourceY: y, targetX: tx, targetY: ty }: EdgeProps<Edge<{ ls: Link[]; tie: boolean }>>) {
  const { picked, v } = useInside();
  const { ls, tie } = data!;
  const first = ls[0]!;
  const state = groupState(ls, v);
  const taps = ls.flatMap((l) => tap(l, v) ?? []);
  const [lo, hi] = [Math.min(...taps), Math.max(...taps)];
  const phases = Math.max(...ls.map((l) => l.phases.length), ls.length);
  const at = tie ? [(x + tx) / 2, (y + ty) / 2] : [tx - 36, ty];
  const line = first.kind === "line";
  return (
    <g className={`flink ${state === "closed" ? "" : "open"}${picked === linkId(ls) ? " picked" : ""}`}>
      <path className="wire" d={tie ? `M${x} ${y}L${tx} ${ty}` : `M${x} ${y}V${ty}H${tx}`} strokeWidth={1 + phases} />
      <path className="grab" d={tie ? `M${x} ${y}L${tx} ${ty}` : `M${x} ${y}V${ty}H${tx}`} />
      <g transform={`translate(${at[0]} ${at[1]})`}>
        <Sign kind={first.kind} open={state !== "closed"} />
        {!line && <text x={28} y={-13} textAnchor="end">{ls.length > 1 ? `${ls.length} ${first.kind}s` : short(partName(first.device))}</text>}
        {state !== "closed" ? <text className="state" y={line ? -5 : 22} textAnchor="middle">{state}</text> : taps.length > 0 && <text y={22} textAnchor="middle">{lo === hi ? `tap ${pu(lo)}` : `${pu(lo)} to ${pu(hi)}`}</text>}
      </g>
    </g>
  );
}

const nodeTypes = { bus: BusNode, cut: CutNode };
const edgeTypes = { link: LinkEdge };

/** The nodes and edges of the part that is shown. */
function drawing(f: Feeder, t: ReturnType<typeof tree>, focus: number) {
  const shown = near(t, focus);
  const { at, cuts } = places(t, shown);
  const xy = (p: { col: number; row: number }) => ({ x: p.col * COL, y: p.row * ROW });
  const fixed = { draggable: false, connectable: false };
  const nodes: Node[] = [...at].map(([i, p]) => ({ id: busId(i), type: "bus", position: xy(p), width: COL - 20, height: BAR, data: { bus: i }, ariaLabel: `Bus ${f.buses[i]!.name}`, ...fixed }));
  const more = (c: Cut) => `more-${c.at}${c.up ? "-up" : ""}`;
  nodes.push(...cuts.map((c): Node => ({ id: more(c), type: "cut", position: { x: c.col * COL, y: c.row * ROW }, width: COL - 20, height: BAR, data: { cut: c }, focusable: false, ...fixed })));
  const row = (id: number) => at.get(id)!.row;
  const edges: Edge[] = grouped(f, shown).map((ls) => {
    const l = ls[0]!;
    // drawn from the supply on, whichever way the file has it
    const [a, b] = t.parent[l.from] === l.to ? [l.to, l.from] : [l.from, l.to];
    const tie = t.parent[b] !== a;
    return { id: linkId(ls), type: "link", source: busId(a), target: busId(b), sourceHandle: tie || row(a) === row(b) ? "on" : "down", targetHandle: "in", data: { ls, tie }, ariaLabel: ls.map((x) => `${x.kind} ${partName(x.device)}`).join(", ") };
  });
  edges.push(...cuts.map((c): Edge => ({ id: `to-${more(c)}`, source: c.up ? more(c) : busId(c.at), target: c.up ? busId(c.at) : more(c), sourceHandle: c.up || row(c.at) === c.row ? "on" : "down", targetHandle: "in", type: "step", className: "cutline", focusable: false })));
  return { nodes, edges, at, big: shown.size < f.buses.length };
}

/** What is known of one bus or of one link. It is at the lower left, where a tree from the upper left has the least. */
function Card({ picked, links, onClose }: { picked: string; links: Link[][]; onClose(): void }) {
  const { f, hung, v } = useInside();
  const bus = picked.startsWith("bus-") ? Number(picked.slice(4)) : undefined;
  const ls = links.find((l) => linkId(l) === picked);
  return (
    <Panel position="bottom-left" className="partcard" aria-label="The picked part">
      <button className="x" aria-label="Close" onClick={onClose}>×</button>
      {bus !== undefined ? <BusCard b={f.buses[bus]!} hung={hung.get(bus) ?? []} /> : ls?.map((l) => <LinkCard key={l.device} l={l} />)}
      {!v && <p className="sub">Press Run live to see its values.</p>}
    </Panel>
  );
}
const Rows = ({ names, values, fmt, unit }: { names: string[]; values: number[]; fmt(x: number): string; unit: string }) =>
  values.length === 0 ? null : (
    <table>
      <tbody>
        {values.map((x, k) => (
          <tr key={k}><td>phase {names[k]}</td><td className="mono">{fmt(x)} {unit}</td></tr>
        ))}
      </tbody>
    </table>
  );
function BusCard({ b, hung }: { b: Bus; hung: Hung[] }) {
  const { f, v } = useInside();
  const word = level(b, f, v)?.word;
  return (
    <>
      <h2>Bus {b.name}{word && ` · ${word}`}</h2>
      <div className="sub">{sig(b.kv, 3)} kV to neutral · phases {phaseNames(b.phases).join(" ")}</div>
      <Rows names={phaseNames(b.phases)} values={volts(b, v)} fmt={pu} unit="pu" />
      {hung.map((h) => (
        <div key={h.device}>{h.kind} {partName(h.device)}: {(v?.[`${h.device}.active`] ?? 1) === 0 ? "off" : `${sig(power(h, v), 4)} ${h.kind === "load" ? "kW" : "kvar"}`}</div>
      ))}
    </>
  );
}
function LinkCard({ l }: { l: Link }) {
  const { v } = useInside();
  const t = tap(l, v);
  return (
    <>
      <h2>{l.kind} {partName(l.device)} · {linkState(l, v)}</h2>
      {t !== undefined && <div>tap {t.toFixed(5)}</div>}
      <Rows names={phaseNames(l.phases)} values={amps(l, v)} fmt={(x) => sig(x, 4)} unit="A" />
      {l.kind !== "reactor" && <div className="sub">To open or close it, write <span className="tag">{l.device}.active</span> in Live controls.</div>}
    </>
  );
}

const Swatch = ({ tones }: { tones: string[] }) => <>{tones.map((t) => <i key={t} className={t} />)}</>;
const Mini = ({ kind, open = false }: { kind: Link["kind"]; open?: boolean }) => (
  <svg viewBox="-15 -12 30 24" aria-hidden="true"><path className="wire" strokeWidth={2} d="M-15 0H15" /><Sign kind={kind} open={open} /></svg>
);
function Key() {
  const { f, v } = useInside();
  const has = (k: string) => f.links.some((l) => l.kind === k);
  return (
    <div className="scale fkey" role="group" aria-label="Key">
      {v ? (
        <div>
          <b>Voltage (pu)</b> <Swatch tones={["cool4"]} /> under {f.vmin} low <Swatch tones={["cool1", "cool0", "even", "warm0", "warm1"]} /> in the limits <Swatch tones={["warm4"]} /> over {f.vmax} high <Swatch tones={["dark"]} /> dark
        </div>
      ) : (
        <div>Press Run live to see the voltages and what is open.</div>
      )}
      <div>
        {has("switch") && <><Mini kind="switch" /> switch closed <Mini kind="switch" open /> open</>}
        {has("transformer") && <><Mini kind="transformer" /> transformer</>}
        {has("regulator") && <><Mini kind="regulator" /> regulator</>}
        <svg viewBox="0 0 12 12" aria-hidden="true"><path d={LOAD} /></svg> load
        <svg viewBox="0 0 12 12" aria-hidden="true"><path d={CAP} /></svg> capacitor
      </div>
    </div>
  );
}

function OneLine({ f }: { f: Feeder }) {
  const { state } = useStore();
  const rf = useReactFlow();
  const far = useFlow((s) => s.transform[2] < FAR);
  const t = useMemo(() => tree(f), [f]);
  const [focus, setFocus] = useState(f.source ?? 0);
  const [picked, setPicked] = useState<string>();
  const [find, setFind] = useState("");
  const [lost, setLost] = useState(false);
  // `n` makes a second search for the same bus go there again
  const [to, setTo] = useState<{ bus: number; n: number }>();
  const d = useMemo(() => drawing(f, t, focus), [f, t, focus]);
  const links = useMemo(() => grouped(f, new Set(f.buses.keys())), [f]);
  const hung = useMemo(() => {
    const m = new Map<number, Hung[]>();
    for (const h of f.hung) m.set(h.bus, [...(m.get(h.bus) ?? []), h]);
    return m;
  }, [f]);
  const v = state.run?.values;
  const look = (bus: number) => {
    const p = d.at.get(bus);
    if (p) void rf.setCenter(p.col * COL + COL / 2, p.row * ROW + BAR / 2, { zoom: Math.max(rf.getZoom(), 0.9) });
  };
  const moved = useRef(false);
  // all of a small feeder; of a big one the supply, which is at the top left
  const start = () => void (d.big ? rf.setViewport({ x: 40, y: 60, zoom: 0.9 }) : rf.fitView(FIT));
  useEffect(() => {
    if (to) look(to.bus);
  }, [to, d]); // eslint-disable-line react-hooks/exhaustive-deps
  // the plots of a run take a part of the picture: fit to what is left, unless the user has moved the view
  const live = state.run !== undefined;
  useEffect(() => {
    if (moved.current || to) return;
    const h = setTimeout(start, 50);
    return () => clearTimeout(h);
  }, [live]); // eslint-disable-line react-hooks/exhaustive-deps
  const go = (bus: number) => {
    if (!d.at.has(bus)) setFocus(bus);
    setPicked(busId(bus));
    setTo((x) => ({ bus, n: (x?.n ?? 0) + 1 }));
  };
  const search = (text: string) => {
    const bus = findBus(f, text);
    setLost(bus === undefined);
    if (bus !== undefined) go(bus);
  };
  return (
    <Inside.Provider value={{ f, hung, picked, go }}>
      <div className="fbar">
        <form
          role="search"
          onSubmit={(e) => {
            e.preventDefault();
            search(find);
          }}
        >
          <input
            className="sel"
            aria-label="Find a bus"
            placeholder="Find a bus…"
            list="feeder-buses"
            value={find}
            onChange={(e) => {
              setFind(e.target.value);
              setLost(false);
              // a pick from the list is a whole name, and needs no Enter
              if ((e.nativeEvent as InputEvent).inputType === undefined || (e.nativeEvent as InputEvent).inputType === "insertReplacementText") search(e.target.value);
            }}
          />
          <datalist id="feeder-buses">{f.buses.map((b) => <option key={b.name} value={b.name} />)}</datalist>
          <button className="btn">Find</button>
        </form>
        <span role="status" className="err">{lost && `No bus has “${find}” in its name.`}</span>
        <Key />
        {d.big && <span className="sub">Too many for one picture: you see the {MOST} buses nearest to {f.buses[focus]!.name}. Find a bus to go to its part, or press a box that says how many more there are.</span>}
      </div>
      <div className={`fmap${far ? " far" : ""}`}>
        <ReactFlow
          nodes={d.nodes}
          edges={d.edges}
          nodeTypes={nodeTypes}
          edgeTypes={edgeTypes}
          colorMode={state.theme}
          nodesConnectable={false}
          deleteKeyCode={null}
          zoomOnDoubleClick={false}
          minZoom={0.1}
          onInit={start}
          onMoveStart={(e) => {
            if (e) moved.current = true; // without an event it is a fit
          }}
          onNodeClick={(_, n) => n.type === "bus" && setPicked(n.id)}
          onEdgeClick={(_, e) => e.type === "link" && setPicked(e.id)}
          onPaneClick={() => setPicked(undefined)}
          onKeyDown={(e) => {
            const el = (e.target as HTMLElement).closest<HTMLElement>(".react-flow__node, .react-flow__edge");
            if (e.key === "Enter" && el && el === (e.target as unknown)) setPicked(el.dataset.id);
          }}
          proOptions={{ hideAttribution: true }}
        >
          <Background color="var(--dot)" gap={20} size={1} />
          <Controls showInteractive={false} fitViewOptions={FIT} />
          {d.nodes.length >= MAP_FROM && <MiniMap style={{ width: 150, height: 110 }} pannable zoomable nodeClassName={(n) => (n.type === "bus" ? (level(f.buses[(n.data as { bus: number }).bus]!, f, v)?.tone ?? "idle") : "idle")} />}
          {picked && <Card picked={picked} links={links} onClose={() => setPicked(undefined)} />}
        </ReactFlow>
      </div>
    </Inside.Provider>
  );
}

/** What is inside the feeder of the open diagram, in place of its canvas. `block` is the block that was opened. */
export function FeederView({ block, onBack }: { block: string; onBack(): void }) {
  const o = useStore().state.open!;
  const [got, setGot] = useState<{ f?: Feeder; error?: string }>({});
  useEffect(() => {
    let mine = true;
    setGot({});
    api<Feeder>("GET", `/api/diagrams/${encodeURIComponent(o.name)}/feeder`)
      .then((f) => mine && setGot({ f }))
      .catch((e) => mine && setGot({ error: say(e) }));
    return () => {
      mine = false;
    };
  }, [o.name, o.rev]);
  const file = o.diagram.blocks.find((b) => b.id === block)?.params?.file;
  return (
    <section className="inside" aria-label={`Inside ${block}`}>
      <nav className="crumbs" aria-label="Where you are">
        <button className="btn" autoFocus onClick={onBack}>← Back</button>
        <button className="crumb" onClick={onBack}>{o.name}</button>
        <span aria-hidden="true">›</span>
        <b aria-current="page">{block}</b>
        <span className="sub">{got.f && `${counts(got.f)}. `}For looking only: to change the parts, change {typeof file === "string" ? file : "the feeder file"}.</span>
      </nav>
      {got.error !== undefined ? (
        <p className="err" role="alert">{got.error}</p>
      ) : got.f ? (
        <ReactFlowProvider>
          <OneLine f={got.f} />
        </ReactFlowProvider>
      ) : (
        <p className="sub">Reading the feeder file…</p>
      )}
    </section>
  );
}
