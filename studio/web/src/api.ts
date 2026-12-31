// The JSON API as the server sends it (docs/studio.md). The editor holds no block semantics: everything it shows
// about types, ports, tags and issues comes from these replies.

export type Param = number | string | number[];
export interface Block { id: string; type: string; params?: Record<string, Param>; at?: [number, number]; disabled?: boolean; /** the subsystem it is in */ in?: string }
/** A box that groups blocks on the canvas. */
export interface Subsystem { id: string; title?: string; in?: string; at?: [number, number] }
export interface Wire { from: string; to: string }
export interface Diagram {
  version: number;
  dt: number;
  substeps?: number;
  /** seconds on the model's own clock per second of the run, for a model built to run faster than the real plant */
  time_scale?: number;
  params?: Record<string, number>;
  subsystems?: Subsystem[];
  blocks: Block[];
  wires: Wire[];
  publish?: string[];
  programs?: Record<string, Program>;
  devices?: Device[];
}
/** An RTU or FEP Studio writes a config.xml for (docs/studio.md, Devices). `at` is the stored point number. */
export interface DevicePoint { tag: string; at?: number; min?: number; max?: number }
export interface Device {
  name: string;
  kind: "rtu" | "fep";
  protocol: string;
  listen?: string;
  address?: number;
  host?: string;
  server?: string;
  publish?: string;
  polls?: string[];
  points?: DevicePoint[];
}
/** A ladder program as the server sends it (docs/ladder.md): variables and rungs, each rung a list of series elements.
 *  A Structured Text program has `st` and no rungs; the server derives its `vars`. */
export interface LadderVar { name: string; address?: string; type: "BOOL" | "INT" | "REAL" | "TIME"; init?: number; desc?: string }
export type Operand = number | string;
export type Node =
  | { contact: string; nc?: boolean; edge?: "p" | "n" }
  | { coil: string; mode?: "normal" | "set" | "reset" }
  | { timer: "TON" | "TOF" | "TP"; instance: string; preset_ms: number | string; desc?: string }
  | { counter: "CTU" | "CTD"; instance: string; preset: Operand; reset?: string; desc?: string }
  | { compare: string; a: Operand; b: Operand }
  | { move: Operand; to: string }
  | { math: "ADD" | "SUB" | "MUL" | "DIV"; a: Operand; b: Operand; to: string }
  | { parallel: Node[][] };
export interface Program { vars: LadderVar[]; rungs: Node[][]; st?: string }
export interface PortInfo { name: string; dir: "In" | "Out" | "Terminal"; kind: "Signal" | "Electrical" | "Fluid"; optional: boolean }
export type Ports = Record<string, PortInfo[]>;
export interface Issue { block: string | null; port: string | null; message: string; severity?: string; /** where the block is, when it is in a subsystem: `Pump house › pump` */ path?: string }
export interface ParamSpec { name: string; required: boolean; kind: "Num" | "Const" | "Text" | "Expr" | "List" | "Points" | "Channels"; /** the title of the group it is shown in */ section?: string; label?: string; unit?: string; /** what an empty field means */ empty?: string; /** the only words it takes */ choices?: string[]; /** what it changes, in plain words */ help?: string }
export interface BlockType { name: string; group: string; doc: string; /** what it is, in plain words */ about?: string; /** what it may be wired to */ connects?: string; ports: PortInfo[]; params: ParamSpec[]; /** a drawing hint: `bar` for a bus */ shape?: "bar" }
export type Layout = "one_line" | "layered" | "flow" | "geographic" | "subsystem" | "force";
export interface ArrangeReq { layout: Layout; ids?: string[]; /** the subsystem to arrange the inside of */ in?: string; direction?: "lr" | "tb"; coords?: Record<string, [number, number]> }
/** A block an arrange moved; `from` is null when it had no stored position. */
export interface Moved { id: string; from: [number, number] | null; to: [number, number] }
/** One edit operation (docs/studio.md, "Edit operations"). */
export type Op =
  | { op: "add_block"; id: string; type: string; params?: Record<string, Param>; at?: [number, number]; in?: string }
  | { op: "make_subsystem"; id: string; title?: string; ids: string[]; in?: string; at?: [number, number] }
  | { op: "dissolve_subsystem"; id: string }
  | { op: "rename_subsystem"; id: string; title: string }
  | { op: "remove_block"; id: string }
  | { op: "set_disabled"; id: string; disabled: boolean }
  | { op: "rename_block"; id: string; to: string }
  | { op: "set_params"; id: string; params: Record<string, Param | null> }
  | { op: "move"; id: string; at: [number, number] }
  | { op: "connect"; from: string; to: string }
  | { op: "disconnect"; from: string; to: string }
  | { op: "set_program"; name: string; program: Program }
  | { op: "set_devices"; devices: Device[] }
  | { op: "import_tc6"; xml: string; into?: string }
  | ({ op: "arrange" } & ArrangeReq);
export interface TagInfo { tag: string; kind: "analog" | "binary"; writable: boolean; min: number | null; max: number | null; refused: string | null; modes?: string[] | null }
export interface Trace { t: number[]; series: Record<string, number[]>; refused: string[] }
/** A workspace file: a diagram, or a run-only (version 1) model with no canvas. */
export type Kind = "diagram" | "model";
export interface Summary { name: string; rev: number; blocks: number; kind: Kind }
export type Category = "power" | "water" | "industrial";
/** One starter template as `GET /api/templates` sends it. */
export interface TemplateInfo {
  name: string;
  title: string;
  category: Category;
  form: "diagram" | "model";
  description: string;
  source: { citation: string; url: string; licence: string };
  try_first: string[];
  needs_data: boolean;
}
/** The reply of `POST /api/templates/{t}/new`. */
export interface Created { rev: number; kind: Kind; notice: string | null }
/** A diagram change as `/api/events` sends it (`change`, `deleted` and `error`). */
export interface WsEvent {
  name: string;
  rev: number;
  kind: "changed" | "deleted" | "error";
  form: Kind;
  diagram: Diagram | null;
  ports: Ports | null;
  error: string | null;
  /** A run-only model's text and dt. */
  text: string | null;
  dt: number | null;
}
export interface RunEvent {
  name: string;
  rev: number;
  t: number;
  step_ms: number;
  overruns: number;
  values: Record<string, number>;
  ports: Record<string, number>;
  /** whether the run drives hardware: `armed` writes outputs, `disarming` waits for a device that is down, `disarmed` holds their safe values */
  hardware: "off" | "armed" | "disarming" | "disarmed";
  /** per plc block: variables, timer/counter members and `P.pw.<path>` power (docs/ladder.md); absent without a plc */
  ladder?: Record<string, number>;
  /** for some seconds after a write: the tags it changed, their blocks, and the blocks downstream that changed since */
  ripple?: Ripple;
  clock?: Clock;
  stopped: string | null;
}
/** How fast a run goes: `speed` as asked for (1 is real time), `reached` as measured. `from` is the oldest moment kept; `no_back` and `locked` say why the run cannot go back, or has to stay at real time. */
export interface Clock { speed: number; reached: number; paused: boolean; from: number | null; no_back: string | null; locked: string | null }
export interface Ripple { tags: string[]; cause: string[]; effect: string[] }
/** The recent values of a run (`GET /api/diagrams/{name}/run/history`): one row per time, one value per tag. */
export interface RunHistory { tags: string[]; t: number[]; rows: (number | null)[][] }
/** One hardware block as the read-only check found it (`POST /api/diagrams/{name}/hardware/check`). */
export interface HwDevice {
  block: string;
  endpoint: string;
  ok: boolean;
  /** said in place of `answered` when the check asked the device nothing (a SEL AMS) */
  note?: string;
  error?: string;
  outputs: { port: string; safe: number }[];
  watchdog: boolean;
  inputs: { port: string; value: number }[];
}
export interface HwCheck { devices: HwDevice[] }

export class ApiError extends Error {
  constructor(
    public status: number,
    public error: string,
    public current?: number,
    /** the parsed reply, for the parts of it beyond `error` (a 422 carries `issues`) */
    public body?: unknown,
  ) {
    super(error);
  }
}

/** The message of a thrown value (an ApiError carries the server's `error` text as its message). */
export const errText = (e: unknown) => (e instanceof Error ? e.message : String(e));

const KEY = "ff-token";

/** The token: `?token=` is read once, kept in sessionStorage and removed from the address bar. */
export function token(): string | null {
  const url = new URL(window.location.href);
  const q = url.searchParams.get("token");
  if (q !== null) {
    sessionStorage.setItem(KEY, q);
    url.searchParams.delete("token");
    window.history.replaceState(null, "", url.pathname + url.search + url.hash);
  }
  return sessionStorage.getItem(KEY);
}

/** What the link asks to show, read once and removed from the address bar: a reload shows what was open last, not this. After a `#`, so that a
 *  link can change what an open page shows and not load it again, or after a `?`. */
export function linked(): { diagram?: string; range: boolean } {
  const url = new URL(window.location.href);
  const hash = new URLSearchParams(url.hash.slice(1));
  const take = (k: string) => {
    const v = url.searchParams.get(k) ?? hash.get(k) ?? undefined;
    url.searchParams.delete(k);
    if (hash.has(k)) url.hash = "";
    return v;
  };
  const out = { diagram: take("diagram"), range: take("range") !== undefined };
  window.history.replaceState(null, "", url.pathname + url.search + url.hash);
  return out;
}

const authHeaders = (): Record<string, string> => {
  const t = token();
  return t === null ? {} : { Authorization: `Bearer ${t}` };
};

export async function api<T>(method: string, path: string, body?: unknown): Promise<T> {
  const headers = authHeaders();
  // the server wants JSON on every write, even one without a body
  if (method !== "GET") headers["Content-Type"] = "application/json";
  const r = await fetch(path, { method, headers, body: body === undefined ? undefined : JSON.stringify(body) });
  const text = await r.text();
  let data: unknown = null;
  try {
    data = text === "" ? null : JSON.parse(text);
  } catch {
    data = null;
  }
  if (!r.ok) {
    const e = (data ?? {}) as { error?: string; current?: number };
    throw new ApiError(r.status, e.error ?? r.statusText ?? `HTTP ${r.status}`, e.current, data);
  }
  return data as T;
}

/** EventSource cannot set headers, so the token goes in the query. */
export function eventsUrl(): string {
  const t = token();
  return t === null ? "/api/events" : `/api/events?token=${encodeURIComponent(t)}`;
}

/** Fetch a file with the token (a plain link cannot send the header) and save it under `filename`. */
export async function download(url: string, filename: string): Promise<void> {
  const r = await fetch(url, { headers: authHeaders() });
  if (!r.ok) throw new ApiError(r.status, r.statusText || `HTTP ${r.status}`);
  saveBlob(await r.blob(), filename);
}

/** Save `text` under `filename`. */
export const saveText = (text: string, filename: string, type: string) => saveBlob(new Blob([text], { type }), filename);

function saveBlob(blob: Blob, filename: string): void {
  const href = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = href;
  a.download = filename;
  a.click();
  URL.revokeObjectURL(href);
}

/** One check result of a lesson step (`POST /api/lessons/{n}/steps/{i}/check`). */
export interface CheckResult { id: string; text: string; ok: boolean; blocks: string[]; detail: string; unverified: boolean }
export interface LessonSummary { name: string; title: string; goal: string; steps: number; kind: "build" | "run_only"; unverified: boolean }
export interface LessonSource { cite: string; locator: string; licence?: string | null; unverified: boolean }
export interface LessonStep {
  title: string;
  say: string;
  kind: "build" | "observe";
  checks: { text: string; blocks: string[]; source: string | null }[];
  /** how many hints there are, never their text */
  hints: number;
  learn: string;
}
export interface LessonView {
  name: string;
  title: string;
  goal: string;
  kind: "build" | "run_only";
  sources: Record<string, LessonSource>;
  steps: LessonStep[];
  score: { better: "lower" | "higher"; published: { value: number; source: string } | null } | null;
}
export interface ScoreResult {
  yours: number;
  reference: number;
  published: { value: number; within: boolean; source: string; unverified: boolean } | null;
  beat_reference: boolean;
  unverified: boolean;
}

// ---- power analysis (`POST /api/diagrams/{name}/analyze/power`); names mirror src/power/analyze.rs ----
export type BusStatus = "ok" | "low" | "high" | "dead" | "no_limit";
export type ViolationKind = "low_voltage" | "high_voltage" | "thermal" | "q_limit";
export type OutageKind = "branch" | "generator";
export interface BusRes { bus: number; tag: string; vm: number; va: number; vmin: number | null; vmax: number | null; status: BusStatus }
export interface BranchRes {
  device: string; from: number; to: number; on: boolean; mva: number;
  rate_a: number | null; rate_c: number | null; loading: number | null; loss_mw: number; loss_mvar: number;
}
export interface PowerTotals { gen_mw: number; gen_mvar: number; load_mw: number; load_mvar: number; loss_mw: number; loss_mvar: number; shunt_mw: number; shunt_mvar: number }
export interface Violation { kind: ViolationKind; element: string; value: number; limit: number; tags: string[] }
export interface OutageRow {
  element: string; kind: OutageKind; converged: boolean; dead_buses: number;
  worst_vm: [string, number] | null; worst_loading: [string, number] | null; islands: number; violations: number; new_violations: number;
}
export interface NMinus1 { rows: OutageRow[]; not_run: number; skipped: string[] }
export interface PowerReport {
  kind: "balanced"; converged: boolean; error: string | null; buses: BusRes[]; branches: BranchRes[];
  totals: PowerTotals; violations: Violation[]; n1?: NMinus1;
  /** the block that makes each device; empty for a model with no blocks */
  blocks?: Record<string, string>;
}
// feeder report: names mirror src/power/feeder/report.rs
export type ElemRole = "line" | "switch" | "transformer" | "regulator";
export interface NodeRes { node: string; tag: string | null; kv: number; vm: number | null; va: number | null; status: BusStatus }
export interface ElemRes {
  device: string; role: ElemRole; on: boolean; amps: number | null; phase: number;
  norm_amps: number | null; emerg_amps: number | null; loading: number | null;
}
export interface FeederReport {
  kind: "feeder"; converged: boolean; error: string | null; vmin: number; vmax: number; ratings: boolean;
  nodes: NodeRes[]; elements: ElemRes[]; violations: Violation[];
}
export type AnalyzeReply = PowerReport | FeederReport;
/** Solve the live run's power case now; `n1` adds the one-outage-at-a-time table (balanced models only). A 404 or 422 carries the reason in the error. */
export const analyzePower = (name: string, n1: boolean): Promise<AnalyzeReply> =>
  api("POST", `/api/diagrams/${encodeURIComponent(name)}/analyze/power`, n1 ? { n1: true } : {});

// ---- scenarios (`POST /api/diagrams/{name}/analyze/scenarios`); names mirror src/power/analyze.rs ----
export type Edit =
  | { kind: "outage"; element: string }
  | { kind: "load_scale"; factor: number }
  | { kind: "write"; tag: string; value: number | boolean | string };
export interface BusDelta { bus: number; vm: number; va: number }
export interface BranchDelta { device: string; mva: number; loading: number | null; loss_mw: number }
export interface Delta { buses: BusDelta[]; branches: BranchDelta[]; totals: PowerTotals; added: Violation[]; removed: Violation[] }
export type ScenarioReply =
  | { path: "power"; base: PowerReport; scenario: PowerReport; delta: Delta | null }
  | { path: "cyber"; seconds: number; base: Trace; scenario: Trace };
const scenarios = (name: string) => `/api/diagrams/${encodeURIComponent(name)}/analyze/scenarios`;
/** Test one what-if on the live run. A 404, 422 or 400 carries the reason in the error. */
export const analyzeScenario = (name: string, edits: Edit[], tags: string[]): Promise<ScenarioReply> => api("POST", scenarios(name), { edits, tags });
/** The saved scenario list: one list of edits for each scenario. */
export const loadScenarios = async (name: string): Promise<Edit[][]> =>
  (await api<{ scenarios: { edits: Edit[] }[] }>("GET", scenarios(name))).scenarios.map((s) => s.edits);
export const saveScenarios = async (name: string, list: Edit[][]): Promise<void> => {
  await api("PUT", scenarios(name), { scenarios: list.map((edits) => ({ edits })) });
};

// ---- fix suggestions (`POST /api/diagrams/{name}/analyze/fixes`); names mirror src/power/fixes.rs ----
export type FixClass = "setpoint" | "switching" | "redispatch" | "shed";
export interface FixEdit { tag: string; value: number }
export interface Fix {
  class: FixClass; action: string; size: number; edits: FixEdit[]; removes: Violation[]; violations: number;
  worst_vm: [string, number] | null; worst_loading: [string, number] | null;
}
export type FixList = { fixes: Fix[] } & ({ problem: "violation"; violation: Violation } | { problem: "island"; buses: number[] } | { problem: "not_converged" });
export interface Fixes { converged: boolean; lists: FixList[]; not_run: number }
/** Suggest fixes for the live run's problems. `edits` is the base (an N-1 outage). A 404, 409, 422 or 400 carries the reason in the error. */
export const analyzeFixes = (name: string, edits: Edit[]): Promise<Fixes> =>
  api("POST", `/api/diagrams/${encodeURIComponent(name)}/analyze/fixes`, { edits });

// ---- DC screen and branch sensitivity (`POST .../analyze/screen`, `.../analyze/sensitivity`); names mirror src/power/ptdf.rs ----
export interface ScreenRow { element: string; splits: boolean; worst: [string, number] | null; overloads: number }
export interface Screen { rows: ScreenRow[] }
export interface OutageShare { element: string; lodf: number; flow_mw: number; loading: number | null }
export interface Sens { branch: string; flow_mw: number; buses: [string, number][]; gens: [string, number][]; outages: OutageShare[] }
/** Estimate every branch outage at once from DC factors. A 404 or 422 carries the reason in the error. */
export const analyzeScreen = (name: string): Promise<Screen> =>
  api("POST", `/api/diagrams/${encodeURIComponent(name)}/analyze/screen`, {});
/** The buses, generators and outages that move one branch's flow most. */
export const analyzeSensitivity = (name: string, branch: string): Promise<Sens> =>
  api("POST", `/api/diagrams/${encodeURIComponent(name)}/analyze/sensitivity`, { branch });

// ---- short circuit (`POST .../analyze/short_circuit`); names mirror ShortCircuit in src/power/sc.rs (the rows also have z1 and z0) ----
export interface ScRow { bus: string; kv: number | null; ik3_pu: number; ik3_ka: number | null; sk3_mva: number; ik1_pu: number | null; ik1_ka: number | null }
export interface ShortCircuit { rows: ScRow[]; unreached: string[]; zero_seq: string | null; assumed: { grid: boolean; gens: string[]; branches: string[] } }
/** IEC 60909 maximum short circuit current at every bus of the grid island. A 404 or 422 carries the reason in the error. */
export const analyzeShortCircuit = (name: string): Promise<ShortCircuit> =>
  api("POST", `/api/diagrams/${encodeURIComponent(name)}/analyze/short_circuit`, {});

// ---- PV and QV curves (`POST .../analyze/pv`, `.../analyze/qv`); names mirror PvCurve and QvCurve in src/power/cpf.rs ----
export interface PvBus { name: string; load_bus: boolean }
export interface PvCurve {
  buses: PvBus[]; lam: number[]; load_mw: number[]; vm: number[][]; base_load_mw: number; max_lam: number; margin_mw: number;
  nose: boolean; weakest: string | null; stop: string | null; unreached: string[];
}
export interface QvCurve { bus: string; v0: number; v: number[]; q_mvar: number[]; q_min_mvar: number; v_at_q_min: number; min_found: boolean; stop: string | null }
/** Grow every load and generator until the voltage collapses. Takes the N-1 slot: a 409 means another long run holds it. */
export const analyzePv = (name: string): Promise<PvCurve> =>
  api("POST", `/api/diagrams/${encodeURIComponent(name)}/analyze/pv`, {});
/** The reactive power one load bus needs at each voltage. Takes the N-1 slot. */
export const analyzeQv = (name: string, bus: string): Promise<QvCurve> =>
  api("POST", `/api/diagrams/${encodeURIComponent(name)}/analyze/qv`, { bus });

// ---- DC and AC OPF (`POST .../analyze/opf`); names mirror OpfResult in src/power/opf.rs ----
export type OpfMode = "dc" | "ac";
// The optional fields come with the AC OPF only. A Q limit of `null` is no limit.
export interface OpfBus { name: string; va_deg: number; lmp: number; vm_pu?: number; vmin_pu?: number; vmax_pu?: number; lmp_q?: number; mu_vmin?: number; mu_vmax?: number }
export interface OpfGen { name: string; bus: string; pg_mw: number; pmin_mw: number; pmax_mw: number; mu_pmin: number; mu_pmax: number; qg_mvar?: number; qmin_mvar?: number | null; qmax_mvar?: number | null; mu_qmin?: number; mu_qmax?: number }
export interface OpfBranch { name: string; pf_mw: number; rate_a_mw: number | null; mu_sf: number; mu_st: number; mu_angmin: number; mu_angmax: number; qf_mvar?: number; pt_mw?: number; qt_mvar?: number }
export interface Binding { name: string; limit: "pmin" | "pmax" | "qmin" | "qmax" | "vmin" | "vmax" | "flow_from" | "flow_to" | "ang_min" | "ang_max"; mu: number }
/** What the live run does now, with the same cost curves. `null` when a generator has no cost. */
export interface Present { cost: number; gens: { name: string; pg_mw: number }[] }
export interface OpfResult { converged: boolean; iterations: number; cost: number; buses: OpfBus[]; gens: OpfGen[]; branches: OpfBranch[]; binding: Binding[]; unreached: string[]; now?: Present | null }
/** The cheapest dispatch that meets the load inside every limit. Takes the N-1 slot: a 409 means another long run holds it. */
export const analyzeOpf = (name: string, mode: OpfMode): Promise<OpfResult> =>
  api("POST", `/api/diagrams/${encodeURIComponent(name)}/analyze/opf`, { mode });

// ---- safety (`.../safety`); names mirror src/studio/safety.rs, src/prove.rs and src/margin.rs ----
/** The RTUs a write goes through: the devices of the diagram, config files beside the model, or one made up. `left`: what was left out, and why. */
export interface SafetyRtus { from: "devices" | "files" | "made"; names: string[]; left: string[] }
export interface Safety { tags: TagInfo[]; rtus: SafetyRtus; blocks: Record<string, string> }
/** One write that makes the rule true. `moments` are spans of the times it works at, first to last. */
export interface Finding { provider_tag: string; value: number; hits: number; moments: [number, number][]; rtu_point: string; sent_at: number }
export interface Proof { never: string; result: "found" | "none found" | "true without a write"; findings: Finding[]; searched: { every: number; for: number; moments: number; runs: number; points: unknown[] }; without_a_write: { from: number } | null; not_searched: string[]; note: string }
export type ProofReply = Proof | { never: string; error: string };
export interface Proofs { results: ProofReply[]; quiet: { t: number[]; lines: { tag: string; v: number[] }[] } | null; rtus: SafetyRtus }
export interface MarginLayer { layer: "HMI person" | "OPC script" | "RTU logic"; verdict: "in time" | "too late" | "not judged"; left: number | null; delay: number | null; parts: Record<string, number | null> }
export interface Margin {
  event: string; limit: string; action: string; horizon: number; result: "limit holds" | "action never helps" | "action helps only later" | "last moment";
  breaks: number | null; last: number | null; layers: MarginLayer[]; note: string;
  /** the first line is with no action; the second one with the action at `act` */
  curve: { tag: string; t: number[]; lines: { act: number | null; v: number[] }[] } | null; rtus: SafetyRtus;
}
export interface MarginAsk { event: string; limit: string; action: string; hmi_poll?: number }
const safety = (name: string) => `/api/diagrams/${encodeURIComponent(name)}/safety`;
export const loadSafety = (name: string): Promise<Safety> => api("GET", safety(name));
/** For each rule, every moment at which one write through an RTU makes it true. It runs the saved model, not the live run. */
export const proveRules = (name: string, rules: string[], seconds: number): Promise<Proofs> => api("POST", `${safety(name)}/prove`, { rules, seconds });
/** How long there is to act after an event before a limit breaks. */
export const findMargin = (name: string, ask: MarginAsk): Promise<Margin> => api("POST", `${safety(name)}/margin`, ask);
