import { Card, CopyButton, HelpText, StatusMark, TagRows } from "./rangeCards";
import type { TestHop, TestResult, TestStep } from "./rangeApi";
import { helpFor, plural } from "./rangeHelp";

export type Run = { result: TestResult } | { error: string } | "running";

const HOP_WORD: Record<TestHop["status"], string> = { ok: "ok", refused: "refused", timeout: "timed out", unreachable: "unreachable" };
const MARK = { pass: "pass", fail: "fail", not_run: "notrun" } as const;

/** The one sentence on top: how many checks passed and the first problem. */
export function headline(steps: TestStep[]) {
  const pass = steps.filter((s) => s.status === "pass").length;
  const first = steps.find((s) => s.status === "fail");
  const problem = first ? ` The main problem: ${first.kind ? helpFor(first.kind).title.toLowerCase() : first.summary}.` : "";
  return `${pass} of ${steps.length} checks passed.${problem}`;
}

const total = (steps: TestStep[]) => steps.reduce((a, s) => a + s.ms, 0);

/** Plain text for a ticket. */
function testText(host: string, steps: TestStep[]) {
  const lines = [`Test of ${host}`, headline(steps), `Run time ${total(steps)} ms`];
  for (const s of steps) {
    lines.push("", `${s.title}: ${s.status === "not_run" ? "Not run" : s.status === "pass" ? "Pass" : "Fail"}${s.endpoint ? ` (${s.endpoint})` : ""}, ${s.ms} ms`, `  ${s.status === "not_run" ? "Not run: " : ""}${s.summary}`);
    for (const h of s.endpoints) lines.push(`  ${h.endpoint}: ${HOP_WORD[h.status]}, ${h.ms} ms`);
    if (s.kind && s.status === "fail") {
      const h = helpFor(s.kind);
      lines.push(`  ${h.title}`, `  What this means: ${h.means}`, `  What to check: ${h.check}`);
    }
    for (const i of s.items) lines.push(`  ${i.tag}: ${i.error}`);
  }
  return lines.join("\n");
}

function Endpoints({ hops }: { hops: TestHop[] }) {
  return (
    <ul aria-label="Endpoints" className="hops">
      {hops.map((h) => (
        <li key={h.endpoint}>
          <code>{h.endpoint}</code> <span className={h.status === "ok" ? "mark pass" : "mark fail"}>{HOP_WORD[h.status]}</span> <span className="sub">{h.ms} ms</span>
        </li>
      ))}
    </ul>
  );
}

function StepCard({ s, onSync }: { s: TestStep; onSync(): void }) {
  return (
    <Card label={s.title}>
      <h3>{s.title}</h3>
      <p>
        <StatusMark mark={MARK[s.status]} />
        {s.status !== "not_run" && <span className="sub"> · {s.ms} ms</span>}
      </p>
      {s.endpoint && (
        <p className="sub">
          Endpoint: <code>{s.endpoint}</code>
        </p>
      )}
      {!(s.status === "fail" && s.endpoints.length > 0) && <p>{s.status === "not_run" ? `Not run: ${s.summary}.` : s.summary}</p>}
      {s.endpoints.length > 0 && <Endpoints hops={s.endpoints} />}
      {s.status === "fail" && s.kind && (
        <>
          <p className="why">{helpFor(s.kind).title}</p>
          <HelpText kind={s.kind} />
        </>
      )}
      {s.items.length > 0 && <TagRows flat={s.step === "poll"} rows={s.items.map((i) => ({ tag: i.tag, note: i.error }))} />}
      {s.kind === "missing_on_provider" && (
        <button className="btn" onClick={onSync}>
          Open the Sync tab
        </button>
      )}
    </Card>
  );
}

/** One result for each host. Every step shows, in run order, also after a failure. */
export function TestTab({ host, connected, runs, run, onSync, iec }: { host: string; connected: boolean; runs: Record<string, Run>; run(): void; onSync(): void; iec?: { on: boolean; set(on: boolean): void } }) {
  const r = runs[host];
  const steps = r && r !== "running" && "result" in r ? r.result.steps : [];
  return (
    <>
      <h2>Test</h2>
      <p className="sub">Read-only: connect, query, read every tag and ask the device for its status. Nothing is written.</p>
      <p className="sub">The test also reads each DNP3 and BACnet port as a master. A device with room for one master may refuse this session or drop its other master.</p>
      {iec && (
        <>
          <label>
            <input type="checkbox" checked={iec.on} onChange={(e) => iec.set(e.target.checked)} /> Also poll IEC 104
          </label>
          <p className="sub">The other IEC 104 master stays connected, but can stop getting periodic reports until it connects again.</p>
        </>
      )}
      {!connected && <p className="sub">Connect first: Studio opens no socket before that.</p>}
      <p>
        <button className="btn pri" disabled={!connected || r === "running"} onClick={run}>
          {steps.length > 0 ? "Run again" : "Run test"}
        </button>{" "}
        {steps.length > 0 && <CopyButton text={testText(host, steps)} />}
      </p>
      {r === "running" && <p role="status" className="sub">Running the test.</p>}
      {r && r !== "running" && "error" in r && <p className="sub">The test did not run: {r.error}</p>}
      {steps.length > 0 && (
        <>
          <div aria-label="Test summary" className="sum">
            <p>{headline(steps)}</p>
            <p className="sub">
              {plural(steps.length, "step")} · {total(steps)} ms
            </p>
          </div>
          {steps.map((s) => (
            <StepCard key={`${s.step} ${s.endpoint}`} s={s} onSync={onSync} />
          ))}
        </>
      )}
    </>
  );
}
