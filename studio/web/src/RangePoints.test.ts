import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiError } from "./api";
import soap from "./fixtures/soapRange.json";
import { limits, valueOf } from "./RangePoints";
import { RangePanel } from "./RangePanel";
import type { Range, Takes } from "./rangeApi";
import { rangeInitial, rangeReducer, type ArmCtl, type RangeState } from "./rangeStore";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
const h = vi.hoisted(() => ({ api: vi.fn() }));
vi.mock("./api", async (orig) => ({ ...(await orig<typeof import("./api")>()), api: h.api }));

const yes: Takes = { yes_no: true, min: null, max: null, from: "model" };
const num: Takes = { yes_no: false, min: 0, max: 1000, from: "device" };
const range = soap as unknown as Range;
const TAG = "bus-242.active";
const at = (over: Partial<Range> = {}, connected = true): RangeState => {
  const loaded = rangeReducer(rangeInitial, { type: "loaded", range: { ...range, ...over } });
  return { ...rangeReducer(loaded, { type: "connected", on: connected }), values: { [TAG]: 1 } };
};
const ctl = (o: Partial<ArmCtl> = {}): ArmCtl => ({ armed: undefined, arm: vi.fn().mockResolvedValue(undefined), disarm: vi.fn(), lost: vi.fn(), ...o });
const armed = (o: Partial<ArmCtl> = {}) => ctl({ armed: { hosts: ["rtu-1"], endsAt: Date.now() + 60_000 }, ...o });

let host: HTMLElement;
let root: ReturnType<typeof createRoot>;
const draw = (state: RangeState, arm: ArmCtl, name = "rtu-1", more: object = {}) => act(async () => root.render(createElement(RangePanel, { state, host: name, arm, ...more })));
const click = (el: Element) => act(async () => (el as HTMLElement).click());
const by = <T extends Element>(label: string) => host.querySelector<T>(`[aria-label="${label}"]`)!;
const btn = (label: string) => [...host.querySelectorAll("button")].find((b) => b.textContent === label)!;
const fill = (label: string, v: string) =>
  act(async () => {
    const el = by<HTMLInputElement | HTMLSelectElement>(label);
    Object.getOwnPropertyDescriptor(Object.getPrototypeOf(el), "value")!.set!.call(el, v);
    el.dispatchEvent(new Event(el.tagName === "SELECT" ? "change" : "input", { bubbles: true }));
  });
const said = () => host.querySelector(".said")!.textContent;
const sent = () => h.api.mock.calls.filter(([, p]) => String(p).endsWith("/write"));
const ok = { host: "rtu-1", tag: TAG, ok: true, before: "1", sent: "0", after: "0", said: "was 1, reads 0 now", proves: "ack" };

beforeEach(() => {
  h.api.mockReset();
  h.api.mockResolvedValue({ ok: true, steps: [], lines: [] });
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
});
afterEach(async () => {
  await act(() => root.unmount());
  host.remove();
});

describe("what a tag takes", () => {
  it("says the limits in words, and where they come from", () => {
    expect(limits(yes)).toBe("0 or 1");
    expect(limits(num)).toBe("0 to 1000, the range of its register");
    expect(limits({ ...num, min: 2, max: null, from: "model" })).toBe("2 or more");
    expect(limits({ ...num, min: null, max: 9, from: "model" })).toBe("9 or less");
    expect(limits({ ...num, min: null, max: null, from: "" })).toBe("any number, the range files give no limit");
  });
  it("gives a number only for a value that the tag takes", () => {
    expect([valueOf("0", yes), valueOf("1", yes)]).toEqual([0, 1]);
    for (const bad of ["", "2", "0.5"]) expect(valueOf(bad, yes)).toBe("choose 0 or 1 first");
    expect([valueOf("0", num), valueOf("1000", num), valueOf("2.5", num)]).toEqual([0, 1000, 2.5]);
    for (const bad of ["", " ", "x", "-1", "1000.1", "1e999"]) expect(valueOf(bad, num)).toContain("0 to 1000");
    expect(valueOf("-7", { ...num, min: null, max: null })).toBe(-7);
  });
});

describe("Node tab: send a value", () => {
  it("lists the tags that take a value first, in words, and leaves them out of the read only ones", async () => {
    await draw(at(), ctl());
    const rows = [...by("Tags you can write").querySelectorAll("form")].map((f) => f.textContent);
    expect(rows).toHaveLength(2);
    expect(rows[0]).toContain(`${TAG} can write: 0 or 1now 1`);
    const read = [...by("Points").querySelectorAll("tbody td:first-child")].map((t) => t.textContent);
    expect(read).toContain("bus-242.voltage");
    expect(read).not.toContain(TAG);
    expect(host.textContent).toContain("goes straight to the provider (tcp://172.16.1.2:5555)");
  });
  it("armed, Send writes the typed value at once and says what the tag read before and after", async () => {
    h.api.mockResolvedValue(ok);
    await draw(at(), armed());
    await fill(`New value of ${TAG}`, "0");
    await click(by(`Send ${TAG}`));
    expect(sent()).toEqual([["POST", "/api/range/rtu-1/write", { tag: TAG, value: 0 }]]);
    expect(host.querySelector("[role=dialog]")).toBeNull();
    expect(said()).toBe(`Sent ${TAG} = 0: was 1, reads 0 now.`);
  });
  it("not armed, Send opens Arm here, and the value goes out once the host is armed", async () => {
    const c = ctl({ armed: { hosts: ["rtu-2"], endsAt: Date.now() + 60_000 } });
    await draw(at(), c);
    await fill(`New value of ${TAG}`, "0");
    await click(by(`Send ${TAG}`));
    expect(sent()).toEqual([]);
    expect(by("Arm range writes").textContent).toContain(`To send ${TAG} = 0, arm rtu-1 first`);
    h.api.mockResolvedValue(ok);
    await click(btn("Arm soap for 5 min and send"));
    // it keeps the host that was armed before
    expect(c.arm).toHaveBeenCalledWith(5, ["rtu-2", "rtu-1"], "soap", range.id);
    expect(sent()).toEqual([["POST", "/api/range/rtu-1/write", { tag: TAG, value: 0 }]]);
    expect(host.querySelector("[role=dialog]")).toBeNull();
    expect(said()).toContain("reads 0 now");
  });
  it("Cancel in that dialog sends nothing", async () => {
    await draw(at(), ctl());
    await fill(`New value of ${TAG}`, "0");
    await click(by(`Send ${TAG}`));
    await click(btn("Cancel"));
    expect(host.querySelector("[role=dialog]")).toBeNull();
    expect(sent()).toEqual([]);
  });
  it("a value that the tag does not take stays here, with the limits", async () => {
    await draw(at({ writable: { "rtu-1": { [TAG]: num } } }), armed());
    await click(by(`Send ${TAG}`));
    expect(said()).toContain("type a value first: 0 to 1000");
    await fill(`New value of ${TAG}`, "1001");
    await click(by(`Send ${TAG}`));
    expect(sent()).toEqual([]);
    expect(host.querySelector(".said.bad")).not.toBeNull();
  });
  it("shows why a write failed, and a 403 ends the arm on the page too", async () => {
    const c = armed();
    await draw(at(), c);
    h.api.mockRejectedValue(new ApiError(403, "not_armed: arm Studio first"));
    await fill(`New value of ${TAG}`, "0");
    await click(by(`Send ${TAG}`));
    expect(c.lost).toHaveBeenCalled();
    expect(said()).toContain(`${TAG} = 0 failed: `);
    expect(said()).toContain("not_armed");
  });
  it("a value that did not stay is marked, with the reason", async () => {
    h.api.mockResolvedValue({ ...ok, ok: false, said: "it read 0, then went back to 1: the logic of rtu-1 sets this tag" });
    const nodes = range.nodes.map((n) => (n.host === "rtu-1" ? { ...n, config: { ...n.config!, control_logic: true } } : n));
    await draw(at({ nodes }), armed());
    expect(host.textContent).toContain("The logic of rtu-1 sets these tags too");
    await fill(`New value of ${TAG}`, "0");
    await click(by(`Send ${TAG}`));
    expect(host.querySelector(".said.bad")!.textContent).toContain("went back to 1");
  });
  it("not connected, Send is off and Connect is right there", async () => {
    const onConnect = vi.fn();
    await draw(at({}, false), ctl(), "rtu-1", { onConnect });
    expect(by<HTMLButtonElement>(`Send ${TAG}`).disabled).toBe(true);
    await click([...by("Tags you can write").querySelectorAll("button")].find((b) => b.textContent === "Connect")!);
    expect(onConnect).toHaveBeenCalledWith(true);
  });
  it("the provider lists every tag that its devices write", async () => {
    await draw(at(), ctl(), "power-provider");
    expect(by("Tags you can write").querySelectorAll("form")).toHaveLength(11);
    expect(host.textContent).toContain("the place that the RTUs write to");
  });
  it("a gateway sends nothing itself: each of its tags leads to the RTU", async () => {
    const onSelect = vi.fn();
    const rtu = range.nodes.find((n) => n.host === "rtu-1")!;
    const gw = { ...rtu, host: "opc", role: "opc-gateway", config: { ...rtu.config!, tags: [], outputs: ["rtu-1.bus.active"] } };
    await draw(at({ nodes: [...range.nodes, gw], routes: [{ gateway: "opc", tag: "rtu-1.bus.active", host: "rtu-1", to: TAG }] }), ctl(), "opc", { onSelect });
    expect(by("Tags you can write")).toBeNull();
    expect(by("Tags an operator can write").textContent).toContain(`rtu-1.bus.active ends in rtu-1 as ${TAG}`);
    await click(btn("Open rtu-1"));
    expect(onSelect).toHaveBeenCalledWith("rtu-1");
  });
  it("shows no value for a host of another provider, which can have tags of the same name", async () => {
    const nodes = range.nodes.map((n) => (n.host === "rtu-1" ? { ...n, endpoints: { ...n.endpoints, rep: "tcp://172.16.1.9:5555" } } : n));
    await draw(at({ nodes }), ctl());
    expect(host.textContent).toContain("Studio reads live values from power-provider only");
    expect(host.querySelector(".send .now")!.textContent).toBe("now –");
  });
  it("Send a value brings the Node tab back and puts the focus on the first tag", async () => {
    await draw(at(), ctl());
    await click([...host.querySelectorAll("[role=tab]")].find((t) => t.textContent === "Sync")!);
    await draw(at(), ctl(), "rtu-1", { send: 1 });
    await vi.waitFor(() => expect(document.activeElement?.getAttribute("aria-label")).toBe(`New value of ${TAG}`));
  });
});

describe("Node tab: a decoy", () => {
  const nodes = range.nodes.map((n) => ({ ...n, decoy: n.host === "rtu-1" }));
  it("says that nobody contacted it, and what Studio cannot see", async () => {
    await draw(at({ nodes }), ctl());
    expect(by("Decoy alerts")).toBeNull();
    expect(host.textContent).toContain("Nobody contacted this decoy yet");
    expect(host.textContent).toContain("does not see a ping, an ARP scan");
  });
  it("lists who contacted it and what they wrote", async () => {
    const s = rangeReducer(at({ nodes }), { type: "event", ev: { kind: "contact", n: 1, host: "rtu-1", from: "10.0.0.9", via: "modbus", first_ms: 1, t_ms: 2, count: 3 } });
    await draw(s, ctl());
    expect(by("Decoy alerts").textContent).toContain("10.0.0.9 contacted the decoy rtu-1 by modbus, 3 times. It wrote nothing.");
    await draw(s, ctl(), "rtu-2");
    expect(by("Decoy alerts")).toBeNull();
  });
});
