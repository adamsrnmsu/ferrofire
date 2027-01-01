import "@xyflow/react/dist/style.css";
import { Controls, Panel, ReactFlow, useReactFlow, useStore, type Edge, type Node } from "@xyflow/react";
import { useEffect, useMemo, useRef, useState } from "react";
import { errText } from "./api";
import { HostNode, healthLabel, type HostData } from "./HostNode";
import { plural } from "./rangeHelp";
import { rangeLayout } from "./rangeLayout";
import { RangeArmBar } from "./RangeArmDialog";
import { rangeApi, type FoundRanges } from "./rangeApi";
import { useWriting, type ArmCtl, type DecoyAlert, type RangeState } from "./rangeStore";
import type { Theme } from "./theme";

const nodeTypes = { host: HostNode };

interface Props {
  state: RangeState;
  theme: Theme;
  selected: string | undefined;
  onSelect(host: string): void;
  /** Connect (true) or Disconnect (false) */
  onConnect(on: boolean): void;
  /** sync items for each host, from the Sync tab */
  drift?: Record<string, number>;
  arm?: ArmCtl;
  /** what happened on the decoys */
  alerts?: DecoyAlert[];
  /** show the range in this folder and connect it */
  onOpen?(dir: string): Promise<void>;
}

/** The list of the ranges that Studio can open. With a range on screen it shows only when there is another one to choose. */
function RangePick({ shown, onOpen }: { shown: boolean; onOpen(dir: string): Promise<void> }) {
  const [found, setFound] = useState<FoundRanges>();
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string>();
  const load = () => rangeApi.found().then(setFound, (e: unknown) => setErr(errText(e)));
  useEffect(() => void load(), []);
  const pick = async (dir: string) => {
    setBusy(true);
    setErr(undefined);
    await onOpen(dir).then(load, (e: unknown) => setErr(errText(e)));
    setBusy(false);
  };
  const all = found?.ranges ?? [];
  return (
    <>
      {all.length > (shown ? 1 : 0) && (
        <select className="sel" aria-label="Range to show" disabled={busy} value={all.find((r) => r.open)?.dir ?? ""} onChange={(e) => void pick(e.target.value)}>
          <option value="" disabled>
            Choose a range
          </option>
          {all.map((r) => (
            <option key={r.dir} value={r.dir} title={r.dir}>
              {r.name} ({plural(r.hosts, "host")})
            </option>
          ))}
        </select>
      )}
      {!shown && found && all.length === 0 && (
        <p className="sub">
          Studio found no range in <code>{found.in}</code>. Put the folder of a range there, or start Studio with <code>ferrofire studio --range &lt;dir&gt;</code>.{" "}
          <button className="btn" onClick={() => void load()}>
            Look again
          </button>
        </p>
      )}
      {err && <p role="alert" className="err">{err}</p>}
    </>
  );
}

/** What the person must know before they trust the picture: the stream dropped, or a load failed. */
function Notice({ state }: { state: RangeState }) {
  return (
    <>
      {state.stale && <p role="alert" className="err">Stream lost, reconnecting. Health and values may be old.</p>}
      {state.error && <p role="alert" className="err">Could not load the range: {state.error}</p>}
    </>
  );
}

// room for the Connect button and the arm bar at the top, the hidden-hosts note at the bottom and the zoom buttons at the right, so no node is under them
const FIT = { padding: { top: "64px", bottom: "40px", left: "24px", right: "48px" } } as const;

/** Who contacted the decoy `host`, short enough for its node. */
function alertText(alerts: DecoyAlert[], host: string): string | undefined {
  const mine = alerts.filter((a) => a.host === host);
  if (mine.length > 1) return `contacted by ${mine.length} sources`;
  return mine[0] && `contacted by ${mine[0].name ?? mine[0].from}`;
}

const NONE: DecoyAlert[] = [];

/** Fit the graph again when its box changes size (the side panel was resized, expanded or collapsed). */
function Refit() {
  const { fitView } = useReactFlow();
  const w = useStore((s) => s.width);
  const h = useStore((s) => s.height);
  useEffect(() => {
    const t = requestAnimationFrame(() => void fitView({ duration: 0, ...FIT }));
    return () => cancelAnimationFrame(t);
  }, [w, h, fitView]);
  return null;
}

export function RangeView({ state, theme, selected, onSelect, onConnect, drift, arm, onOpen, alerts = NONE }: Props) {
  const { range, health, connected } = state;
  const writing = useWriting(state.writes);
  // A new node object has no size, so React Flow hides it until a resize that may not come: hand each one its last measured size.
  const size = useRef(new Map<string, { width?: number; height?: number }>());
  const { nodes, edges } = useMemo(() => {
    if (!range) return { nodes: [] as Node[], edges: [] as Edge[] };
    const at = rangeLayout(range.nodes);
    const nodes: Node[] = range.nodes.map((n) => {
      const h = health[n.host] ?? "unreachable";
      const data: HostData = { host: n.host, role: n.role, ip: n.ifaces[0]?.address ?? "", health: h, label: healthLabel(h, connected), drift: drift?.[n.host] ?? 0, writing: writing.has(n.host), decoy: n.decoy, alert: alertText(alerts, n.host) };
      return { id: n.host, type: "host", position: at[n.host]!, data: { ...data, onSelect }, selected: n.host === selected, measured: size.current.get(n.host) };
    });
    // an edge leaves the column on the left, so none loops back
    const edges: Edge[] = range.edges.map((e) => {
      const [source, target] = (at[e.from]?.x ?? 0) <= (at[e.to]?.x ?? 0) ? [e.from, e.to] : [e.to, e.from];
      const hot = e.kind === "provider" && (writing.has(e.from) || writing.has(e.to));
      return { id: `${e.from}>${e.to}`, source, target, className: hot ? `${e.kind} writing` : e.kind };
    });
    return { nodes, edges };
  }, [range, health, connected, selected, drift, writing, onSelect, alerts]);
  if (!range) {
    return (
      <>
        <Notice state={state} />
        <div className="empty">
          <p className="sub">No range is loaded.</p>
          {onOpen && <RangePick shown={false} onOpen={onOpen} />}
        </div>
      </>
    );
  }
  return (
    <ReactFlow
      nodes={nodes}
      edges={edges}
      nodeTypes={nodeTypes}
      colorMode={theme}
      proOptions={{ hideAttribution: true }}
      nodesDraggable={false}
      nodesConnectable={false}
      nodesFocusable={false}
      onNodesChange={(ch) => ch.forEach((c) => c.type === "dimensions" && c.dimensions && size.current.set(c.id, c.dimensions))}
      onNodeClick={(_, n) => onSelect(n.id)}
      fitView
      fitViewOptions={FIT}
      // a range of 200 hosts has to fit
      minZoom={0.1}
      aria-label="Range network"
    >
      <Refit />
      <Controls position="bottom-right" showInteractive={false} fitViewOptions={FIT} />
      <Panel position="top-left">
        <button className="btn" onClick={() => onConnect(!connected)}>
          {connected ? "Disconnect" : "Connect"}
        </button>{" "}
        {onOpen && <RangePick shown onOpen={onOpen} />}
      </Panel>
      {range.hidden > 0 && (
        <Panel position="bottom-left" style={{ pointerEvents: "none" }}>
          <p className="sub">
            {plural(range.hidden, "other host")} in the topology {range.hidden === 1 ? "is" : "are"} not shown
          </p>
        </Panel>
      )}
      {(state.stale || state.error) && (
        <Panel position="bottom-center">
          <Notice state={state} />
        </Panel>
      )}
      {arm?.armed && (
        <Panel position="top-center">
          <RangeArmBar armed={arm.armed} onDisarm={arm.disarm} onExpire={arm.disarm} />
        </Panel>
      )}
    </ReactFlow>
  );
}
