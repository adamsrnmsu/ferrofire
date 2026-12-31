import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Clock, RunEvent } from "./api";
import { LivePanel, LivePlots, LiveStatus } from "./LivePanel";
import { boatWords, lockOf, LockView, type Lock } from "./LockView";
import { StoreProvider, useStore } from "./store";
import { behind, modelClock, stop, TimeBar, words } from "./TimeBar";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const h = vi.hoisted(() => ({ api: vi.fn() }));
vi.mock("./api", async (orig) => ({ ...(await orig<typeof import("./api")>()), api: h.api }));
vi.mock("./events", () => ({ connect: () => () => {} }));

const clock: Clock = { speed: 1, reached: 1, paused: false, from: 0, no_back: null, locked: null };
/** The lock 100 s into its run by default; the boat makes 1 m a second and the chamber fills. */
const ev = (t = 100, c: Partial<Clock> = {}): RunEvent => ({
  name: "a", rev: 3, t, step_ms: 1, overruns: 0, hardware: "off", stopped: null, clock: { ...clock, ...c },
  values: { "vessel.x": t, "chamber.level": 5 + t / 20, "upper_pool.level": 15, "lower_gate.position": 1, "upper_gate.position": 0, "fill_valve.position": 0.4, "go": 1 },
  ports: { "lower_pool.head": 5, "vessel.dir": 1 },
});
const TAGS = ["vessel.x", "chamber.level"].map((tag) => ({ tag, kind: "analog", writable: false, min: null, max: null, refused: null }));
let diagram: object;
let store: ReturnType<typeof useStore>;
let host: HTMLElement;
let root: ReturnType<typeof createRoot>;
const Probe = () => {
  store = useStore();
  return store.state.open && store.state.run ? createElement("div", null, createElement(LiveStatus), createElement(LockView), createElement(TimeBar), createElement(LivePlots), createElement(LivePanel)) : null;
};
const posts = () => h.api.mock.calls.filter((c) => c[0] === "POST" && c[1].includes("/run/")).map((c) => [c[1].split("/run/")[1], c[2]]);
const button = (name: string) => [...host.querySelectorAll("button")].find((b) => (b.getAttribute("aria-label") ?? b.textContent) === name)!;
const click = (name: string) => act(async () => button(name).click());
const slide = (name: string, value: number) =>
  act(async () => {
    const el = host.querySelector<HTMLInputElement>(`input[aria-label="${name}"]`)!;
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(el, String(value));
    el.dispatchEvent(new Event("input", { bubbles: true }));
  });
const tell = (e: RunEvent) => act(async () => store.dispatch({ type: "run", run: e }));

beforeEach(async () => {
  vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));
  sessionStorage.clear();
  diagram = { version: 2, dt: 0.1, blocks: [], wires: [] };
  h.api.mockReset();
  h.api.mockImplementation(async (m: string, p: string, b?: { t: number }) => {
    if (p === "/api/blocks" || p === "/api/runs") return [];
    if (p === "/api/diagrams") return [{ name: "a", rev: 3, blocks: 0 }];
    if (p.endsWith("/validate")) return { issues: [] };
    if (p.endsWith("/tags")) return { tags: [...TAGS, { ...TAGS[0], tag: "go", kind: "binary", writable: true }] };
    if (p.endsWith("/run/look")) return ev(b!.t, { paused: true });
    if (m === "POST") return {};
    return { diagram, rev: 3, ports: {} };
  });
  host = document.createElement("div");
  root = createRoot(host);
  await act(async () => root.render(createElement(StoreProvider, null, createElement(Probe))));
  await act(() => store.open("a"));
});
afterEach(async () => {
  await act(() => root.unmount());
  vi.unstubAllGlobals();
});

describe("speed", () => {
  it("is said in words, with the time scale of the model", () => {
    expect([words(1), words(2), words(0.5)]).toEqual(["real time", "faster than real time", "slower than real time"]);
    expect([words(1, 360), words(0.1, 5)]).toEqual(["360 times faster than real time", "2 times slower than real time"]);
    expect([modelClock(1, 360), modelClock(10, 360), modelClock(50, 360), modelClock(0.1, 360)]).toEqual(["1 hour in 10 s", "1 hour in 1 s", "1 day in 4.8 s", "1 minute in 1.7 s"]);
    expect([stop(1), stop(3), stop(0.01), stop(999)]).toEqual([3, 4, 0, 8]);
  });

  it("tells when the computer cannot keep up", () => {
    expect(behind({ ...clock, speed: 10, reached: 9.5 })).toBeUndefined();
    expect(behind({ ...clock, speed: 10, reached: 3.42 })).toBe("This computer reaches only 3.4x");
    expect(behind({ ...clock, speed: 10, reached: 1, paused: true })).toBeUndefined();
  });

  it("is set by the slider, the turtle and the rabbit", async () => {
    await tell(ev());
    expect(host.querySelector(".speed")!.textContent).toContain("1x: real time");
    await slide("Speed", 5);
    await click("Slower");
    await click("Faster");
    expect(posts()).toEqual([["clock", { speed: 5 }], ["clock", { speed: 0.5 }], ["clock", { speed: 2 }]]);
    await tell(ev(101, { speed: 50, reached: 20 }));
    expect(button("Faster").disabled).toBe(true);
    expect(host.querySelector(".speed")!.textContent).toContain("50x: faster than real timeThis computer reaches only 20x");
  });

  it("names the clock of a model that is built to run fast", async () => {
    diagram = { ...diagram, time_scale: 360 };
    await act(() => store.open("a"));
    await tell(ev());
    const text = host.querySelector(".speed")!.textContent!;
    expect(text).toContain("1x: 360 times faster than real time");
    expect(text).toContain("Model clock: 1 hour in 10 s");
  });

  it("cannot be changed in a run with hardware, which says why", async () => {
    await tell({ ...ev(100, { locked: "It stays at real time.", from: null }), hardware: "armed" });
    expect(host.querySelector(".timebar")!.textContent).toContain("It stays at real time.");
    expect(host.querySelector('input[aria-label="Moment of the run"]')).toBeNull();
    expect([...host.querySelectorAll<HTMLInputElement>(".timebar button, .timebar input")].every((b) => b.disabled)).toBe(true);
  });

  it("pauses, goes on and makes one step", async () => {
    await tell(ev());
    await click("❚❚ Pause");
    await click("One step");
    await tell(ev(100.1, { paused: true }));
    expect(host.querySelector(".pill.live")!.textContent).toBe("❚❚ PAUSED");
    await click("▶ Go on");
    expect(posts()).toEqual([["clock", { paused: true }], ["clock", { step: true }], ["clock", { paused: false }]]);
  });
});

describe("the past", () => {
  const boat = () => host.querySelector(".lockview svg")!.getAttribute("aria-label");

  it("shows an earlier moment everywhere, and now again", async () => {
    await tell(ev(40));
    await tell(ev(60));
    await tell(ev(100));
    expect(button("● Now").disabled).toBe(true);
    expect(boat()).toContain("chamber 10 m");
    await slide("Moment of the run", 60);
    expect(posts()).toEqual([["look", { t: 60 }]]);
    expect(store.state.run!.t).toBe(60);
    expect(boat()).toContain("in the lower pool, going up. Lower pool 5 m, chamber 8 m");
    expect(host.querySelector(".timebar")!.textContent).toContain("t=60 s, 40 s ago");
    expect(host.querySelector(".pill.live")!.textContent).toBe("◀◀ THE PAST");
    // the plots mark it, and say the values then
    expect(host.querySelectorAll(".plots .moment")).toHaveLength(1);
    expect(host.querySelector(".legend")!.textContent).toMatch(/vessel\.x 60.*chamber\.level 8/);
    // nothing is written to the past
    expect(button("go").matches(":disabled")).toBe(true);
    // an event of the live run does not take the page away from the moment
    await tell(ev(100, { paused: true }));
    expect(store.state.run!.t).toBe(60);
    await click("Back to now");
    expect(store.state.run!.t).toBe(100);
    expect(posts().at(-1)).toEqual(["clock", { paused: false }]);
    expect(host.querySelector(".plots .moment")).toBeNull();
  });

  it("goes on from the moment, and forgets what came after", async () => {
    for (const t of [40, 60, 100]) await tell(ev(t));
    await slide("Moment of the run", 60);
    await click("Go on from here");
    expect(posts().at(-1)).toEqual(["back", { t: 60 }]);
    await tell(ev(60));
    expect(store.state.live).toBeUndefined();
    expect(store.state.plot.hist.map((s) => s.t)).toEqual([40, 60]);
    expect(button("● Now")).toBeDefined();
  });

  it("a run that stood still before stays so after Back to now", async () => {
    await tell(ev(100, { paused: true }));
    await slide("Moment of the run", 60);
    await slide("Moment of the run", 100);
    expect(store.state.run!.t).toBe(100);
    expect(posts()).toEqual([["look", { t: 60 }]]);
  });

  it("a fast drag asks one question at a time and ends where the pointer does", async () => {
    await tell(ev(100));
    const answers: (() => void)[] = [];
    const base = h.api.getMockImplementation()!;
    h.api.mockImplementation((m: string, p: string, b?: { t: number }) => (p.endsWith("/run/look") ? new Promise((r) => answers.push(() => r(ev(b!.t, { paused: true })))) : base(m, p, b)));
    for (const t of [90, 80, 70, 50]) await slide("Moment of the run", t);
    expect(posts()).toEqual([["look", { t: 90 }]]);
    expect(host.querySelector<HTMLInputElement>('input[aria-label="Moment of the run"]')!.value).toBe("50");
    await act(async () => answers[0]!());
    expect(store.state.run!.t).toBe(100);
    await act(async () => answers[1]!());
    expect(posts()).toEqual([["look", { t: 90 }], ["look", { t: 50 }]]);
    expect(store.state.run!.t).toBe(50);
  });

  it("says why a run cannot go on from an earlier moment", async () => {
    await tell(ev(100, { no_back: "the model has a feeder" }));
    await slide("Moment of the run", 60);
    expect(button("Go on from here").disabled).toBe(true);
    expect(host.querySelector(".timebar")!.textContent).toContain("cannot go on from here: the model has a feeder.");
  });
});

describe("lockOf", () => {
  const lock: Lock = { lower: 5, chamber: 5, upper: 15, lowerGate: 0, upperGate: 0, boat: 40, heading: 1 };

  it("reads the lock of the diagram and of the waterway model, and nothing else", () => {
    expect(lockOf(ev(100))).toEqual({ ...lock, chamber: 10, lowerGate: 1, boat: 100, fillValve: 0.4, emptyValve: undefined });
    const values = { "lowerwater.height": 5, "lock.height": 5, "upperwater.height": 15, "lowergate.open": 0, "uppergate.open": 0, "lowervalve.open": 1, "uppervalve.open": 0, "boat.location": 40, "boat.direction": 1 };
    expect(lockOf({ values, ports: {} })).toEqual({ ...lock, emptyValve: 1, fillValve: 0 });
    expect(lockOf({ values: { "chamber.level": 5 }, ports: {} })).toBeUndefined();
  });

  it("says where the boat is", () => {
    expect(boatWords(lock)).toBe("in the lower pool, going up");
    expect(boatWords({ ...lock, boat: 100 })).toBe("waits at the lower gate");
    expect(boatWords({ ...lock, boat: 200, heading: -1 })).toBe("waits at the upper gate");
    expect(boatWords({ ...lock, boat: 150, heading: -1 })).toBe("in the chamber, going down");
    expect(boatWords({ ...lock, boat: 200, upperGate: 1 })).toBe("in the chamber, going up");
    expect(boatWords({ ...lock, boat: 260 })).toBe("in the upper pool, going up");
  });
});
