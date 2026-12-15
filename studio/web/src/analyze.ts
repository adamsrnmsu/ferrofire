import type { BusStatus, ElemRes, FeederReport, OutageRow, Violation } from "./api";

/** Most loaded first; a branch with no limit goes last. Equal loadings keep their order. */
export const worstFirst = <T extends { loading: number | null }>(b: T[]): T[] =>
  b
    .map((x, i) => ({ x, i }))
    .sort((p, q) => (p.x.loading === q.x.loading ? p.i - q.i : p.x.loading === null ? 1 : q.x.loading === null ? -1 : q.x.loading - p.x.loading))
    .map((p) => p.x);

export const fmtLoading = (x: number | null): string => (x === null ? "no limit" : `${x.toFixed(1)} %`);

/** The banner for a failed solve: the server error alone, since it already says what failed. */
export const failBanner = (error: string | null | undefined): string => error || "Power flow did not converge";

export const busLabel = (s: BusStatus): string => (s === "no_limit" ? "no limit" : s);

/** JSON null stands for a NaN of the server: show a dash. */
export const fmtNum = (x: number | null, d = 3): string => (x === null ? "-" : x.toFixed(d));

/** Value and limit of a violation with their unit. A near miss gets more decimals until value and limit differ (to 6). */
export function fmtViolation(v: Pick<Violation, "kind" | "value" | "limit">): { value: string; limit: string } {
  const [d0, u] = v.kind === "thermal" ? [1, "%"] : v.kind === "q_limit" ? [2, "MVAr"] : [4, "pu"];
  let d = d0;
  while (d < 6 && v.value.toFixed(d) === v.limit.toFixed(d) && v.value !== v.limit) d++;
  return { value: `${v.value.toFixed(d)} ${u}`, limit: `${v.limit.toFixed(d)} ${u}` };
}

/** The label of each violation kind. */
export const KIND: Record<string, string> = { low_voltage: "low voltage", high_voltage: "high voltage", thermal: "thermal", q_limit: "Q limit" };

/** Within a kind, elements in natural order (bus-2 before bus-10). Kinds keep the order of their first violation. */
export const sortViolations = (vs: Violation[]): Violation[] => {
  const rank = new Map<string, number>();
  for (const v of vs) if (!rank.has(v.kind)) rank.set(v.kind, rank.size);
  return [...vs].sort((a, b) => rank.get(a.kind)! - rank.get(b.kind)! || a.element.localeCompare(b.element, "en", { numeric: true }));
};

/** An outage row is marked when it does not converge, kills a bus, splits the grid or opens a violation that the base case lacks. */
export const outageBad = (r: OutageRow): boolean => !r.converged || r.dead_buses > 0 || r.islands > 1 || r.new_violations > 0;

/** The views of a feeder report. It has no N-1 view: a feeder is radial. */
export const FEEDER_SUBS = ["Nodes", "Elements", "Violations"] as const;

/** What a person reads in the Rating column: the rating, or the reason there is none. */
export function fmtRating(e: ElemRes, ratings: boolean): string {
  if (e.role === "switch" || e.role === "regulator") return `${e.role}, not rated`;
  if (!ratings) return "unknown";
  if (!e.norm_amps) return "no rating";
  return `${e.norm_amps.toFixed(0)} A${e.emerg_amps ? `, emergency ${e.emerg_amps.toFixed(0)} A` : ""}`;
}

/** The lines that stand in place of the totals line of a balanced report. */
export const feederNotes = (r: FeederReport): string[] => [
  `Feeder report: voltage and current only. Limits ${r.vmin.toFixed(3)} to ${r.vmax.toFixed(3)} pu.`,
  ...(r.ratings ? [] : ["Ratings unknown: this feeder file has no NormAmps. Export it again with tools/dss-export."]),
];
