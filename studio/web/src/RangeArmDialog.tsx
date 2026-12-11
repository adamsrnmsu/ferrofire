import { useEffect, useRef, useState, type KeyboardEvent } from "react";
import { say } from "./store";
import { rangeApi } from "./rangeApi";
import type { Armed } from "./rangeStore";

/** The read-only test of each host: arming waits for every ladder to pass. */
export async function checkHosts(hosts: string[]): Promise<void> {
  for (const h of hosts) {
    const r = await rangeApi.test(h);
    if (!r.ok) throw new Error(`${h} failed the test: ${r.steps.find((s) => !s.ok)?.detail ?? "no detail"}`);
  }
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
  check?(hosts: string[]): Promise<void>;
}

/** Arm the same-value test: warning, scope, a read-only check, and the name of the range typed by the person. */
export function RangeArmDialog({ range, hosts, initial, onArm, onCancel, check = checkHosts }: Props) {
  const [scope, setScope] = useState(initial);
  const [minutes, setMinutes] = useState("5");
  const [name, setName] = useState("");
  const [checked, setChecked] = useState<string>();
  const [failure, setFailure] = useState<string>();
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
    check(scope).then(
      () => setChecked(key),
      (e) => (setChecked(undefined), setFailure(say(e))),
    );
  };
  return (
    <div className="scrim">
      <div ref={box} tabIndex={-1} className="dialog" role="dialog" aria-modal="true" aria-label="Arm range writes" onKeyDown={(e) => trap(e, onCancel)}>
        <h3>Arm range writes</h3>
        <p className="err">
          Armed, Studio can send one kind of write: the same value that a tag has now, to a tag of the hosts you pick. The process should not
          change. It still goes to the real provider. Arming lasts at most 15 minutes and every step goes in the audit file.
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
