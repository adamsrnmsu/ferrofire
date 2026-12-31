import { useEffect, useState } from "react";
import { healthLabel, roleName } from "./HostNode";
import { ApiError, errText } from "./api";
import { RangeArmDialog } from "./RangeArmDialog";
import { RangeFrame } from "./RangeFrame";
import { SyncTab } from "./RangeSync";
import { TestTab, type Run } from "./RangeTest";
import { rangeApi, type AuditLine, type RNode } from "./rangeApi";
import type { ArmCtl, RangeState, SyncState } from "./rangeStore";
import { say } from "./store";

const fmt = (v: number | undefined) => (v === undefined ? "–" : String(+v.toFixed(4)));

function Points({ n, values }: { n: RNode; values: Record<string, number> }) {
  const c = n.config;
  if (!c) return <p className="sub">This host has no {n.role === "opc-gateway" ? "opc_gateway.json" : "config.xml"}, so it has no points.</p>;
  const rows = [...c.tags.map((t) => [t, "input"] as const), ...c.outputs.map((t) => [t, "output"] as const)];
  // the hub keys gateway values `<host>:<tag>`, so a gateway tag never meets a provider tag of the same name
  const key = (t: string) => (n.role === "opc-gateway" ? `${n.host}:${t}` : t);
  return (
    <table aria-label="Points">
      <thead>
        <tr>
          <th scope="col">Tag</th>
          <th scope="col">Kind</th>
          <th scope="col">Value</th>
        </tr>
      </thead>
      <tbody>
        {rows.map(([t, k]) => (
          <tr key={k + t}>
            <td>{t}</td>
            <td>{k}</td>
            <td>{fmt(values[key(t)])}</td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}

function NodeTab({ n, state }: { n: RNode; state: RangeState }) {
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
      <h3>Points</h3>
      <Points n={n} values={state.values} />
    </>
  );
}

/** Arm the same-value test, run it on one output of this host, and read the audit file. */
function ArmTab({ n, state, arm }: { n: RNode; state: RangeState; arm: ArmCtl | undefined }) {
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
  // a gateway has no provider to test against: it takes writes on its OPC UA port
  const gateway = n.role === "opc-gateway";
  const outputs = gateway ? [] : (n.config?.outputs ?? []);
  const pick = tag || outputs[0] || "";
  const inScope = !!arm?.armed?.hosts.includes(n.host);
  const test = () => {
    setOut(undefined);
    rangeApi.testWrite(n.host, pick).then(
      (r) => setOut(r.ok ? `Provider acked (queued), not proven applied. Value read back: ${r.after}` : `Mismatch: read ${r.before}, then ${r.after}`),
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
        Armed, Studio can send a tag the value it has now. On a host with a push path it can also push the config file and undo that push (Sync
        tab). Nothing else.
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
      <h3>Same-value test</h3>
      <select className="sel" aria-label="Tag to test" value={pick} onChange={(e) => setTag(e.target.value)}>
        {outputs.map((o) => (
          <option key={o}>{o}</option>
        ))}
      </select>{" "}
      <button className="btn" disabled={!inScope || !pick} onClick={test}>
        Same-value test
      </button>
      {gateway && <p className="sub">An OPC UA gateway takes writes on its OPC UA port (ferrofire opc write), so it has no same-value test.</p>}
      {!inScope && <p className="sub">Arm this host first.</p>}
      {out && <p className="sub">{out}</p>}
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

export function RangePanel({ state, host, sync = {}, arm }: { state: RangeState; host: string | undefined; sync?: SyncState; arm?: ArmCtl }) {
  const [tab, setTab] = useState<Tab>("Node");
  const [runs, setRuns] = useState<Record<string, Run>>({});
  // the host whose IEC 104 box is ticked: the choice never carries over to another host
  const [iecHost, setIecHost] = useState<string>();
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
    <RangeFrame>
      <div role="tablist" aria-label="Range panel tabs" className="tabs" onKeyDown={(e) => moveTab(e, tab, setTab)}>
        {TABS.map((t) => (
          <button key={t} id={`rtab-${t}`} role="tab" className="btn" aria-selected={tab === t} aria-controls="rpanel" tabIndex={tab === t ? 0 : -1} onClick={() => setTab(t)}>
            {t}
          </button>
        ))}
      </div>
      <div role="tabpanel" id="rpanel" aria-labelledby={`rtab-${tab}`} aria-label={tab}>
        {tab === "Node" ? <NodeTab n={n} state={state} /> : tab === "Sync" ? <SyncTab key={n.host} host={n.host} sync={sync} file={n.config?.path} connected={state.connected} arm={arm} blind={!n.endpoints.control} /> : tab === "Arm" ? <ArmTab key={n.host} n={n} state={state} arm={arm} /> : <TestTab host={n.host} connected={state.connected} runs={runs} run={run} onSync={() => setTab("Sync")} iec={n.endpoints.protocols.some(([p]) => p === "iec104" || p === "iec60870-5-104") ? { on: iecHost === n.host, set: (on) => setIecHost(on ? n.host : undefined) } : undefined} />}
      </div>
    </RangeFrame>
  );
}
