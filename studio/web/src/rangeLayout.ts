// Deterministic columns by role group: providers, then field devices, then scada side, then the rest. A group with no
// host takes no column. Rows keep the input order.
const GROUPS = [["provider"], ["fd-server", "fd-client", "fep"], ["opc", "opc-gateway", "scada-server", "hmi", "historian"]];
export const COL = 280;
export const ROW = 130;

export function rangeLayout(nodes: { host: string; role: string }[]): Record<string, { x: number; y: number }> {
  const group = (role: string) => {
    const g = GROUPS.findIndex((r) => r.includes(role));
    return g < 0 ? GROUPS.length : g;
  };
  const used = [...new Set(nodes.map((n) => group(n.role)))].sort((a, b) => a - b);
  const rows = new Map<number, number>();
  const out: Record<string, { x: number; y: number }> = {};
  for (const n of nodes) {
    const g = group(n.role);
    const row = rows.get(g) ?? 0;
    rows.set(g, row + 1);
    out[n.host] = { x: used.indexOf(g) * COL, y: row * ROW };
  }
  return out;
}
