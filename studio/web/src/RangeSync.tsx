import type { SyncItem } from "./rangeApi";
import { Card, CopyButton, HelpText, StatusMark, TagRows, type Mark, type Row } from "./rangeCards";
import { helpFor, plural } from "./rangeHelp";
import type { SyncState } from "./rangeStore";

const ORDER = ["error", "warn", "info"] as const;

interface Kind { kind: string; severity: SyncItem["severity"]; items: SyncItem[] }

/** The items of one host, one entry for each kind, the worst first. */
export function kindsOf(r: NonNullable<SyncState["report"]>, host: string): Kind[] {
  const out: Kind[] = [];
  for (const sev of ORDER)
    for (const i of r.groups[sev].filter((x) => x.host === host)) {
      const k = out.find((x) => x.kind === i.kind);
      if (k) k.items.push(i);
      else out.push({ kind: i.kind, severity: sev, items: [i] });
    }
  return out;
}

const said = (i: SyncItem) => `expected ${i.expected}, got ${i.actual}`;
const same = (items: SyncItem[]) => items.every((i) => i.expected === items[0]!.expected && i.actual === items[0]!.actual);

/** The summary sentence of a host. */
export const summary = (host: string, kinds: Kind[]) => {
  const n = kinds.reduce((a, k) => a + k.items.length, 0);
  return n ? `${host}: ${plural(n, "problem")} in ${plural(kinds.length, "kind")}` : `No problems found for ${host}`;
};

/** Plain text for a ticket. */
export function syncText(host: string, kinds: Kind[], at: number | undefined, live: boolean) {
  const head = [summary(host, kinds), `${at ? `Checked ${new Date(at).toLocaleTimeString()}, ` : ""}${live ? "with the provider" : "endpoints only"}`];
  const body = kinds.flatMap((k) => {
    const h = helpFor(k.kind);
    const rows = k.items.map((i) => `  ${i.tag ? i.tag + " " : ""}(${said(i)})`);
    return ["", `${h.title} (${k.items.length}, ${k.severity})`, `  What this means: ${h.means}`, `  What to check: ${h.check}`, ...rows];
  });
  return [...head, ...body].join("\n");
}

function KindCard({ k }: { k: Kind }) {
  const h = helpFor(k.kind);
  const one = same(k.items);
  const rows: Row[] = k.items.map((i) => ({ tag: i.tag, note: one && i.tag ? undefined : said(i) }));
  return (
    <Card label={h.title}>
      <h4>
        {h.title} ({k.items.length})
      </h4>
      <p>
        <StatusMark mark={k.severity as Mark} />
      </p>
      {one && k.items[0]!.tag !== "" && (
        <p className="sub">
          Expected: {k.items[0]!.expected}. Actual: {k.items[0]!.actual}.
        </p>
      )}
      <HelpText kind={k.kind} />
      <TagRows rows={rows} />
    </Card>
  );
}

export function SyncTab({ host, sync }: { host: string; sync: SyncState }) {
  const r = sync.report;
  const kinds = r ? kindsOf(r, host) : [];
  return (
    <>
      <h3>Sync</h3>
      {sync.error && <p className="sub">The sync check failed: {sync.error}</p>}
      {r?.provider_error && <p className="sub">The provider did not answer: {r.provider_error}</p>}
      {r && !r.live && <p className="sub">Connect to compare tags with the provider. Only the endpoints are checked now.</p>}
      {r && (
        <div aria-label="Sync summary" className="sum">
          <p>{summary(host, kinds)}</p>
          {sync.at && <p className="sub">Checked {new Date(sync.at).toLocaleTimeString()}</p>}
        </div>
      )}
      <p>
        <button className="btn" onClick={() => sync.again?.()}>
          Check again
        </button>{" "}
        {r && <CopyButton text={syncText(host, kinds, sync.at, r.live)} />}
      </p>
      {kinds.map((k) => (
        <KindCard key={k.kind} k={k} />
      ))}
    </>
  );
}
