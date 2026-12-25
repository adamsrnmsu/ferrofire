import { useEffect, useState } from "react";
import { ApiError } from "./api";
import { rangeApi, type RunningConfig, type SyncItem } from "./rangeApi";
import { Card, CopyButton, HelpText, StatusMark, TagRows, type Mark, type Row } from "./rangeCards";
import { helpFor, plural } from "./rangeHelp";
import type { ArmCtl, SyncState } from "./rangeStore";
import { say } from "./store";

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
export const summary = (host: string, kinds: Kind[], config?: RunningConfig) => {
  const n = kinds.reduce((a, k) => a + k.items.length, 0);
  const none = config?.state === "different" ? "No tag problems" : "No problems";
  return n ? `${host}: ${plural(n, "problem")} in ${plural(kinds.length, "kind")}` : `${none} found for ${host}`;
};

const RUNNING: Record<RunningConfig["state"], [Mark, string]> = {
  same: ["pass", "The device runs the file that Studio has."],
  different: ["warn", "The device runs another config than the file."],
  unknown: ["info", "Unknown"],
};
const runningSays = (c: RunningConfig) => (c.why ? `${RUNNING[c.state][1]}: ${c.why}` : RUNNING[c.state][1]);
const short = (sha: string | null) => sha?.slice(0, 12) ?? "not known";
const hashes = (c: RunningConfig) => `File ${short(c.file_sha256)}, device ${short(c.device_sha256)}`;

function RunningCard({ c }: { c: RunningConfig }) {
  return (
    <Card label="Running config">
      <h3>Running config</h3>
      <p>
        <StatusMark mark={RUNNING[c.state][0]} /> {runningSays(c)}
      </p>
      <p className="sub">{hashes(c)}</p>
    </Card>
  );
}

const NO_PATH =
  "Studio has no push path for this host. Add push: to range.yaml. A guest that Studio cannot write to as a file cannot be pushed.";
const NO_HASH = "The device did not report the new hash. Check that watch watches this path.";
const BLIND = "Written. Studio cannot see the hash of this host: it has no control endpoint.";
const BLIND_ASK = "Studio cannot check the result: this host has no control endpoint, so it cannot report which config it runs.";
const WAIT_MS = 15_000;

interface Gate { connected: boolean; arm: ArmCtl | undefined }

/** Why the push and undo buttons are off, or undefined. */
function blocked(host: string, c: RunningConfig, gate: Gate) {
  if (c.push!.why) return c.push!.why;
  if (!gate.connected) return "Connect first.";
  if (!gate.arm?.armed?.hosts.includes(host)) return "Arm this host first (Arm tab).";
  return undefined;
}

/** After a push or an undo: ask sync again 1 s after each answer until the device reports `sha`, for 15 s at most. */
function useNewHash(host: string, sync: SyncState) {
  const [sha, setSha] = useState<string>();
  const [out, setOut] = useState<string>();
  const seen = !!sha && sync.report?.configs[host]?.device_sha256 === sha;
  useEffect(() => {
    if (!sha) return;
    const t = setTimeout(() => (setSha(undefined), setOut(NO_HASH)), WAIT_MS);
    return () => clearTimeout(t);
  }, [sha]);
  useEffect(() => {
    if (!sha) return;
    if (seen) {
      setSha(undefined);
      setOut("The device reports the new hash.");
      return;
    }
    // a fixed 1 s tick would drop every answer that takes longer (useSync keeps only the newest ask)
    const t = setTimeout(() => sync.again?.(), 1000);
    return () => clearTimeout(t);
  }, [sha, seen, sync]);
  return { waiting: !!sha, out, wait: setSha, say: setOut };
}

/** What the person saw when they pressed the button: the request and the confirm text both come from it. */
interface Ask { undo: boolean; c: RunningConfig }

function Confirm({ host, file, ask, blind, yes, no }: { host: string; file: string; ask: Ask; blind?: boolean; yes(): void; no(): void }) {
  const { undo, c } = ask;
  return (
    <div role="group" aria-label={undo ? "Confirm undo" : "Confirm push"}>
      <p className="err">
        {undo
          ? `Undo the last push to ${host}: the config that the push replaced goes back over ${c.push!.path}. The range file ${file} does not change.`
          : `Push to ${host}: ${file} is written over ${c.push!.path}.`}{" "}
        File {short(c.file_sha256)}, device {short(c.device_sha256)}. The device restarts and its write ledger is lost.
      </p>
      {blind && <p className="err">{BLIND_ASK}</p>}
      <p>
        <button className="btn red" onClick={yes}>
          {undo ? `Undo on ${host}` : `Push to ${host}`}
        </button>{" "}
        <button className="btn" autoFocus onClick={no}>
          Cancel
        </button>
      </p>
    </div>
  );
}

/** Push the file to the device, and undo the last push. Its state is one host's: the parent keys the tab by host. */
function Push({ host, file, c, sync, gate, blind }: { host: string; file: string; c: RunningConfig; sync: SyncState; gate: Gate; blind?: boolean }) {
  const [ask, setAsk] = useState<Ask>();
  const [busy, setBusy] = useState(false);
  const after = useNewHash(host, sync);
  if (!c.push) return <p className="sub">{NO_PATH}</p>;
  const why = blocked(host, c, gate);
  const off = !!why || busy || after.waiting;
  const send = async ({ undo, c }: Ask) => {
    setAsk(undefined);
    setBusy(true);
    after.say(undefined);
    try {
      const r = await (undo ? rangeApi.undoPush(host) : rangeApi.push(host, c.file_sha256!));
      if (blind) after.say(BLIND);
      else after.wait(r.sha256);
    } catch (e) {
      // the server ran out of time before the bar did
      if (e instanceof ApiError && e.status === 403) gate.arm?.lost();
      after.say(say(e));
    }
    sync.again?.();
    setBusy(false);
  };
  return (
    <>
      <p>
        {c.state !== "same" && (
          <button className="btn" disabled={off || !c.file_sha256} onClick={() => setAsk({ undo: false, c })}>
            Push config
          </button>
        )}{" "}
        {c.undo && (
          <button className="btn" disabled={off} onClick={() => setAsk({ undo: true, c })}>
            Undo last push
          </button>
        )}
      </p>
      {why && (c.state !== "same" || c.undo) && <p className="sub">{why}</p>}
      {ask && <Confirm host={host} file={file} ask={ask} blind={blind} yes={() => send(ask)} no={() => setAsk(undefined)} />}
      {after.waiting && <p className="sub" role="status">Waiting for the device to report the new hash.</p>}
      {after.out && <p className="sub" role="status">{after.out}</p>}
    </>
  );
}

/** Plain text for a ticket. */
export function syncText(host: string, kinds: Kind[], at: number | undefined, live: boolean, config?: RunningConfig) {
  const head = [summary(host, kinds, config), `${at ? `Checked ${new Date(at).toLocaleTimeString()}, ` : ""}${live ? "with the provider" : "endpoints only"}`];
  const body = kinds.flatMap((k) => {
    const h = helpFor(k.kind);
    const rows = k.items.map((i) => `  ${i.tag ? i.tag + " " : ""}(${said(i)})`);
    return ["", `${h.title} (${k.items.length}, ${k.severity})`, `  What this means: ${h.means}`, `  What to check: ${h.check}`, ...rows];
  });
  const running = config ? ["", "Running config", `  ${runningSays(config)}`, `  ${hashes(config)}`] : [];
  return [...head, ...running, ...body].join("\n");
}

function KindCard({ k }: { k: Kind }) {
  const h = helpFor(k.kind);
  const one = same(k.items);
  const rows: Row[] = k.items.map((i) => ({ tag: i.tag, note: one && i.tag ? undefined : said(i) }));
  return (
    <Card label={h.title}>
      <h3>
        {h.title} ({k.items.length})
      </h3>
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

type TabProps = { host: string; sync: SyncState; file?: string; /** no control endpoint: no hash comes */ blind?: boolean } & Partial<Gate>;

export function SyncTab({ host, sync, file = "", connected = false, arm, blind }: TabProps) {
  const r = sync.report;
  const kinds = r ? kindsOf(r, host) : [];
  const config = r?.configs[host];
  return (
    <>
      <h2>Sync</h2>
      {sync.error && <p className="sub">The sync check failed: {sync.error}</p>}
      {r?.provider_error && <p className="sub">The provider did not answer: {r.provider_error}</p>}
      {r && !r.live && <p className="sub">Connect to compare tags with the provider. Only the endpoints are checked now.</p>}
      {r && (
        <div aria-label="Sync summary" className="sum">
          <p>{summary(host, kinds, config)}</p>
          {sync.at && <p className="sub">Checked {new Date(sync.at).toLocaleTimeString()}</p>}
        </div>
      )}
      <p>
        <button className="btn" onClick={() => sync.again?.()}>
          Check again
        </button>{" "}
        {r && <CopyButton text={syncText(host, kinds, sync.at, r.live, config)} />}
      </p>
      {config && <RunningCard c={config} />}
      {config && <Push host={host} file={file} c={config} sync={sync} gate={{ connected, arm }} blind={blind} />}
      {kinds.map((k) => (
        <KindCard key={k.kind} k={k} />
      ))}
    </>
  );
}
