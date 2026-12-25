import { useEffect, useState } from "react";
import type { HwCheck } from "./api";
import { checkHardware } from "./live";
import { Modal } from "./Modal";
import { say } from "./store";

export const STEPS = ["Warning", "Devices", "Check", "Confirm"] as const;

/** Arming waits for a check that came back (devices that failed it are listed, and are retried by the run). */
export const canConfirm = (check: HwCheck | undefined): boolean => check !== undefined;

/** The four steps that arm Hardware mode: a warning, the devices and what will be written, a read-only check, a confirm. */
export function HardwareDialog({ name, onConfirm, onCancel, check = checkHardware }: { name: string; onConfirm(): void; onCancel(): void; check?(name: string): Promise<HwCheck> }) {
  const [step, setStep] = useState(0);
  const [result, setResult] = useState<HwCheck>();
  const [failure, setFailure] = useState<string>();
  const [round, setRound] = useState(0);

  // the check runs once the warning is read, and again on Re-check
  useEffect(() => {
    if (step === 0) return;
    let live = true;
    setResult(undefined);
    setFailure(undefined);
    check(name).then(
      (r) => live && setResult(r),
      (e) => live && setFailure(say(e)),
    );
    return () => {
      live = false;
    };
  }, [step === 0, round, name]); // eslint-disable-line react-hooks/exhaustive-deps

  const devices = result?.devices ?? [];
  return (
    <Modal label="Hardware mode" className="touch" onClose={onCancel} outside={false} back='header .more > button, header [data-opens="hardware"]'>
      <h2>Hardware mode</h2>
      <ol className="steps" aria-label="Steps">
        {STEPS.map((s, i) => (
          <li key={s} aria-current={i === step ? "step" : undefined} className={i === step ? "on" : ""}>
            {s}
          </li>
        ))}
      </ol>
      <h3>{STEPS[step]}</h3>
      {step === 0 && (
        <p className="err">
          Hardware mode makes this run write to real equipment. Outputs move, motors turn, relays close. Check the wiring and
          keep the area clear. Disarm sets every output to its safe value at once.
        </p>
      )}
      {step === 1 && (
        <>
          {!result && !failure && <p className="sub">Reading the devices…</p>}
          {failure && <p className="err">{failure}</p>}
          {devices.length === 0 && result && <p className="sub">This diagram has no hardware blocks.</p>}
          {devices.map((d) => (
            <div key={d.block} className="dev" aria-label={`Device ${d.block}`}>
              <b>{d.block}</b> <span className="mono">{d.endpoint}</span>
              <div>
                watchdog: {d.watchdog ? "on (outputs rewritten every 200 ms)" : "off"}
              </div>
              <div>
                {d.outputs.length === 0
                  ? "no outputs written"
                  : "outputs: " + d.outputs.map((o) => `${o.port} (safe ${o.safe})`).join(", ")}
              </div>
            </div>
          ))}
        </>
      )}
      {step === 2 && (
        <>
          {!result && !failure && <p className="sub">Checking…</p>}
          {failure && <p className="err">Check failed: {failure}</p>}
          {devices.map((d) => (
            <div key={d.block} className="dev" aria-label={`Check ${d.block}`}>
              <b>{d.block}</b>{" "}
              {d.ok ? <span className={d.note ? "rolepill" : "pill ok"}>{d.note ?? "answered"}</span> : <span className="pill warn">{d.note ?? "no answer"}</span>}
              {!d.ok && <div className="err">{d.error ?? "no answer"}</div>}
              {d.ok && <div className="mono">{d.inputs.map((i) => `${i.port}=${i.value}`).join("  ")}</div>}
            </div>
          ))}
          <button className="btn" onClick={() => setRound(round + 1)}>
            Re-check
          </button>
        </>
      )}
      {step === 3 && (
        <p>
          {devices.some((d) => !d.ok)
            ? "Some devices failed the check; the run connects to them as they come up and writes then. "
            : ""}
          Arm: the run starts with its outputs live, and a banner stays up until you Disarm or stop.
        </p>
      )}
      <div className="acts">
        <button className="btn" onClick={onCancel}>
          Cancel
        </button>
        {step > 0 && (
          <button className="btn" onClick={() => setStep(step - 1)}>
            Back
          </button>
        )}
        {step < STEPS.length - 1 && (
          <button className="btn pri" onClick={() => setStep(step + 1)}>
            Next
          </button>
        )}
        {step === STEPS.length - 1 && (
          <button className="btn red" disabled={!canConfirm(result)} onClick={onConfirm}>
            Confirm
          </button>
        )}
      </div>
    </Modal>
  );
}

/** The Hardware mode switch: off by default; turning it on asks first (`HardwareAsk`). */
export function HardwareToggle({ on, onChange, onAsk }: { on: boolean; onChange(on: boolean): void; onAsk(): void }) {
  return (
    <button className={on ? "btn red" : "btn"} data-opens="hardware" aria-pressed={on} onClick={() => (on ? onChange(false) : onAsk())}>
      Hardware mode
    </button>
  );
}

/** The dialog the switch asks through; Cancel leaves it off. The app holds it open: the header remounts the switch when it folds or unfolds. */
export function HardwareAsk({ name, onChange, onClose, check }: { name: string; onChange(on: boolean): void; onClose(): void; check?(name: string): Promise<HwCheck> }) {
  return (
    <HardwareDialog
      name={name}
      check={check}
      onCancel={onClose}
      onConfirm={() => {
        onClose();
        onChange(true);
      }}
    />
  );
}
