// The first sentence of each analysis: the answer in plain words. The numbers behind it are in the tables.
import type { Binding, BranchRes, BusStatus, Margin, NMinus1, OpfResult, OutageRow, PowerReport, ProofReply, PvCurve, Screen, Sens, ShortCircuit, Violation } from "./api";
import { fmtLoading, fmtNum, fmtViolation, KIND, outageBad, worstFirst } from "./analyze";

/** `say` answers; each of `more` is one short line that tells what it means. */
export interface Answer { say: string; more?: string[] }

const count = (n: number, one: string, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;
/** "a", "a and b", "a, b, c and 2 more". */
export const names = (xs: string[], most = 3): string => {
  const [head, rest] = [xs.slice(0, most), xs.length - most];
  if (rest > 0) return `${head.join(", ")} and ${rest} more`;
  return head.length < 2 ? (head[0] ?? "") : `${head.slice(0, -1).join(", ")} and ${head[head.length - 1]}`;
};
const top = <T,>(xs: T[], by: (x: T) => number): T | undefined => xs.reduce<T | undefined>((a, b) => (a === undefined || by(b) > by(a) ? b : a), undefined);

// ---- the power flow ----
export interface Volt { name: string; vm: number | null; vmin: number | null; vmax: number | null; status: BusStatus }
export const statusBad = (s: BusStatus) => s !== "ok" && s !== "no_limit";
const pu = (v: number | null) => `${fmtNum(v)} pu`;

export function voltAnswer(bs: Volt[], what: "bus" | "node" = "bus"): Answer {
  const live = bs.filter((b) => b.vm !== null && b.status !== "dead");
  const [hi, lo] = [top(live, (b) => b.vm!), top(live, (b) => -b.vm!)];
  const bad = bs.filter((b) => statusBad(b.status));
  const range = lo && hi ? [`The lowest is ${lo.name} at ${pu(lo.vm)}, the highest is ${hi.name} at ${pu(hi.vm)}.`] : [];
  if (bad.length === 0) return { say: `Every ${what} voltage is inside its limits.`, more: range };
  const words = (s: BusStatus, w: string) => {
    const at = bad.filter((b) => b.status === s).map((b) => b.name);
    return at.length ? [`${w}: ${names(at)}.`] : [];
  };
  return { say: `${bad.length} of ${bs.length} ${what} voltages ${bad.length === 1 ? "is" : "are"} outside the limits.`, more: [...words("low", "Too low"), ...words("high", "Too high"), ...words("dead", "Dark, with no supply"), ...range] };
}

export function loadAnswer(bs: { device: string; on: boolean; loading: number | null }[], what: "branch" | "element" = "branch"): Answer {
  const rated = worstFirst(bs.filter((b) => b.on && b.loading !== null));
  const worst = rated[0];
  const many = what === "branch" ? "branches" : "elements";
  if (!worst) return { say: `No ${what} has a rating, so nothing says how full it is.` };
  const over = rated.filter((b) => b.loading! > 100);
  if (over.length === 0) return { say: `Every ${what} has room. The fullest is ${worst.device}, at ${fmtLoading(worst.loading)} of its rating.` };
  return { say: `${count(over.length, what, many)} ${over.length === 1 ? "carries" : "carry"} more than the rating. The worst is ${worst.device}, at ${fmtLoading(worst.loading)}.` };
}

/** How far a value is over its limit, in percent of the limit. */
export const excess = (v: Pick<Violation, "value" | "limit">) => (v.limit === 0 ? 100 : (Math.abs(v.value - v.limit) / Math.abs(v.limit)) * 100);
/** "branch-1_5-6 (thermal): 153.0 %, limit 100.0 %" */
const broken = (v: Violation) => `${v.element} (${KIND[v.kind] ?? v.kind}): ${fmtViolation(v).value}, limit ${fmtViolation(v).limit}`;
export function violationAnswer(vs: Violation[]): Answer {
  const w = top(vs, excess);
  if (!w) return { say: "No violations. Every voltage, flow and generator is inside its limits." };
  return { say: `${count(vs.length, "limit is", "limits are")} broken. The worst is ${broken(w)}.`, more: ["Press Suggest fixes to see what clears them."] };
}

// ---- one outage at a time ----
/** What an outage does, in a few words. */
export function outageWord(r: OutageRow): string {
  if (!r.converged) return "no stable solution";
  if (r.dead_buses > 0) return `${count(r.dead_buses, "bus goes dark", "buses go dark")}`;
  if (r.new_violations > 0) return `${count(r.new_violations, "new violation")}`;
  return r.islands > 1 ? `splits into ${r.islands} parts` : "holds";
}
/** The worse outage has the higher rank. */
export const outageRank = (r: OutageRow) => (r.converged ? 0 : 1e9) + r.dead_buses * 1e6 + r.new_violations * 1e4 + (r.islands > 1 ? 1e3 : 0) + Math.min(999, r.worst_loading?.[1] ?? 0);
export function outageAnswer(n: NMinus1): Answer {
  const bad = n.rows.filter(outageBad);
  const w = top(bad, outageRank);
  if (!w) return { say: `The grid holds: each of the ${n.rows.length} parts can go out alone, and nothing new goes over a limit.` };
  const more = w.converged ? [w.worst_vm && `Lowest voltage then: ${w.worst_vm[0]} at ${pu(w.worst_vm[1])}.`, w.worst_loading && `Fullest branch then: ${w.worst_loading[0]} at ${fmtLoading(w.worst_loading[1])}.`].filter((x): x is string => !!x) : [];
  return { say: `${bad.length} of ${n.rows.length} outages cause trouble. The worst is to lose ${w.element}: ${outageWord(w)}.`, more };
}
export function screenAnswer(s: Screen): Answer {
  const [splits, over] = [s.rows.filter((r) => r.splits), s.rows.filter((r) => !r.splits && r.overloads > 0)];
  const w = top(s.rows.filter((r) => !r.splits && r.worst), (r) => r.worst![1]);
  const more = splits.length ? [`${count(splits.length, "outage splits", "outages split")} the grid: ${names(splits.map((r) => r.element))}.`] : [];
  const most = w ? ` The fullest: with ${w.element} out, ${w.worst![0]} goes to about ${fmtLoading(w.worst![1])}.` : "";
  return { say: over.length ? `${count(over.length, "outage overloads", "outages overload")} a branch, by a quick estimate.${most}` : `No outage overloads a branch, by a quick estimate.${most}`, more };
}

// ---- short circuit, sensitivity, load growth ----
/** The size of each short circuit on one scale: kA when every bus has a base voltage, else MVA. */
export function faultSize(sc: ShortCircuit): { of(r: ShortCircuit["rows"][number]): number; text(v: number): string } {
  const ka = sc.rows.every((r) => r.ik3_ka !== null);
  return { of: (r) => (ka ? r.ik3_ka! : r.sk3_mva), text: (v) => (ka ? `${fmtNum(v, 2)} kA` : `${fmtNum(v, 0)} MVA`) };
}
export function faultAnswer(sc: ShortCircuit): Answer {
  const size = faultSize(sc);
  const [hi, lo] = [top(sc.rows, size.of), top(sc.rows, (r) => -size.of(r))];
  if (!hi || !lo) return { say: "No bus is connected to the grid, so there is no short circuit current." };
  return { say: `A short circuit is strongest at ${hi.bus}: ${size.text(size.of(hi))}. A breaker there must be able to cut that.`, more: [`It is weakest at ${lo.bus}: ${size.text(size.of(lo))}. Protection there must still notice it.`] };
}
/** How much 1 MW more at a place adds to the flow of the branch, in the direction it flows now. */
export const adds = (s: Sens, v: number) => (s.flow_mw < 0 ? -v : v) + 0;
export function sensAnswer(s: Sens): Answer {
  const w = top(s.buses, (b) => Math.abs(b[1]));
  if (!w) return { say: `No bus moves the flow of ${s.branch}.` };
  const a = adds(s, w[1]);
  return { say: `${w[0]} moves ${s.branch} the most: 1 MW more put in there ${a < 0 ? "takes" : "adds"} ${fmtNum(Math.abs(a), 2)} MW ${a < 0 ? "off" : "to"} its flow.` };
}
export const growAnswer = (pv: PvCurve): Answer => ({
  say: `Load can grow by ${pv.nose ? "" : "at least "}${pv.margin_mw.toFixed(0)} MW (${(pv.max_lam * 100).toFixed(0)} percent)${pv.nose ? " before the voltage collapses" : ""}.${pv.weakest !== null ? ` The weakest bus is ${pv.weakest}.` : ""}`,
});

// ---- the cheapest dispatch ----
export const LIMIT: Record<Binding["limit"], string> = { pmin: "Pmin", pmax: "Pmax", qmin: "Qmin", qmax: "Qmax", vmin: "Vmin", vmax: "Vmax", flow_from: "Flow from", flow_to: "Flow to", ang_min: "Angle min", ang_max: "Angle max" };
/** A limit in words: what the part is at. */
const AT: Record<Binding["limit"], string> = { pmin: "at its lowest power", pmax: "at full power", qmin: "at its lowest reactive power", qmax: "at its highest reactive power", vmin: "at its lowest voltage", vmax: "at its highest voltage", flow_from: "full", flow_to: "full", ang_min: "at its angle limit", ang_max: "at its angle limit" };
export const atLimit = (o: OpfResult, name: string): string | undefined => {
  const b = o.binding.find((x) => x.name === name);
  return b && AT[b.limit];
};
/** The AC result has voltages. */
export const isAc = (o: OpfResult) => o.buses[0]?.vm_pu !== undefined;
const usd = (x: number) => `${fmtNum(x, 2)} $/h`;

/** The cost of now against the cheapest one. DC leaves out the losses, so its difference is not a saving. */
function saving(o: OpfResult): string[] {
  if (!o.now) return [];
  if (!isAc(o)) return [`The grid costs ${usd(o.now.cost)} now. DC leaves out the losses, so run AC to see the true saving.`];
  const d = o.now.cost - o.cost;
  if (Math.abs(d) < o.cost * 1e-4) return ["The grid already runs at the lowest cost."];
  return [d > 0 ? `The grid costs ${usd(o.now.cost)} now, so this saves ${usd(d)} (${((d / o.now.cost) * 100).toFixed(1)} %).` : `The grid costs ${usd(o.now.cost)} now. That is less, because it runs outside a limit.`];
}
function binds(o: OpfResult): string {
  const by = new Map<string, string[]>();
  for (const b of o.binding) by.set(AT[b.limit], [...new Set([...(by.get(AT[b.limit]) ?? []), b.name])]);
  if (by.size === 0) return `No limit is in the way: every line${isAc(o) ? ", voltage" : ""} and generator has room.`;
  return `Without these limits it could be cheaper: ${[...by].map(([w, at]) => at.length === 1 ? `${at[0]} is ${w}` : `${names(at)} are ${w.replace(/\bits\b/, "their")}`).join("; ")}.`;
}
function prices(o: OpfResult): string[] {
  const [lo, hi] = [top(o.buses, (b) => -b.lmp), top(o.buses, (b) => b.lmp)];
  if (!lo || !hi) return [];
  if (hi.lmp - lo.lmp < 0.005) return [`One more MW costs ${fmtNum(lo.lmp, 2)} $/MWh at every bus.`];
  const why = o.binding.some((b) => b.limit.startsWith("flow")) ? "a full line keeps the cheap power away" : "the losses on the way";
  return [`One more MW costs ${fmtNum(lo.lmp, 2)} $/MWh at ${lo.name} and ${fmtNum(hi.lmp, 2)} $/MWh at ${hi.name}. The difference: ${why}.`];
}
export const opfAnswer = (o: OpfResult): Answer => ({ say: `The cheapest way to carry this load costs ${usd(o.cost)}.`, more: [...saving(o), binds(o), ...prices(o)] });

// ---- a what-if against now ----
export function scenarioAnswer(base: PowerReport, scen: PowerReport, added: Violation[], removed: Violation[]): Answer {
  const low = (r: PowerReport) => top(r.buses.filter((b) => b.status !== "dead"), (b) => -b.vm);
  const full = (r: PowerReport) => top(r.branches.filter((b): b is BranchRes & { loading: number } => b.on && b.loading !== null), (b) => b.loading);
  const [l0, l1, f0, f1] = [low(base), low(scen), full(base), full(scen)];
  const w = top(added, excess);
  const news = w ? `It breaks ${count(added.length, "new limit")}. The worst is ${broken(w)}.` : scen.violations.length > 0 ? `It breaks no new limit. ${count(scen.violations.length, "limit is", "limits are")} broken before and after.` : "It breaks no limit.";
  return {
    say: news + (removed.length ? ` It clears ${count(removed.length, "violation")}.` : ""),
    more: [
      ...(l0 && l1 ? [`Lowest voltage: ${pu(l0.vm)} at bus-${l0.bus} before, ${pu(l1.vm)} at bus-${l1.bus} after.`] : []),
      ...(f0 && f1 ? [`Fullest branch: ${f0.device} at ${fmtLoading(f0.loading)} before, ${f1.device} at ${fmtLoading(f1.loading)} after.`] : []),
    ],
  };
}

// ---- safety ----
/** How many of the moments one write breaks the rule at, whichever write it is. */
export function weakMoments(p: ProofReply): boolean[] {
  if ("error" in p) return [];
  const { every, moments } = p.searched;
  const spans = p.findings.flatMap((f) => f.moments);
  return Array.from({ length: moments }, (_, i) => p.result === "true without a write" || spans.some(([a, b]) => i * every >= a - every / 2 && i * every <= b + every / 2));
}
export const weakCount = (p: ProofReply) => weakMoments(p).filter(Boolean).length;
/** The easier rule first: more moments, then more writes that do it. */
export const easier = (a: ProofReply, b: ProofReply) => weakCount(b) - weakCount(a) || ("error" in b ? 0 : b.findings.length) - ("error" in a ? 0 : a.findings.length);

export function proveAnswer(ps: { name: string; proof: ProofReply }[]): Answer {
  const ok = ps.filter((p): p is { name: string; proof: Exclude<ProofReply, { error: string }> } => !("error" in p.proof));
  const already = ok.filter((p) => p.proof.result === "true without a write");
  const weak = ok.filter((p) => p.proof.result === "found").sort((a, b) => easier(a.proof, b.proof));
  const safe = ok.filter((p) => p.proof.result === "none found").map((p) => p.name);
  const more = [
    ...(already.length ? [`It happens with no attack at all: ${names(already.map((p) => p.name))}.`] : []),
    ...(safe.length && weak.length ? [`No single write does it: ${names(safe)}.`] : []),
  ];
  const [a, b] = weak;
  if (!a) return { say: ok.length === 0 ? "No rule could be tried." : safe.length ? "No single write breaks a rule. An attacker needs two or more writes, or another way in." : "Nothing to attack here: it happens by itself.", more };
  const of = (p: ProofReply) => `${weakCount(p)} of ${weakMoments(p).length} moments`;
  const tie = b && weakCount(a.proof) === weakCount(b.proof) && a.proof.findings.length === b.proof.findings.length;
  if (tie) return { say: `${a.name} and ${b.name} are equally easy: one write is enough, at ${of(a.proof)}.`, more };
  const next = b ? ` Next is ${b.name}, at ${weakCount(b.proof)}${weakCount(a.proof) === weakCount(b.proof) ? `, with ${count(b.proof.findings.length, "write")} that ${b.proof.findings.length === 1 ? "does" : "do"} it against ${a.proof.findings.length}` : ""}.` : "";
  return { say: `${a.name} is ${b ? "the easiest to attack" : "open to attack"}: one write is enough, at ${of(a.proof)}.${next}`, more };
}

export const secs = (x: number) => `${Number(x.toFixed(1))} s`;
/** A long time in minutes too: nobody feels how long 1025 s is. */
const long = (x: number) => (x < 120 ? secs(x) : `${secs(x)} (${Math.floor(x / 60)} minutes)`);
/** The person at the HMI, when there is an HMI; else nobody was asked about. */
export const personOf = (m: Margin) => m.layers.find((l) => l.layer === "HMI person" && l.verdict !== "not judged");
export function marginAnswer(m: Margin): Answer {
  const brk = m.breaks === null ? [] : [`With no action the limit breaks ${secs(m.breaks)} after the event.`];
  if (m.result === "limit holds") return { say: "Nobody has to act: the limit holds by itself." };
  if (m.result === "action never helps") return { say: `Nobody can save it with ${m.action}, not even at the first moment.`, more: brk };
  if (m.result === "action helps only later") return { say: `${m.action} helps only later. Early is too early.`, more: brk };
  const p = personOf(m);
  const last = m.last === null ? [] : [`The plant needs the command ${secs(m.last)} after the event at the latest.`];
  if (!p || p.left === null) return { say: `There ${m.last === 1 ? "is" : "are"} ${long(m.last ?? 0)} to do ${m.action}, before the delays of the range.`, more: brk };
  const way = `The command itself takes up to ${secs(p.delay ?? 0)} on the way.`;
  if (p.left < 0) return { say: `A person is too late by ${secs(-p.left)}: nobody at the HMI can save it.`, more: [...last, way, ...brk] };
  return { say: `A person has ${long(p.left)} to notice, decide and act.`, more: [...last, way, ...brk] };
}
