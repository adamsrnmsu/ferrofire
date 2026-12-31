import { api, ApiError } from "./api";

/** Health as Studio reports it. `unreachable` means never answered, so the UI says "unreachable from Studio". `not_polled`: Studio has no control endpoint to ask. */
export type Health = "ok" | "slow" | "down" | "unreachable" | "not_polled";
export interface RIssue { severity: "error" | "warn" | "info"; host: string | null; msg: string }
export interface RIface { name: string; vlan: string; address: string }
export interface REndpoints { rep: string | null; publish: string | null; protocols: [string, string][]; control: string | null }
export interface RNodeConfig {
  path: string;
  tags: string[];
  outputs: string[];
  input_endpoint: string | null;
  output_endpoint: string | null;
  comms: [string, string][];
  /** it has logic of its own, which can set its outputs back */
  control_logic: boolean;
}
export interface RNode {
  host: string;
  role: string;
  os: string;
  ifaces: RIface[];
  provider: string | null;
  endpoints: REndpoints;
  config: RNodeConfig | null;
  /** nobody has a reason to talk to this host: each contact is an alert */
  decoy: boolean;
}
/** What a tag takes. A limit that nobody gives is null; `from`: the `model` of the provider, the points of the `device`, or empty. */
export interface Takes { yes_no: boolean; min: number | null; max: number | null; from: "model" | "device" | "" }
export interface REdge { from: string; to: string; kind: "provider" | "connected" }
/** `GET /api/range`: the graph, its issues, and the health of each host. */
export interface Range {
  /** new each time Studio loads a range: arming names it */
  id: number;
  name: string;
  nodes: RNode[];
  edges: REdge[];
  issues: RIssue[];
  reach: { control: Record<string, string>; reach: Record<string, string> };
  health: Record<string, Health>;
  connected: boolean;
  /** hosts of the topology that are not providers or field devices, and so not in `nodes` */
  hidden: number;
  /** hosts `range.yaml` names a push path for */
  push_hosts: string[];
  /** by host: the provider tags that take a value from Studio */
  writable: Record<string, Record<string, Takes>>;
  /** where a write to a tag of a gateway ends: the provider tag `to`, written by `host` */
  routes: { gateway: string; tag: string; host: string; to: string }[];
}
/** `GET /api/range/found`: the ranges Studio can open. `in` is the folder it looked in. */
export interface FoundRanges { ranges: { dir: string; name: string; hosts: number; open: boolean }[]; in: string }
/** One item of the sync diff. */
export interface SyncItem { kind: string; severity: "error" | "warn" | "info"; host: string; tag: string; expected: string; actual: string }
/** Whether a field device runs the config file Studio has for it; `why` says why it is `unknown`. */
export interface RunningConfig {
  state: "same" | "different" | "unknown";
  why: string | null;
  file_sha256: string | null;
  device_sha256: string | null;
  /** where a push writes; null when `range.yaml` names no path. `why` says why a push cannot work */
  push: { path: string; why: string | null } | null;
  /** a push of this Studio run can be undone */
  undo: boolean;
}
export interface SyncReport {
  /** false when Studio is not connected: only the endpoint drift is known */
  live: boolean;
  provider_error: string | null;
  error: boolean;
  issues: RIssue[];
  groups: Record<"error" | "warn" | "info", SyncItem[]>;
  /** one entry for each field device with a config */
  configs: Record<string, RunningConfig>;
}
export interface TestItem { tag: string; error: string }
export interface TestHop { endpoint: string; status: "ok" | "refused" | "timeout" | "unreachable"; ms: number; error: string }
/** One step of the read-only ladder. `kind` is why it failed (a key of the help texts); a step that did not run says why in `summary`. */
export interface TestStep {
  step: "reach" | "query" | "read_all" | "control" | "poll";
  status: "pass" | "fail" | "not_run";
  title: string;
  endpoint: string | null;
  ms: number;
  summary: string;
  kind: string | null;
  items: TestItem[];
  endpoints: TestHop[];
  ok: boolean;
  detail: string;
}
export interface TestResult { host: string; ok: boolean; steps: TestStep[] }
/** Where a write came from. `studio`: Studio sent it to the provider, and no ledger has it. */
export type Source = "studio" | "hmi" | "control" | "unknown" | "changed" | "no_source";
/** An event of the `range` SSE stream. `n` numbers the logged ones (0 for a resync after a lag). */
export type RangeEvent =
  | { kind: "status"; host: string; state: Health; detail: string }
  /** `count` writes left the ledger of `host` before Studio read them */
  | { kind: "missed"; host: string; count: number }
  | { kind: "values"; values: Record<string, number> }
  | { kind: "write"; seq: number; t_ms: number; host: string; by: string; via: string; tag: string; /** the name that the provider has for `tag`, when it is another one */ point?: string; value: unknown; state: string; source: Source; reason?: string; /** a command that repeats the value the tag held: the `seq` of the first one of the run, and how many */ first?: number; count?: number }
  | { kind: "moved"; write_seq: number; host: string; tag: string; before: number; after: number; dt_ms: number; rel: number; by_time?: boolean }
  /** `from` has no business with the decoy `host`, and contacted it `count` times by the protocol `via` */
  | { kind: "contact"; host: string; from: string; via: string; first_ms: number; t_ms: number; count: number }
  | { kind: "resync" }
  /** not from the server: the browser lost the stream, and the view is stale until the next resync */
  | { kind: "lost" };
export type Stamped = RangeEvent & { n: number };
export interface AuditLine { t_ms: number; line: string }
/** The answer to a write that the provider took. */
export interface Written { host: string; tag: string; ok: boolean; before: string; after: string; /** the provider acked the write; the server does not prove it was applied */ proves: "ack"; sent: string; /** what the tag did, in words */ said: string }
/** The server's last 120 s: each tag's changes as [unix ms, value], and the server clock. */
export interface History { series: Record<string, [number, number][]>; now_ms: number }
export interface Replay { events: Stamped[]; values: Record<string, number>; last: number }

const enc = encodeURIComponent;

export const rangeApi = {
  /** null when Studio has no range (404) */
  get: (): Promise<Range | null> =>
    api<Range>("GET", "/api/range").catch((e: unknown) => {
      if (e instanceof ApiError && e.status === 404) return null;
      throw e;
    }),
  found: () => api<FoundRanges>("GET", "/api/range/found"),
  /** show the range in `dir` (one that `found` lists); it is not connected yet */
  open: (dir: string) => api<Range>("POST", "/api/range/open", { dir }),
  connect: () => api<{ connected: boolean }>("POST", "/api/range/connect"),
  disconnect: () => api<{ connected: boolean }>("POST", "/api/range/disconnect"),
  events: (since: number) => api<Replay>("GET", `/api/range/events?since=${since}`),
  history: () => api<History>("GET", "/api/range/history"),
  sync: () => api<SyncReport>("GET", "/api/range/sync"),
  arm: (minutes: number, ack: string, hosts: string[], range_id: number) => api<{ armed: boolean; hosts: string[]; until_ms: number }>("POST", "/api/range/arm", { minutes, ack, hosts, range_id }),
  /** the arm record and the server clock; `expires_ms` and `now_ms` are on that clock */
  armStatus: () => api<{ armed: boolean; hosts: string[]; expires_ms: number; now_ms: number }>("GET", "/api/range/arm"),
  disarm: () => api<{ armed: boolean }>("DELETE", "/api/range/arm"),
  audit: () => api<{ lines: AuditLine[] }>("GET", "/api/range/audit"),
  /** write the host's config file to its push path; `sha256` is the file the person saw */
  push: (host: string, sha256: string) => api<{ host: string; sha256: string }>("POST", `/api/range/${enc(host)}/push`, { sha256 }),
  undoPush: (host: string) => api<{ host: string; sha256: string }>("POST", `/api/range/${enc(host)}/push/undo`, {}),
  /** send a value for `tag` to the provider of `host`; 1 and 0 for yes and no */
  send: (host: string, tag: string, value: number) => api<Written>("POST", `/api/range/${enc(host)}/write`, { tag, value }),
  testWrite: (host: string, tag: string) => api<Written>("POST", `/api/range/${enc(host)}/test/write`, { tag }),
  /** `poll` also reads each DNP3 and BACnet port as a master (`iec104`: IEC 104 ports too): a person's click only */
  test: (host: string, poll = false, iec104 = false) => api<TestResult>("POST", `/api/range/${enc(host)}/test${poll ? `?poll=true${iec104 ? "&iec104=true" : ""}` : ""}`),
};
