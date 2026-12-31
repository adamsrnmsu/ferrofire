import type { NMinus1, OpfResult, PowerReport, PvCurve, Screen, Sens, ShortCircuit } from "./api";
import { fmtNum, fmtViolation, KIND, outageBad } from "./analyze";
import { adds, atLimit, faultSize, outageWord, statusBad } from "./answers";
import { paintOf, type Layer, type Paint } from "./paint";

/** The replies of the Power tab. `last` is the newest of the three that share the N-1 view. */
export interface Shown { rep: PowerReport; n1?: NMinus1; screen?: Screen; sc?: ShortCircuit; sens?: Sens; pv?: PvCurve; opf?: OpfResult; last?: "n1" | "screen" | "sc" }

const pct = (x: number | null) => (x === null ? "" : `${x.toFixed(0)} %`);
const FULL: [number, number] = [0, 100];
const loading = (values: Layer["values"], title = "Line loading"): Layer => ({ title, hue: "warm", span: FULL, fmt: pct, values });

/** The branches by how full they are. */
export const branchLayer = (r: PowerReport): Layer =>
  loading(r.branches.map((b) => ({ name: b.device, v: b.on ? b.loading : null, text: b.on ? pct(b.loading) : "off", mark: (b.loading ?? 0) > 100 ? "over its rating" : undefined })));
export const busLayer = (r: PowerReport): Layer => ({
  title: "Voltage (pu)",
  hue: "cool",
  fmt: (v) => fmtNum(v),
  values: r.buses.map((b) => ({ name: `bus-${b.bus}`, v: b.status === "dead" ? null : b.vm, text: b.status === "dead" ? "dark" : fmtNum(b.vm), mark: statusBad(b.status) ? { low: "too low", high: "too high", dead: "no supply" }[b.status as "low" | "high" | "dead"] : undefined })),
});

/** What a branch carries in an OPF result, in percent of its rating: MVA for AC, MW for DC. */
export const opfLoading = (b: OpfResult["branches"][number]): number | null => {
  if (!b.rate_a_mw) return null;
  const end = (p: number, q: number | undefined) => Math.hypot(p, q ?? 0);
  return (Math.max(end(b.pf_mw, b.qf_mvar), end(b.pt_mw ?? 0, b.qt_mvar)) / b.rate_a_mw) * 100;
};
const opfLayers = (o: OpfResult): Layer[] => [
  { title: "Price ($/MWh)", hue: "cool", fmt: (v) => fmtNum(v, 2), values: o.buses.map((b) => ({ name: b.name, v: b.lmp, text: fmtNum(b.lmp, 2), mark: atLimit(o, b.name) })) },
  loading(o.branches.map((b) => ({ name: b.name, v: opfLoading(b), text: pct(opfLoading(b)), mark: atLimit(o, b.name) }))),
  { title: "Output", values: o.gens.map((g) => ({ name: g.name, v: null, text: `${fmtNum(g.pg_mw, 0)} MW`, mark: atLimit(o, g.name) })) },
];

/** The outage view: each part has what happens when it goes out. */
function outLayers(s: Shown): Layer[] {
  if (s.last === "sc" && s.sc) {
    const size = faultSize(s.sc);
    return [{ title: "Short circuit", hue: "cool", fmt: size.text, values: s.sc.rows.map((r) => ({ name: r.bus, v: size.of(r), text: size.text(size.of(r)) })) }];
  }
  const title = "Fullest line when this part goes out";
  if (s.last === "screen" && s.screen) return [loading(s.screen.rows.map((r) => ({ name: r.element, v: r.worst?.[1] ?? null, text: r.splits ? "" : pct(r.worst?.[1] ?? null), mark: r.splits ? "splits the grid" : r.overloads > 0 ? "overload" : undefined })), title)];
  return s.n1 ? [loading(s.n1.rows.map((r) => ({ name: r.element, v: r.worst_loading?.[1] ?? null, text: pct(r.worst_loading?.[1] ?? null), mark: outageBad(r) ? outageWord(r) : undefined })), title)] : [];
}
/** What moves one branch: orange adds to its flow, blue takes off. */
function sensLayers(s: Sens): Layer[] {
  const most = Math.max(...s.buses.map((b) => Math.abs(b[1])));
  const side = (hue: "cool" | "warm", title: string): Layer => ({
    title, hue, span: [0, most], fmt: (v) => fmtNum(v, 2),
    values: s.buses.filter((b) => adds(s, b[1]) < 0 === (hue === "cool")).map((b) => ({ name: b[0], v: Math.abs(b[1]), text: `${adds(s, b[1]) < 0 ? "-" : "+"}${fmtNum(Math.abs(b[1]), 2)}` })),
  });
  return [side("warm", "1 MW here adds (MW)"), side("cool", "1 MW here takes off (MW)"), { title: "", values: [{ name: s.branch, v: null, text: "", mark: "this line" }] }];
}
function growLayers(pv: PvCurve): Layer[] {
  const last = pv.vm[pv.vm.length - 1] ?? [];
  const at = pv.buses.map((b, i) => ({ ...b, v: last[i] ?? null }));
  return [{ title: "Voltage at the limit (pu)", hue: "cool", fmt: (v) => fmtNum(v), values: at.map((b) => ({ name: b.name, v: b.v, text: fmtNum(b.v), mark: b.name === pv.weakest ? "weakest" : undefined })) }];
}
const broken = (r: PowerReport): Layer => ({ title: "", values: r.violations.map((v) => ({ name: v.element, v: null, text: fmtViolation(v).value, mark: KIND[v.kind] ?? v.kind })) });

/** What the canvas shows for a view of the Power tab. */
export function resultPaint(view: string, s: Shown): Paint | undefined {
  const layers: Record<string, () => Layer[]> = {
    Buses: () => [busLayer(s.rep)],
    Branches: () => (s.sens ? sensLayers(s.sens) : [branchLayer(s.rep)]),
    Violations: () => [broken(s.rep)],
    "N-1": () => outLayers(s),
    Stability: () => (s.pv ? growLayers(s.pv) : []),
    OPF: () => (s.opf ? opfLayers(s.opf) : []),
  };
  return paintOf(layers[view]?.() ?? [], s.rep.blocks);
}
