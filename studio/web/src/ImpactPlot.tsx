import type { WriteRow } from "./rangeStore";
import { num } from "./WriteFeed";

const W = 300;

// ponytail: shows when each moved tag changed after the write, not the 120 s curve. LivePlots needs a diagram run, so
// a real trace with write markers is a follow-up.
/** The write at 0 and the first 3 moved tags at their delay. */
export function ImpactPlot({ row }: { row: WriteRow | undefined }) {
  if (!row) return <p className="sub">Click a tag in the feed to see what moved after its write.</p>;
  const top = row.moved.slice(0, 3);
  const span = Math.max(1000, ...top.map((m) => m.dt_ms));
  const x = (ms: number) => 10 + (ms / span) * (W - 20);
  return (
    <section className="impact" aria-label="Impact of the write">
      <svg role="img" aria-label={`Write to ${row.tag} and the tags that moved after it`} width={W} height={20 + 18 * top.length} viewBox={`0 0 ${W} ${20 + 18 * top.length}`}>
        <line className="write" x1={x(0)} x2={x(0)} y1={0} y2={20 + 18 * top.length} stroke="currentColor" />
        {top.map((m, i) => (
          <circle key={m.tag} className="mv" cx={x(m.dt_ms)} cy={14 + 18 * i} r={4} fill="currentColor" />
        ))}
      </svg>
      <ul className="sub">
        {top.length === 0 && <li>Nothing moved after {row.tag} was written.</li>}
        {top.map((m) => (
          <li key={m.tag}>
            {m.tag}: {num(m.before)} to {num(m.after)}, +{(m.dt_ms / 1000).toFixed(1)} s
          </li>
        ))}
      </ul>
    </section>
  );
}
