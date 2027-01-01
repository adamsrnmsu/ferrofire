import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiError } from "./api";
import soap from "./fixtures/soapRange.json";
import { RangeArmBar, RangeArmDialog, checkHosts } from "./RangeArmDialog";
import { RangePanel } from "./RangePanel";
import type { Range } from "./rangeApi";
import { emitRange, rangeInitial, rangeReducer, useArm, type ArmCtl } from "./rangeStore";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
const h = vi.hoisted(() => ({ api: vi.fn() }));
vi.mock("./api", async (orig) => ({ ...(await orig<typeof import("./api")>()), api: h.api }));

const range = soap as unknown as Range;
const on = rangeReducer(rangeReducer(rangeInitial, { type: "loaded", range }), { type: "connected", on: true });
let host: HTMLElement;
let root: ReturnType<typeof createRoot>;
const draw = (el: ReturnType<typeof createElement>) => act(async () => root.render(el));
const click = (el: Element) => act(async () => el.dispatchEvent(new MouseEvent("click", { bubbles: true })));
/** the Arm button of the dialog, with the first number of minutes */
const ARM = "Arm soap for 5 min";
const btn = (label: string) => [...host.querySelectorAll("button")].find((b) => b.textContent === label)!;
const type = (label: string, v: string) =>
  act(async () => {
    const i = host.querySelector(`[aria-label="${label}"]`) as HTMLInputElement;
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(i, v);
    i.dispatchEvent(new Event("input", { bubbles: true }));
  });
beforeEach(() => {
  h.api.mockReset();
  vi.useRealTimers();
  host = document.createElement("div");
  root = createRoot(host);
});
afterEach(async () => act(() => root.unmount()));

describe("RangeArmDialog", () => {
  const mk = (o: Record<string, unknown> = {}) => ({ range: "soap", hosts: ["rtu-1", "rtu-2"], initial: ["rtu-1"], onArm: vi.fn().mockResolvedValue(undefined), onCancel: vi.fn(), check: vi.fn().mockResolvedValue(undefined), ...o });
  const open = (o = {}) => draw(createElement(RangeArmDialog, mk(o) as never));
  it("has a dialog with a warning", async () => {
    await open();
    expect(host.querySelector("[role=dialog][aria-label='Arm range writes']")).not.toBeNull();
    expect(host.textContent).toContain("a value that you type for a tag");
  });
  it("checks by itself when it opens, says so, and turns Arm on when the check passed", async () => {
    let pass!: () => void;
    const check = vi.fn(() => new Promise<void>((r) => (pass = r)));
    await open({ check });
    expect(check).toHaveBeenCalledWith(["rtu-1"], []);
    expect(host.textContent).toContain("Checking rtu-1");
    expect(btn(ARM).disabled).toBe(true);
    await act(async () => pass());
    expect(host.textContent).toContain("check passed");
    expect(btn(ARM).disabled).toBe(false);
    expect(host.querySelectorAll("input:not([type=checkbox]):not([type=number])")).toHaveLength(0); // no name to type
  });
  it("a failed check blocks arming and shows why", async () => {
    const check = vi.fn().mockRejectedValueOnce(new Error("rtu-1 did not answer")).mockResolvedValue(undefined);
    await open({ check });
    expect(host.textContent).toContain("rtu-1 did not answer");
    expect(btn(ARM).disabled).toBe(true);
    await click(btn("Check again"));
    expect(host.textContent).not.toContain("rtu-1 did not answer");
    expect(btn(ARM).disabled).toBe(false);
  });
  it("a new scope starts a new check, and the answer to the old one does not count", async () => {
    const done: (() => void)[] = [];
    const check = vi.fn(() => new Promise<void>((r) => void done.push(r)));
    await open({ check });
    await click(host.querySelector("input[type=checkbox][aria-label='Arm rtu-2']")!);
    expect(check).toHaveBeenLastCalledWith(["rtu-1", "rtu-2"], []);
    await act(async () => done[0]!());
    expect(btn(ARM).disabled).toBe(true);
    await act(async () => done[1]!());
    expect(btn(ARM).disabled).toBe(false);
  });
  it("arms the chosen hosts for the chosen minutes", async () => {
    const o = mk();
    await draw(createElement(RangeArmDialog, o as never));
    await type("Minutes", "7");
    await click(btn("Arm soap for 7 min"));
    expect(o.onArm).toHaveBeenCalledWith(7, ["rtu-1"], "soap");
  });
  it("minutes outside 1 to 15 do not arm, and no host does not arm", async () => {
    await open();
    for (const m of ["0", "16", ""]) {
      await type("Minutes", m);
      expect(btn(`Arm soap for ${m || "?"} min`).disabled).toBe(true);
    }
    await type("Minutes", "15");
    expect(btn("Arm soap for 15 min").disabled).toBe(false);
    await click(host.querySelector("input[type=checkbox][aria-label='Arm rtu-1']")!);
    expect(host.textContent).toContain("Choose a host first.");
    expect(btn("Arm soap for 15 min").disabled).toBe(true);
  });
  it("shows the refusal of the server", async () => {
    await open({ onArm: vi.fn().mockRejectedValue(new ApiError(422, "the audit line failed")) });
    await click(btn(ARM));
    expect(host.textContent).toContain("the audit line failed");
  });
  it("Cancel closes", async () => {
    const o = mk();
    await draw(createElement(RangeArmDialog, o as never));
    await click(btn("Cancel"));
    expect(o.onCancel).toHaveBeenCalled();
  });
});

describe("RangeArmDialog keyboard", () => {
  const mk = (o: Record<string, unknown> = {}) => ({ range: "soap", hosts: ["rtu-1", "rtu-2"], initial: ["rtu-1"], onArm: vi.fn().mockResolvedValue(undefined), onCancel: vi.fn(), check: vi.fn().mockResolvedValue(undefined), ...o });
  const keydown = (el: Element, key: string, shiftKey = false) => act(async () => void el.dispatchEvent(new KeyboardEvent("keydown", { key, shiftKey, bubbles: true, cancelable: true })));
  beforeEach(() => document.body.appendChild(host));
  afterEach(() => host.remove());
  it("is modal, takes focus on open and Escape cancels", async () => {
    const o = mk();
    await draw(createElement(RangeArmDialog, o as never));
    expect(document.activeElement).toBe(host.querySelector("input[type=checkbox]"));
    await act(async () => void host.querySelector("dialog")!.dispatchEvent(new Event("cancel", { cancelable: true }))); // what Escape sends
    expect(o.onCancel).toHaveBeenCalled();
  });
  it("Tab from the last control goes to the first, and Shift+Tab from the first to the last", async () => {
    await draw(createElement(RangeArmDialog, mk() as never));
    const first = host.querySelector<HTMLElement>("input[type=checkbox]")!;
    const last = btn(ARM); // the check passed, so Arm is the last control
    last.focus();
    await keydown(last, "Tab");
    expect(document.activeElement).toBe(first);
    await keydown(first, "Tab", true);
    expect(document.activeElement).toBe(last);
    const ev = new KeyboardEvent("keydown", { key: "Tab", bubbles: true, cancelable: true });
    const mid = host.querySelectorAll<HTMLElement>("input[type=checkbox]")[1]!;
    mid.focus();
    mid.dispatchEvent(ev);
    expect(ev.defaultPrevented).toBe(false); // a Tab in the middle is the browser's
    const other = new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true });
    last.focus();
    last.dispatchEvent(other);
    expect(other.defaultPrevented).toBe(false); // only Tab is held in
  });
  it("a focused button that turns disabled gives the focus to the dialog", async () => {
    await draw(createElement(RangeArmDialog, mk() as never));
    btn(ARM).focus();
    await act(async () => void host.querySelector<HTMLInputElement>("input[type=checkbox]")!.click()); // no host: Arm turns off
    expect(btn(ARM).disabled).toBe(true);
    expect(document.activeElement).not.toBe(btn(ARM));
    expect(host.querySelector("[role=dialog]")!.contains(document.activeElement)).toBe(true);
  });
  it("focus goes back to the button that opened it", async () => {
    const opener = document.createElement("button");
    document.body.appendChild(opener);
    opener.focus();
    await draw(createElement(RangeArmDialog, mk() as never));
    expect(document.activeElement).not.toBe(opener);
    await act(async () => root.render(createElement("div")));
    expect(document.activeElement).toBe(opener);
    opener.remove();
  });
});

describe("RangeArmBar", () => {
  afterEach(() => vi.useRealTimers());
  it("shows the warning, the countdown and Disarm", async () => {
    vi.useFakeTimers();
    const onDisarm = vi.fn();
    await draw(createElement(RangeArmBar, { armed: { hosts: ["rtu-1"], endsAt: Date.now() + 90_000 }, onDisarm, onExpire: () => {} }));
    expect(host.textContent).toContain("RANGE WRITES ARMED");
    expect(host.textContent).toContain("1:30");
    expect(host.textContent).toContain("rtu-1");
    await act(async () => void vi.advanceTimersByTime(2000));
    expect(host.textContent).toContain("1:28");
    await click(btn("Disarm"));
    expect(onDisarm).toHaveBeenCalled();
  });
  it("calls onExpire when the time is up", async () => {
    vi.useFakeTimers();
    const onExpire = vi.fn();
    await draw(createElement(RangeArmBar, { armed: { hosts: ["rtu-1"], endsAt: Date.now() + 3000 }, onDisarm: () => {}, onExpire }));
    await act(async () => void vi.advanceTimersByTime(3500));
    expect(onExpire).toHaveBeenCalled();
  });
});

describe("useArm", () => {
  let a: ArmCtl;
  const P = () => ((a = useArm()), null);
  it("arm posts and sets the record, disarm and lost clear it", async () => {
    h.api.mockResolvedValue({});
    await draw(createElement(P));
    await act(async () => a.arm(5, ["rtu-1"], "soap", 42));
    expect(h.api).toHaveBeenCalledWith("POST", "/api/range/arm", { minutes: 5, ack: "soap", hosts: ["rtu-1"], range_id: 42 });
    expect(a.armed!.hosts).toEqual(["rtu-1"]);
    await act(async () => a.disarm());
    expect(h.api).toHaveBeenCalledWith("DELETE", "/api/range/arm");
    expect(a.armed).toBeUndefined();
    await act(async () => a.arm(1, ["rtu-1"], "soap", 42));
    act(() => a.lost());
    expect(a.armed).toBeUndefined();
  });
  it("a reload shows the arm of the server, on the clock of the server", async () => {
    vi.useFakeTimers();
    h.api.mockResolvedValue({ armed: true, hosts: ["rtu-1"], expires_ms: 5_090_000, now_ms: 5_000_000 });
    await draw(createElement(P));
    expect(h.api).toHaveBeenCalledWith("GET", "/api/range/arm");
    expect(a.armed).toEqual({ hosts: ["rtu-1"], endsAt: Date.now() + 90_000 });
    vi.useRealTimers();
  });
  it("a server that is not armed leaves the bar off, and a resync asks again", async () => {
    h.api.mockResolvedValue({ armed: false, hosts: [], expires_ms: 0, now_ms: 1 });
    await draw(createElement(P));
    expect(a.armed).toBeUndefined();
    h.api.mockResolvedValue({ armed: true, hosts: ["rtu-2"], expires_ms: 61_000, now_ms: 1000 });
    await act(async () => emitRange({ kind: "resync", n: 0 }));
    expect(a.armed!.hosts).toEqual(["rtu-2"]);
    h.api.mockResolvedValue({ armed: false, hosts: [], expires_ms: 0, now_ms: 1 });
    await act(async () => emitRange({ kind: "resync", n: 0 }));
    expect(a.armed).toBeUndefined();
  });
  it("a failed status request keeps what the bar shows", async () => {
    h.api.mockResolvedValue({ armed: true, hosts: ["rtu-1"], expires_ms: 61_000, now_ms: 1000 });
    await draw(createElement(P));
    h.api.mockRejectedValue(new Error("down"));
    await act(async () => emitRange({ kind: "resync", n: 0 }));
    expect(a.armed!.hosts).toEqual(["rtu-1"]);
  });
  it("an older status answer does not undo a newer arm, and a return to the tab asks again", async () => {
    let answer!: (v: unknown) => void;
    h.api.mockImplementation((m: string) => (m === "GET" ? new Promise((r) => (answer = r)) : Promise.resolve({})));
    await draw(createElement(P));
    await act(async () => a.arm(5, ["rtu-1"], "soap", 42));
    await act(async () => answer({ armed: false, hosts: [], expires_ms: 0, now_ms: 1 }));
    expect(a.armed!.hosts).toEqual(["rtu-1"]);
    await act(async () => void window.dispatchEvent(new Event("focus")));
    await act(async () => answer({ armed: false, hosts: [], expires_ms: 0, now_ms: 1 }));
    expect(a.armed).toBeUndefined();
  });
  it("a refused arm leaves it off", async () => {
    h.api.mockRejectedValue(new ApiError(422, "no"));
    await draw(createElement(P));
    await act(async () => a.arm(5, ["rtu-1"], "x", 42).catch(() => {}));
    expect(a.armed).toBeUndefined();
  });
});

describe("Arm tab", () => {
  const ctl = (o: Partial<ArmCtl> = {}): ArmCtl => ({ armed: undefined, arm: vi.fn(), disarm: vi.fn(), lost: vi.fn(), ...o });
  it("another range starts the open dialog again, and Arm names the id of the range on screen", async () => {
    h.api.mockResolvedValue({ ok: true, steps: [], lines: [] });
    const c = ctl({ arm: vi.fn().mockResolvedValue(undefined) });
    const at = (id: number) => draw(createElement(RangePanel, { state: { ...on, range: { ...range, id } }, host: "rtu-1", arm: c }));
    const tests = () => h.api.mock.calls.filter(([, p]) => String(p).endsWith("/test")).length;
    await at(1);
    await click(btn("Arm"));
    await click(btn("Arm range writes"));
    const n = tests();
    await at(2);
    expect(tests()).toBe(n + 1);
    await click(btn(ARM));
    expect(c.arm).toHaveBeenCalledWith(5, ["rtu-1"], "soap", 2);
  });
  const show = (arm: ArmCtl, hostName = "rtu-1") => draw(createElement(RangePanel, { state: on, host: hostName, arm }));
  const open = () => click([...host.querySelectorAll("[role=tab]")].find((t) => t.textContent === "Arm")!);
  const lines = { lines: [{ t_ms: 1, line: "2026-12-10 studio armed for 5 min" }, { t_ms: 2, line: "2026-12-10 studio disarmed: explicit" }] };
  it("lists the audit lines", async () => {
    h.api.mockResolvedValue(lines);
    await show(ctl());
    await open();
    expect(h.api).toHaveBeenCalledWith("GET", "/api/range/audit");
    expect(host.textContent).toContain("armed for 5 min");
    expect(host.textContent).toContain("disarmed: explicit");
  });
  it("the path test is off when not armed, and when the host is outside the scope", async () => {
    h.api.mockResolvedValue(lines);
    await show(ctl());
    await open();
    expect(btn("Test the path").disabled).toBe(true);
    await show(ctl({ armed: { hosts: ["rtu-2"], endsAt: Date.now() + 60_000 } }));
    expect(btn("Test the path").disabled).toBe(true);
  });
  it("tests the path with one tag when armed, and shows the result", async () => {
    h.api.mockImplementation(async (_m: string, p: string) => (p.endsWith("/audit") ? lines : { host: "rtu-1", tag: "bus-242.active", ok: true, before: "1", after: "1", said: "was 1, reads 1 now", proves: "ack" }));
    await show(ctl({ armed: { hosts: ["rtu-1"], endsAt: Date.now() + 60_000 } }));
    await open();
    expect(btn("Test the path").disabled).toBe(false);
    await click(btn("Test the path"));
    expect(h.api).toHaveBeenCalledWith("POST", "/api/range/rtu-1/test/write", { tag: "bus-242.active" });
    expect(host.textContent).toContain("The path works: the provider took the write. The tag still reads 1, so this does not prove that the process applied it.");
  });
  it("a 403 not_armed means the server ended the arm, so the bar clears", async () => {
    const c = ctl({ armed: { hosts: ["rtu-1"], endsAt: Date.now() + 60_000 } });
    h.api.mockImplementation(async (_m: string, p: string) => {
      if (p.endsWith("/audit")) return lines;
      throw new ApiError(403, "not_armed: arm Studio first");
    });
    await show(c);
    await open();
    await click(btn("Test the path"));
    expect(c.lost).toHaveBeenCalled();
    expect(host.textContent).toContain("not_armed");
  });
  it("a gateway lists no tag to test: it takes writes on its OPC UA port", async () => {
    h.api.mockResolvedValue(lines);
    const rtu = range.nodes.find((n) => n.host === "rtu-1")!;
    const gw = { ...rtu, host: "opc", role: "opc-gateway", config: { ...rtu.config!, outputs: ["e2e-fd.start"] } };
    const state = rangeReducer(on, { type: "loaded", range: { ...range, nodes: [...range.nodes, gw] } });
    await draw(createElement(RangePanel, { state, host: "opc", arm: ctl({ armed: { hosts: ["opc"], endsAt: Date.now() + 60_000 } }) }));
    await open();
    expect(host.querySelectorAll("[aria-label='Tag to test'] option")).toHaveLength(0);
    expect(btn("Test the path")).toBeUndefined();
    expect(host.textContent).toContain("takes writes on its OPC UA port");
  });
  it("Arm opens the dialog and Disarm ends the arm", async () => {
    h.api.mockResolvedValue(lines);
    const c = ctl({ armed: { hosts: ["rtu-1"], endsAt: Date.now() + 60_000 } });
    await show(c);
    await open();
    await click(btn("Disarm"));
    expect(c.disarm).toHaveBeenCalled();
    await show(ctl());
    await click(btn("Arm range writes"));
    expect(host.querySelector("[role=dialog]")).not.toBeNull();
  });
});

describe("Arm flow focus", () => {
  beforeEach(() => document.body.appendChild(host));
  afterEach(() => host.remove());
  it("after a successful arm, focus goes to Disarm", async () => {
    h.api.mockImplementation(async (m: string, p: string) => {
      if (p.endsWith("/audit")) return { lines: [] };
      if (p.endsWith("/arm")) return m === "GET" ? { armed: false, hosts: [], expires_ms: 0, now_ms: 1 } : {};
      return { ok: true, steps: [] };
    });
    const W = () => createElement(RangePanel, { state: on, host: "rtu-1", arm: useArm() });
    await draw(createElement(W));
    await click([...host.querySelectorAll("[role=tab]")].find((t) => t.textContent === "Arm")!);
    btn("Arm range writes").focus();
    await click(btn("Arm range writes"));
    await click([...host.querySelectorAll("[role=dialog] button")].find((b) => b.textContent === `Arm ${range.name} for 5 min`)!);
    expect(host.querySelector("[role=dialog]")).toBeNull();
    expect(document.activeElement).toBe(btn("Disarm"));
  });
});

describe("arming a host with a push path that is down", () => {
  const step = (name: string, ok: boolean) => ({ step: name, ok, title: `title ${name}`, detail: `${name} broke` });
  const down = (...bad: string[]) => h.api.mockResolvedValue({ host: "rtu-1", ok: false, steps: ["reach", "query", "read_all", "control"].map((s) => step(s, !bad.includes(s))) });
  const mk = (push: string[]) => ({ range: "soap", hosts: ["rtu-1"], initial: ["rtu-1"], push, onArm: vi.fn().mockResolvedValue(undefined), onCancel: vi.fn() });
  const run = async (push: string[]) => {
    await draw(createElement(RangeArmDialog, mk(push)));
  };

  it("does not block on reach and control, and shows them as a warning", async () => {
    down("reach", "control");
    await run(["rtu-1"]);
    expect(host.querySelector("[role=alert]")!.textContent).toContain("They do not block Arm, because the host has a push path.");
    expect(host.querySelector("[role=alert]")!.textContent).toContain("rtu-1: title reach: reach broke");
    expect(host.querySelector("[role=alert]")!.textContent).toContain("rtu-1: title control: control broke");
    expect(btn(ARM).disabled).toBe(false);
  });
  it("still blocks a host with no push path", async () => {
    down("reach", "control");
    await run(["rtu-2"]);
    expect(host.textContent).toContain("rtu-1 failed the test: reach broke");
    expect(btn(ARM).disabled).toBe(true);
  });
  it.each(["query", "read_all"])("still blocks a push host whose %s fails", async (bad) => {
    down("reach", bad);
    await expect(checkHosts(["rtu-1"], ["rtu-1"])).rejects.toThrow(`${bad} broke`);
  });
});
