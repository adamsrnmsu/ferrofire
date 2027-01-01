import { useEffect, useState } from "react";
import { healthLabel, roleName } from "./HostNode";
import { ApiError, errText } from "./api";
import { RangeArmDialog } from "./RangeArmDialog";
import { RangeFrame } from "./RangeFrame";
import { RangePoints } from "./RangePoints";
import { SyncTab } from "./RangeSync";
import { TestTab, type Run } from "./RangeTest";
import { rangeApi, type AuditLine, type RNode } from "./rangeApi";
import { decoyAlerts, type ArmCtl, type RangeState, type SyncState } from "./rangeStore";
import { say } from "./store";
import { DecoyAlerts } from "./WriteFeed";

interface NodeProps { n: RNode; state: RangeState; arm: ArmCtl | undefined; onConnect?(on: boolean): void; onSelect?(host: string): void }

/** What happened on a decoy, and what Studio cannot see there. */
function Decoy({ n, state }: { n: RNode; state: RangeState }) {
  const mine = decoyAlerts(state).filter((a) => a.host === n.host);
  return (
    <section aria-label="Decoy">
      <h3>Decoy</h3>
      {mine.length > 0 ? <DecoyAlerts alerts={mine} /> : <p>{n.endpoints.control ? "Nobody contacted this decoy yet." : "Studio cannot say who contacts this decoy: it has no control port. Start its field device with --control."}</p>}
      <p className="sub">
        No host has a reason to talk to a decoy, so each contact is an alert. Studio reads them on its control port: each Modbus, DNP3 and IEC 104 connection, and each write. It does not see a
        ping, an ARP scan, or a try on a closed port. The hosts that the range links to it, and Studio itself, do not count.
      </p>
    </section>
  );
}

function NodeTab({ n, state, arm, onConnect, onSelect }: NodeProps) {
  const e = n.endpoints;
  const ends: [string, string | null][] = [["Provider", e.rep], ["Datagram", e.publish], ...e.protocols.map(([p, a]) => [p, a] as [string, string | null]), ["Control", e.control]];
  const issues = state.range!.issues.filter((i) => i.host === n.host);
  return (
    <>
      <h2>{n.host}</h2>
      <div className="sub">
        {roleName(n.role)} · {n.os || "no os"}
      </div>
      <p className="sub">
        Health: {healthLabel(state.health[n.host] ?? "unreachable", state.connected)}
        {state.detail[n.host] ? ` (${state.detail[n.host]})` : ""}
      </p>
      {issues.map((i, k) => (
        <p key={k} className="sub">
          {i.severity}: {i.msg}
        </p>
      ))}
      {n.decoy && <Decoy n={n} state={state} />}
      <RangePoints key={n.host} n={n} state={state} arm={arm} onConnect={onConnect} onSelect={onSelect} />
      <h3>Interfaces</h3>
      <table aria-label="Interfaces">
        <thead>
          <tr>
            <th scope="col">Name</th>
            <th scope="col">VLAN</th>
            <th scope="col">Address</th>
          </tr>
        </thead>
        <tbody>
          {n.ifaces.map((i) => (
            <tr key={i.name}>
              <td>{i.name}</td>
              <td>{i.vlan}</td>
              <td>{i.address}</td>
            </tr>
          ))}
        </tbody>
      </table>
      <h3>Endpoints</h3>
      <table aria-label="Endpoints">
        <thead>
          <tr>
            <th scope="col">Use</th>
            <th scope="col">Address</th>
          </tr>
        </thead>
        <tbody>
          {ends.filter(([, a]) => a).map(([u, a]) => (
            <tr key={u + a}>
              <td>{u}</td>
              <td>{a}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </>
  );
}

/** Arm the writes of Studio, test the path on one output of this host, and read the audit file. */
function ArmTab({ n, state, arm, onNode }: { n: RNode; state: RangeState; arm: ArmCtl | undefined; onNode(): void }) {
  const [asking, setAsking] = useState(false);
  const [lines, setLines] = useState<AuditLine[]>([]);
  const [tag, setTag] = useState("");
  const [out, setOut] = useState<string>();
  const [round, setRound] = useState(0);
  useEffect(() => {
    let live = true;
    rangeApi.audit().then((r) => live && setLines(r.lines), () => {});
    return () => void (live = false);
  }, [round, arm?.armed]);
  const outputs = Object.keys(state.range!.writable[n.host] ?? {});
  const pick = tag || outputs[0] || "";
  const inScope = !!arm?.armed?.hosts.includes(n.host);
  const test = () => {
    setOut(undefined);
    rangeApi.testWrite(n.host, pick).then(
      (r) => setOut(r.ok ? `The path works: the provider took the write. The tag still reads ${r.after}, so this does not prove that the process applied it.` : `Mismatch: read ${r.before}, then ${r.after}`),
      (e: unknown) => {
        // the server ran out of time before the bar did
        if (e instanceof ApiError && e.status === 403) arm?.lost();
        setOut(say(e));
      },
    ).finally(() => setRound((r) => r + 1));
  };
  return (
    <>
      <h2>Arm</h2>
      <p className="sub">
        Armed, Studio can send a value to a tag (Node tab) and test the path (below). On a host with a push path it can also push the config
        file and undo that push (Sync tab). Nothing else.
      </p>
      {arm?.armed ? (
        <button className="btn red" onClick={arm.disarm}>
          Disarm
        </button>
      ) : (
        <button className="btn" disabled={!arm || !state.connected} onClick={() => setAsking(true)}>
          Arm range writes
        </button>
      )}
      {!state.connected && <p className="sub">Connect first.</p>}
      <h3>Test the path without changing anything</h3>
      {outputs.length > 0 ? (
        <>
          <p className="sub">
            Studio reads a tag and sends the same value back, so the process does not change. It shows that a write from Studio reaches the
            provider.
          </p>
          <select className="sel" aria-label="Tag to test" value={pick} onChange={(e) => setTag(e.target.value)}>
            {outputs.map((o) => (
              <option key={o}>{o}</option>
            ))}
          </select>{" "}
          <button className="btn" disabled={!inScope} onClick={test}>
            Test the path
          </button>
          {!inScope && <p className="sub">Arm this host first.</p>}
          <p className="sub">
            To change a value, use the Node tab.{" "}
            <button className="btn" onClick={onNode}>
              Send a value
            </button>
          </p>
        </>
      ) : (
        <p className="sub">
          Studio sends no value to this host, so there is no path to test.
          {n.role === "opc-gateway" && " An OPC UA gateway takes writes on its OPC UA port (ferrofire opc write)."}
        </p>
      )}
      <p className="sub" role="status">
        {out}
      </p>
      <h3>Audit</h3>
      <ul aria-label="Audit lines" className="mono">
        {lines.map((l, i) => (
          <li key={i}>{l.line}</li>
        ))}
      </ul>
      {asking && arm && state.range && (
        <RangeArmDialog
          // another range is another dialog: its hosts and its check start again
          key={state.range.id}
          range={state.range.name}
          hosts={state.range.nodes.map((x) => x.host)}
          initial={[n.host]}
          push={state.range.push_hosts}
          onCancel={() => setAsking(false)}
          onArm={async (m, h, ack) => {
            await arm.arm(m, h, ack, state.range!.id);
            setAsking(false);
          }}
        />
      )}
    </>
  );
}

const TABS = ["Node", "Sync", "Test", "Arm"] as const;
type Tab = (typeof TABS)[number];

/** Arrow keys, Home and End select and focus another tab (wrapping), as a tablist should. */
function moveTab(e: React.KeyboardEvent<HTMLElement>, tab: Tab, set: (t: Tab) => void) {
  const at = TABS.indexOf(tab);
  const to = { ArrowRight: (at + 1) % TABS.length, ArrowLeft: (at + TABS.length - 1) % TABS.length, Home: 0, End: TABS.length - 1 }[e.key];
  if (to === undefined) return;
  e.preventDefault();
  set(TABS[to]!);
  (e.currentTarget.children[to] as HTMLElement).focus();
}

interface Props {
  state: RangeState;
  host: string | undefined;
  sync?: SyncState;
  arm?: ArmCtl;
  onConnect?(on: boolean): void;
  onSelect?(host: string): void;
  /** a new number shows the tags of the host, with the focus on the first control there */
  send?: number;
}

export function RangePanel({ state, host, sync = {}, arm, onConnect, onSelect, send = 0 }: Props) {
  const [tab, setTab] = useState<Tab>("Node");
  const [runs, setRuns] = useState<Record<string, Run>>({});
  // the host whose IEC 104 box is ticked: the choice never carries over to another host
  const [iecHost, setIecHost] = useState<string>();
  useEffect(() => {
    if (!send) return;
    setTab("Node");
    // after the tab, the host and a collapsed panel are drawn
    const t = requestAnimationFrame(() => document.querySelector<HTMLElement>("#rpanel .sends :is(button, select, input):not(:disabled)")?.focus());
    return () => cancelAnimationFrame(t);
  }, [send]);
  const n = state.range?.nodes.find((x) => x.host === host);
  if (!n) {
    return (
      <RangeFrame>
        <p className="sub">Select a host in the network to see its details.</p>
      </RangeFrame>
    );
  }
  const run = () => {
    const h = n.host;
    setRuns((r) => ({ ...r, [h]: "running" }));
    rangeApi.test(h, true, iecHost === h).then(
      (result) => setRuns((r) => ({ ...r, [h]: { result } })),
      (e: unknown) => setRuns((r) => ({ ...r, [h]: { error: errText(e) } })),
    );
  };
  return (
    <RangeFrame show={send}>
      <div role="tablist" aria-label="Range panel tabs" className="tabs" onKeyDown={(e) => moveTab(e, tab, setTab)}>
        {TABS.map((t) => (
          <button key={t} id={`rtab-${t}`} role="tab" className="btn" aria-selected={tab === t} aria-controls="rpanel" tabIndex={tab === t ? 0 : -1} onClick={() => setTab(t)}>
            {t}
          </button>
        ))}
      </div>
      <div role="tabpanel" id="rpanel" aria-labelledby={`rtab-${tab}`} aria-label={tab}>
        {tab === "Node" ? <NodeTab n={n} state={state} arm={arm} onConnect={onConnect} onSelect={onSelect} /> : tab === "Sync" ? <SyncTab key={n.host} host={n.host} sync={sync} file={n.config?.path} connected={state.connected} arm={arm} blind={!n.endpoints.control} /> : tab === "Arm" ? <ArmTab key={n.host} n={n} state={state} arm={arm} onNode={() => setTab("Node")} /> : <TestTab host={n.host} connected={state.connected} runs={runs} run={run} onSync={() => setTab("Sync")} iec={n.endpoints.protocols.some(([p]) => p === "iec104" || p === "iec60870-5-104") ? { on: iecHost === n.host, set: (on) => setIecHost(on ? n.host : undefined) } : undefined} />}
      </div>
    </RangeFrame>
  );
}
