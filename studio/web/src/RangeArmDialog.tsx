import { useEffect, useRef, useState, type KeyboardEvent } from "react";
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

/** Escape cancels, and Tab stays inside the dialog: from the last control it goes to the first, and back. */
function trap(e: KeyboardEvent<HTMLElement>, cancel: () => void) {
  if (e.key === "Escape") return cancel();
  if (e.key !== "Tab") return;
  const all = [...e.currentTarget.querySelectorAll<HTMLElement>("input:not(:disabled), button:not(:disabled)")];
  const [first, last] = [all[0]!, all[all.length - 1]!];
  const edge = e.shiftKey ? first : last;
  if (document.activeElement !== edge) return;
  e.preventDefault();
  (e.shiftKey ? last : first).focus();
}

/** Make the page behind `el` inert: every sibling of `el` and of each of its parents. Returns the undo. */
function inertOthers(el: HTMLElement): () => void {
  const done: Element[] = [];
  for (let n = el; n.parentElement && n !== document.body; n = n.parentElement)
    for (const s of n.parentElement.children) if (s !== n && !s.hasAttribute("inert")) done.push(s);
  done.forEach((s) => s.setAttribute("inert", ""));
  return () => done.forEach((s) => s.removeAttribute("inert"));
}

interface Props {
  range: string;
  hosts: string[];
  initial: string[];
  onArm(minutes: number, hosts: string[], ack: string): Promise<void>;
  onCancel(): void;
  /** hosts with a push path */
  push?: string[];
  check?(hosts: string[], push: string[]): Promise<string[] | void>;
}

/** Arm range writes (same-value test, config push): warning, scope, a read-only check, and the name of the range typed by the person. */
export function RangeArmDialog({ range, hosts, initial, onArm, onCancel, push = [], check = checkHosts }: Props) {
  const [scope, setScope] = useState(initial);
  const [minutes, setMinutes] = useState("5");
  const [name, setName] = useState("");
  const [checked, setChecked] = useState<string>();
  const [failure, setFailure] = useState<string>();
  const [warnings, setWarnings] = useState<string[]>([]);
  const [err, setErr] = useState<string>();
  const box = useRef<HTMLDivElement>(null);
  // the page behind is inert while the dialog is open; this cleanup runs before the focus one, so the opener can take focus
  useEffect(() => inertOthers(box.current!.parentElement!), []);
  // focus goes into the dialog, and back to the button that opened it
  useEffect(() => {
    const opener = document.activeElement as HTMLElement | null;
    box.current?.querySelector<HTMLElement>("input")?.focus();
    return () => opener?.focus();
  }, []);
  // a focused button that turns disabled drops the focus to the page (or keeps a dead focus): take it back into the dialog
  useEffect(() => {
    const at = document.activeElement as HTMLButtonElement | null;
    if (!box.current?.contains(at) || at?.disabled) box.current?.focus();
  });
  const key = scope.join(",");
  const m = Number(minutes);
  const ready = checked === key && scope.length > 0 && name === range && minutes !== "" && Number.isInteger(m) && m >= 1 && m <= 15;
  const run = () => {
    setFailure(undefined);
    setWarnings([]);
    check(scope, push).then(
      (w) => (setWarnings(w ?? []), setChecked(key)),
      (e) => (setChecked(undefined), setFailure(say(e))),
    );
  };
  return (
    <div className="scrim">
      <div ref={box} tabIndex={-1} className="dialog" role="dialog" aria-modal="true" aria-label="Arm range writes" onKeyDown={(e) => trap(e, onCancel)}>
        <h2>Arm range writes</h2>
        <p className="err">
          Armed, Studio can write to the hosts you pick in two ways. It can send the same value that a tag has now back to that tag: the process
          should not change, but it still goes to the real provider. On a host with a push path it can also push the config file and undo that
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
        <p>
          <button className="btn" disabled={scope.length === 0} onClick={run}>
            Check
          </button>{" "}
          {checked === key && <span className="pill ok">check passed</span>}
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
        {failure && <p className="err">Check failed: {failure}</p>}
        <label>
          Type the range name, {range}, to confirm <input aria-label="Type the range name" value={name} onChange={(e) => setName(e.target.value)} />
        </label>
        {err && <p className="err">{err}</p>}
        <div className="acts">
          <button className="btn" onClick={onCancel}>
            Cancel
          </button>
          <button className="btn red" disabled={!ready} onClick={() => onArm(m, scope, name).catch((e) => setErr(say(e)))}>
            Arm
          </button>
        </div>
      </div>
    </div>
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
