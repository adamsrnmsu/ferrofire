import { useEffect, useRef, useState, type KeyboardEvent } from "react";
import { Modal } from "./Modal";
import { say } from "./store";
import { rangeApi } from "./rangeApi";
import type { Armed } from "./rangeStore";

/** The read-only test of each host: arming waits for every ladder to pass. A host in `push` has a push path: a config that
 *  broke its device fails `reach` and `control`, and only an arm can fix that, so those two give warnings, not a refusal. */
export async function checkHosts(hosts: string[], push: string[] = []): Promise<string[]> {
  const warn: string[] = [];
  for (const h of hosts) {
    const r = await rangeApi.test(h);
    if (r.ok) continue;
    const bad = r.steps.filter((s) => !s.ok);
    const blocks = bad.find((s) => !push.includes(h) || (s.step !== "reach" && s.step !== "control"));
    if (blocks || !bad.length) throw new Error(`${h} failed the test: ${blocks?.detail ?? "no detail"}`);
    warn.push(...bad.map((s) => `${h}: ${s.title}: ${s.detail}`));
  }
  return warn;
}

/** Tab stays inside the dialog: from the last control it goes to the first, and back. The browser would let it out to its own bar. */
function trap(e: KeyboardEvent<HTMLElement>) {
  if (e.key !== "Tab") return;
  const all = [...e.currentTarget.querySelectorAll<HTMLElement>("input:not(:disabled), button:not(:disabled)")];
  const [first, last] = [all[0]!, all[all.length - 1]!];
  const edge = e.shiftKey ? first : last;
  if (document.activeElement !== edge) return;
  e.preventDefault();
  (e.shiftKey ? last : first).focus();
}

interface Props {
  range: string;
  hosts: string[];
  initial: string[];
  onArm(minutes: number, hosts: string[], ack: string): Promise<void>;
  onCancel(): void;
  /** hosts with a push path */
  push?: string[];
  /** the value that goes out once `host` is armed */
  then?: { host: string; tag: string; value: number };
  check?(hosts: string[], push: string[]): Promise<string[] | void>;
}

/** Arm range writes (a value for a tag, the test of the path, the config push): warning, scope, a read-only check, and a button that names the range and the time. */
export function RangeArmDialog({ range, hosts, initial, onArm, onCancel, push = [], then, check = checkHosts }: Props) {
  const [scope, setScope] = useState(initial);
  const [minutes, setMinutes] = useState("5");
  const [round, setRound] = useState(0);
  const [checked, setChecked] = useState<string>();
  const [failure, setFailure] = useState<string>();
  const [warnings, setWarnings] = useState<string[]>([]);
  const [err, setErr] = useState<string>();
  const box = useRef<HTMLDivElement>(null);
  // the browser gives the first focus to the box, which can take it too: move it to the first control
  useEffect(() => box.current?.querySelector<HTMLElement>("input")?.focus(), []);
  // a focused button that turns disabled drops the focus to the page (or keeps a dead focus): take it back into the dialog
  useEffect(() => {
    const at = document.activeElement as HTMLButtonElement | null;
    if (!box.current?.contains(at) || at?.disabled) box.current?.focus();
  });
  const key = scope.join(",");
  const m = Number(minutes);
  // without its host in the scope the value cannot go
  const sends = then && scope.includes(then.host) ? then : undefined;
  const ready = checked === key && scope.length > 0 && minutes !== "" && Number.isInteger(m) && m >= 1 && m <= 15;
  // the check only reads, so it runs by itself: at the start, for each new choice of hosts, and on Check again
  useEffect(() => {
    setChecked(undefined);
    setFailure(undefined);
    setWarnings([]);
    if (!scope.length) return;
    let live = true;
    check(scope, push).then(
      (w) => live && (setWarnings(w ?? []), setChecked(key)),
      (e) => live && setFailure(say(e)),
    );
    return () => void (live = false);
  }, [key, round]); // eslint-disable-line react-hooks/exhaustive-deps
  return (
    <Modal label="Arm range writes" onClose={onCancel} outside={false}>
      <div ref={box} tabIndex={-1} onKeyDown={trap}>
        <h2>Arm range writes</h2>
        {sends && (
          <p>
            To send{" "}
            <b className="mono">
              {sends.tag} = {sends.value}
            </b>
            , arm {sends.host} first. Studio sends it as soon as it is armed.
          </p>
        )}
        <p className="err">
          Armed, Studio can write to the hosts you pick, and each write goes to the real range. It can send a value that you type for a tag, and
          it can test the path with the value that the tag has now. On a host with a push path it can also push the config file and undo that
          push: the device then restarts with other settings. Arming lasts at most 15 minutes and every step goes in the audit file.
        </p>
        <fieldset>
          <legend>Hosts</legend>
          {hosts.map((x) => (
            <label key={x}>
              <input
                type="checkbox"
                aria-label={`Arm ${x}`}
                checked={scope.includes(x)}
                onChange={(e) => setScope(e.target.checked ? [...scope, x] : scope.filter((y) => y !== x))}
              />{" "}
              {x}{" "}
            </label>
          ))}
        </fieldset>
        <label>
          Minutes (1 to 15){" "}
          <input aria-label="Minutes" type="number" min={1} max={15} value={minutes} onChange={(e) => setMinutes(e.target.value)} />
        </label>
        <p role="status">
          {!scope.length ? "Choose a host first." : checked === key ? <span className="pill ok">check passed</span> : !failure && `Checking ${scope.join(", ")}. This only reads.`}
        </p>
        {checked === key && warnings.length > 0 && (
          <div role="alert">
            <p className="err">These checks failed. They do not block Arm, because the host has a push path.</p>
            <ul>
              {warnings.map((w) => (
                <li key={w}>{w}</li>
              ))}
            </ul>
          </div>
        )}
        {failure && (
          <p className="err">
            Check failed: {failure}{" "}
            <button className="btn" onClick={() => setRound(round + 1)}>
              Check again
            </button>
          </p>
        )}
        {err && <p className="err">{err}</p>}
        <div className="acts">
          <button className="btn" onClick={onCancel}>
            Cancel
          </button>
          <button className="btn red" disabled={!ready} onClick={() => onArm(m, scope, range).catch((e) => setErr(say(e)))}>
            Arm {range} for {minutes || "?"} min{sends && " and send"}
          </button>
        </div>
      </div>
    </Modal>
  );
}

const clock = (ms: number) => `${Math.floor(ms / 60_000)}:${String(Math.floor(ms / 1000) % 60).padStart(2, "0")}`;

/** The red bar while Studio is armed: scope, countdown, Disarm. The countdown ends it. */
export function RangeArmBar({ armed, onDisarm, onExpire }: { armed: Armed; onDisarm(): void; onExpire(): void }) {
  const [now, setNow] = useState(Date.now());
  const left = Math.max(0, armed.endsAt - now);
  useEffect(() => {
    const t = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(t);
  }, []);
  useEffect(() => {
    if (left === 0) onExpire();
  }, [left === 0]); // eslint-disable-line react-hooks/exhaustive-deps
  return (
    <div className="hwbar" role="status" aria-label="Range writes armed">
      <span>RANGE WRITES ARMED</span>
      <span className="mono">{armed.hosts.join(", ")}</span>
      <span className="mono">{clock(left)}</span>
      <button className="btn" onClick={onDisarm}>
        Disarm
      </button>
    </div>
  );
}
