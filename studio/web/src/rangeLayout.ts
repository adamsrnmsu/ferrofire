// Deterministic columns by role group: providers, then field devices, then scada side, then the rest. A group with no
// host takes no column. A large group wraps into more columns, down then right, in host name order (rtu-2 before rtu-10).
// A group that does not wrap keeps the input order.
const GROUPS = [["provider"], ["fd-server", "fd-client", "fep"], ["opc", "opc-gateway", "scada-server", "hmi", "historian"]];
export const COL = 280;
export const ROW = 130;
/** A column is at least this tall before it wraps. */
const MIN_ROWS = 10;

export function rangeLayout(nodes: { host: string; role: string }[]): Record<string, { x: number; y: number }> {
  const group = (role: string) => {
    const g = GROUPS.findIndex((r) => r.includes(role));
    return g < 0 ? GROUPS.length : g;
  };
  // grows with the range, so the picture stays wider than tall (200 hosts: 17 rows)
  const rows = Math.max(MIN_ROWS, Math.ceil(Math.sqrt(nodes.length * 1.4)));
  const out: Record<string, { x: number; y: number }> = {};
  let col = 0;
  for (let g = 0; g <= GROUPS.length; g++) {
    const hosts = nodes.filter((n) => group(n.role) === g).map((n) => n.host);
    if (hosts.length > rows) hosts.sort((a, b) => a.localeCompare(b, "en", { numeric: true }));
    hosts.forEach((h, i) => (out[h] = { x: (col + Math.floor(i / rows)) * COL, y: (i % rows) * ROW }));
    col += Math.ceil(hosts.length / rows);
  }
  return out;
}
