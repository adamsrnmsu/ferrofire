import { act, createElement, useState } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { HwCheck } from "./api";
import { canConfirm, HardwareAsk, HardwareDialog, HardwareToggle, STEPS } from "./HardwareDialog";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const t4: HwCheck = {
  devices: [
    { block: "t", endpoint: "127.0.0.1:5020", ok: true, outputs: [{ port: "dac0", safe: 0 }], watchdog: false, inputs: [{ port: "ain0", value: 1.5 }] },
    { block: "u", endpoint: "127.0.0.1:5021", ok: false, error: "connection refused", outputs: [{ port: "pwm1", safe: 0.25 }], watchdog: true, inputs: [] },
  ],
};

let host: HTMLElement;
let root: ReturnType<typeof createRoot>;
beforeEach(() => {
  host = document.createElement("div");
  document.body.append(host);
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
});

const render = (el: ReturnType<typeof createElement>) => act(async () => root.render(el));
const button = (label: string) => [...host.querySelectorAll("button")].find((b) => b.textContent === label) as HTMLButtonElement;
const click = (label: string) => act(async () => button(label).click());
const heading = () => host.querySelector("h3")?.textContent;

/** The button and its dialog as the app wires them: the app holds whether the dialog is open. */
function Switch({ on, onChange }: { on: boolean; onChange(on: boolean): void }) {
  const [asking, setAsking] = useState(false);
  return createElement(
    "div",
    null,
    createElement(HardwareToggle, { on, onChange, onAsk: () => setAsking(true) }),
    asking && createElement(HardwareAsk, { name: "d", check: async () => t4, onChange, onClose: () => setAsking(false) }),
  );
}

describe("HardwareDialog", () => {
  it("walks four steps in order, each saying what the operator needs", async () => {
    expect(STEPS).toEqual(["Warning", "Devices", "Check", "Confirm"]);
    const check = vi.fn(async () => t4);
    await render(createElement(HardwareDialog, { name: "d", onConfirm() {}, onCancel() {}, check }));
    expect(heading()).toBe("Warning");
    expect(host.textContent).toContain("real equipment");
    expect(check).not.toHaveBeenCalled(); // reading the warning comes first
    await click("Next");
    expect(heading()).toBe("Devices");
    expect(check).toHaveBeenCalledWith("d");
    const t = host.querySelector('[aria-label="Device t"]')!.textContent!;
    expect(t).toContain("127.0.0.1:5020");
    expect(t).toContain("dac0 (safe 0)");
    expect(t).toContain("watchdog: off");
    const u = host.querySelector('[aria-label="Device u"]')!.textContent!;
    expect(u).toContain("pwm1 (safe 0.25)");
    expect(u).toContain("watchdog: on");
    await click("Next");
    expect(heading()).toBe("Check");
    expect(host.querySelector('[aria-label="Check t"]')!.textContent).toContain("ain0=1.5");
    const bad = host.querySelector('[aria-label="Check u"]')!.textContent!;
    expect(bad).toContain("no answer");
    expect(bad).toContain("connection refused");
    await click("Next");
    expect(heading()).toBe("Confirm");
    expect(button("Confirm")).toBeDefined();
    expect(button("Next")).toBeUndefined();
    await click("Back");
    expect(heading()).toBe("Check");
    expect(check).toHaveBeenCalledTimes(1);
    await click("Re-check");
    expect(check).toHaveBeenCalledTimes(2);
  });

  it("keeps Confirm disabled until the check has run, and fires it once it has", async () => {
    expect(canConfirm(undefined)).toBe(false);
    expect(canConfirm({ devices: [] })).toBe(true);
    let answer!: (r: HwCheck) => void;
    const check = () => new Promise<HwCheck>((r) => (answer = r));
    const onConfirm = vi.fn();
    await render(createElement(HardwareDialog, { name: "d", onConfirm, onCancel() {}, check }));
    await click("Next");
    await click("Next");
    await click("Next");
    expect(button("Confirm").disabled).toBe(true);
    await click("Confirm");
    expect(onConfirm).not.toHaveBeenCalled();
    await act(async () => answer(t4));
    expect(button("Confirm").disabled).toBe(false);
    expect(host.textContent).toContain("failed the check");
    await click("Confirm");
    expect(onConfirm).toHaveBeenCalledTimes(1);
  });

  it("a check that fails outright leaves Confirm disabled and says why", async () => {
    const check = async (): Promise<HwCheck> => {
      throw new Error("boom");
    };
    await render(createElement(HardwareDialog, { name: "d", onConfirm() {}, onCancel() {}, check }));
    await click("Next");
    await click("Next");
    expect(host.textContent).toContain("Check failed");
    await click("Next");
    expect(button("Confirm").disabled).toBe(true);
  });
});

describe("HardwareDialog with a SEL AMS", () => {
  it("shows the check's note in place of answered", async () => {
    const ams = { block: "src", endpoint: "/dev/ttyUSB0", ok: true, note: "port opened, AMS not asked", outputs: [], watchdog: false, inputs: [] };
    await render(createElement(HardwareDialog, { name: "d", onConfirm() {}, onCancel() {}, check: async () => ({ devices: [ams] }) }));
    await click("Next");
    await click("Next");
    const row = host.querySelector('[aria-label="Check src"]')!.textContent!;
    expect(row).toContain("port opened, AMS not asked");
    expect(row).not.toContain("answered");
  });

  it("does not say no answer when the port did not open", async () => {
    const ams = { block: "src", endpoint: "/dev/ttyUSB0", ok: false, note: "port not opened", error: "no such device", outputs: [], watchdog: false, inputs: [] };
    await render(createElement(HardwareDialog, { name: "d", onConfirm() {}, onCancel() {}, check: async () => ({ devices: [ams] }) }));
    await click("Next");
    await click("Next");
    const row = host.querySelector('[aria-label="Check src"]')!.textContent!;
    expect(row).toContain("port not opened");
    expect(row).toContain("no such device");
    expect(row).not.toContain("no answer");
  });
});

describe("HardwareToggle", () => {
  it("Cancel leaves the toggle off, Confirm turns it on, and the button turns it off", async () => {
    const changes: boolean[] = [];
    const props = { onChange: (v: boolean) => changes.push(v) };
    await render(createElement(Switch, { ...props, on: false }));
    expect(button("Hardware mode").getAttribute("aria-pressed")).toBe("false");
    expect(host.querySelector('[role="dialog"]')).toBeNull();
    await click("Hardware mode");
    expect(host.querySelector('[role="dialog"]')).not.toBeNull();
    await click("Cancel");
    expect(host.querySelector('[role="dialog"]')).toBeNull();
    expect(changes).toEqual([]);
    await click("Hardware mode");
    for (let i = 0; i < 3; i++) await click("Next");
    await click("Confirm");
    expect(changes).toEqual([true]);
    expect(host.querySelector('[role="dialog"]')).toBeNull();
    await render(createElement(Switch, { ...props, on: true }));
    expect(button("Hardware mode").getAttribute("aria-pressed")).toBe("true");
    await click("Hardware mode");
    expect(changes).toEqual([true, false]);
  });
});
