import { Handle, Position, type NodeProps } from "@xyflow/react";
import type { Health } from "./rangeApi";

export interface HostData extends Record<string, unknown> {
  host: string;
  role: string;
  ip: string;
  health: Health;
  /** the health in words: colour is never the only sign */
  label: string;
  /** how many sync items name this host */
  drift: number;
  /** a write was seen on this host in the last 5 s */
  writing?: boolean;
  /** a decoy: nobody has a reason to talk to it */
  decoy?: boolean;
  /** who contacted the decoy, in words */
  alert?: string;
  /** the host name is a real button, so the keyboard selects it */
  onSelect?(host: string): void;
}

/** The words for a role: the id of the gateway says less than its name. */
export function roleName(role: string): string {
  return role === "opc-gateway" ? "OPC UA gateway" : role;
}

/** Before Connect nothing was asked, so "not connected". After it, a host that never answered is unreachable from Studio. */
export function healthLabel(h: Health, connected: boolean): string {
  if (h === "not_polled") return "not polled";
  if (h === "unreachable") return connected ? "unreachable from Studio" : "not connected";
  return h;
}

export function HostNode({ data, selected }: NodeProps & { data: HostData }) {
  return (
    <div className={`hnode${selected ? " picked" : ""}${data.writing ? " pulse" : ""}${data.alert ? " alarm" : ""}`} data-role={data.role} title={`${data.host} · ${roleName(data.role)}`}>
      <Handle type="target" position={Position.Left} />
      <div className="hhead">
        <button type="button" className="id hbtn" aria-pressed={!!selected} onClick={() => data.onSelect?.(data.host)}>
          {data.host}
        </button>
        <span className="rolepill">{roleName(data.role)}</span>
        {data.decoy && <span className="rolepill">decoy</span>}
      </div>
      <div className="ty">{data.ip || "no address"}</div>
      <div className="hhealth">
        <span className={`dot ${data.health}`} aria-hidden="true" />
        <span className="hlabel">{data.label}</span>
        {data.writing && <span className="writing">writing</span>}
        {data.drift > 0 && <span className="drift">{data.drift} drift</span>}
      </div>
      {data.alert && (
        <div className="halert">
          <span aria-hidden="true">⚠</span> {data.alert}
        </div>
      )}
      <Handle type="source" position={Position.Right} />
    </div>
  );
}
