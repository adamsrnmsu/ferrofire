import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AnalyzePanel } from "./AnalyzePanel";
import type { Paint } from "./paint";
import { StoreProvider, useStore } from "./store";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
vi.mock("./events", () => ({ connect: () => () => {} }));

const totals = { gen_mw: 0, load_mw: 0, loss_mw: 0, shunt_mw: 0 };
const report = (converged: boolean) => ({ kind: "balanced", converged, error: converged ? null : "boom", totals, buses: [], branches: [], violations: [] });
const tag = (t: string, writable = false) => ({ tag: t, kind: "binary", writable, min: null, max: null, refused: null });

interface Put { list: unknown[]; done(): void }
let tags: unknown[];
let getScenarios: () => { status: number; body: unknown };
let hold: boolean;
let puts: Put[];
let posts: unknown[];
let power: Record<string, unknown>;
let host: HTMLElement;
let root: ReturnType<typeof createRoot>;

const reply = (status: number, body: unknown) => ({ ok: status < 400, status, statusText: "", text: async () => JSON.stringify(body) });

let painted: Paint | undefined;
const Probe = () => ((painted = useStore().state.paint), null);
const mount = async (props: Partial<Parameters<typeof AnalyzePanel>[0]> = {}, show = true) => {
  vi.stubGlobal("fetch", async (url: string, init: { method?: string; body?: string } = {}) => {
    const m = init.method ?? "GET";
    if (url.endsWith("/analyze/power")) return reply(200, { ...report(true), ...power, ...(init.body?.includes("true") && { n1: { rows: [], skipped: [], not_run: 0 } }) });
    if (url.endsWith("/analyze/screen")) return reply(200, { rows: [{ element: "branch-a", splits: true, worst: null, overloads: 0 }] });
    if (url.endsWith("/analyze/fixes")) return reply(200, { converged: true, not_run: 2, lists: [{ problem: "island", buses: [5], fixes: [] }] });
    if (url.endsWith("/safety")) return reply(200, { tags: [], rtus: { from: "made", names: [], left: [] }, blocks: {} });
    if (url.endsWith("/tags")) return reply(200, { tags });
    if (url.endsWith("/analyze/scenarios") && m === "GET") {
      const g = getScenarios();
      return reply(g.status, g.body);
    }
    if (url.endsWith("/analyze/scenarios") && m === "PUT") {
      const list = (JSON.parse(init.body!) as { scenarios: unknown[] }).scenarios;
      await new Promise<void>((done) => {
        puts.push({ list, done });
        if (!hold) done();
      });
      return reply(200, {});
    }
    if (url.endsWith("/analyze/scenarios")) {
      posts.push(JSON.parse(init.body!));
      return reply(200, { path: "power", base: report(true), scenario: report(false), delta: null });
    }
    return reply(200, []);
  });
  await act(async () => root.render(createElement(StoreProvider, null, createElement(Probe), show ? createElement(AnalyzePanel, { name: "g", onClose() {}, ...props }) : null)));
};
const flush = () => act(async () => {});
const text = () => host.textContent ?? "";
const button = (label: string) => host.querySelector<HTMLButtonElement>(`button[aria-label="${label}"]`) ?? [...host.querySelectorAll("button")].find((b) => b.textContent === label)!;
const click = (label: string) => act(async () => void button(label).dispatchEvent(new MouseEvent("click", { bubbles: true })));
const tab = (name: string) => act(async () => void [...host.querySelectorAll('[role="tab"]')].find((b) => b.textContent === name)!.dispatchEvent(new MouseEvent("click", { bubbles: true })));
const set = (label: string, value: string) =>
  act(async () => {
    const el = host.querySelector<HTMLSelectElement | HTMLInputElement>(`[aria-label="${label}"]`)!;
    Object.getOwnPropertyDescriptor(Object.getPrototypeOf(el), "value")!.set!.call(el, value);
    el.dispatchEvent(new Event(el instanceof HTMLSelectElement ? "change" : "input", { bubbles: true }));
  });
const submit = () => act(async () => void host.querySelector("form")!.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true })));
/** Add one outage of `element` to the draft and run it. */
const runOutage = async (element: string) => {
  await set("Element", element);
  await click("Add edit");
  await submit();
  await flush();
};
const removes = () => [...host.querySelectorAll("button")].filter((b) => b.textContent === "Remove" && b.getAttribute("aria-label")?.startsWith("Remove branch"));

beforeEach(() => {
  vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));
  localStorage.clear();
  tags = [tag("branch-a.active"), tag("branch-b.active")];
  getScenarios = () => ({ status: 200, body: { scenarios: [] } });
  hold = false;
  puts = [];
  posts = [];
  power = {};
  host = document.createElement("div");
  root = createRoot(host);
});
afterEach(async () => {
  await act(() => root.unmount());
  vi.unstubAllGlobals();
});

describe("AnalyzePanel Scenarios", () => {
  it("a list that did not load shows the error and is never saved over, but the scenario still runs", async () => {
    getScenarios = () => ({ status: 422, body: { error: "scenarios/g.yaml: bad edit" } });
    await mount();
    await tab("Scenarios");
    await runOutage("branch-a");
    expect(text()).toContain("scenarios/g.yaml: bad edit");
    expect(puts).toHaveLength(0);
    expect(posts).toHaveLength(1);
  });

  it("saves go to the server one after the other", async () => {
    hold = true;
    await mount();
    await tab("Scenarios");
    await runOutage("branch-a");
    await runOutage("branch-b");
    expect(puts.map((p) => p.list.length)).toEqual([1]);
    puts[0]!.done();
    await flush();
    await flush();
    expect(puts.map((p) => p.list.length)).toEqual([1, 2]);
    puts[1]!.done();
  });

  it("the same outage run twice is listed once", async () => {
    await mount();
    await tab("Scenarios");
    await runOutage("branch-a");
    await runOutage("branch-a");
    expect(removes()).toHaveLength(1);
    expect(puts).toHaveLength(1);
    expect(posts).toHaveLength(2);
  });

  it("the draft survives a switch to the Power tab and back", async () => {
    await mount();
    await tab("Scenarios");
    await click("Add edit");
    expect(host.querySelectorAll("form li")).toHaveLength(1);
    await tab("Power");
    await tab("Scenarios");
    expect(host.querySelectorAll("form li")).toHaveLength(1);
  });

  it("removing the shown scenario clears its result", async () => {
    await mount();
    await tab("Scenarios");
    await runOutage("branch-a");
    expect(text()).toContain("No change table");
    await click("Remove branch-a out");
    expect(text()).not.toContain("No change table");
  });

  it("a tag write with no writable tag says so", async () => {
    tags = [tag("lamp")];
    await mount();
    await tab("Scenarios");
    await set("Value", "1");
    await click("Add edit");
    expect(text()).toContain("This diagram has no writable tag.");
    expect(text()).not.toContain("The value must be");
  });
});

describe("AnalyzePanel Power", () => {
  it("a grid whose only problem is a dead bus can ask for fixes", async () => {
    await mount();
    await tab("Violations");
    expect(button("Suggest fixes")).toBeUndefined();
    power = { buses: [{ bus: 5, tag: "bus-5", vm: 0, va: 0, status: "dead" }] };
    await click("Analyze again");
    await flush();
    await click("Suggest fixes");
    await flush();
    expect(text()).toContain("Dead buses: 5");
    expect(text()).toContain("No fix found by these rules.");
    expect(text()).toContain("2 fix searches did not run: the time budget ended.");
  });

  it("the DC screen stays beside a new N-1 and goes with a new base", async () => {
    await mount();
    await tab("N-1");
    await click("Fast DC screen");
    await flush();
    const screen = () => host.querySelector("table[aria-label='DC screen']");
    expect(screen()?.textContent).toContain("Splits the grid");
    await click("Run N-1");
    await flush();
    expect(host.querySelector("table[aria-label='Outages']")).not.toBeNull();
    expect(screen()).not.toBeNull();
    await click("Analyze again");
    await flush();
    expect(screen()).toBeNull();
  });
});

describe("AnalyzePanel on the canvas", () => {
  const grid = { blocks: { "bus-5": "b5", "branch-a": "la" }, buses: [{ bus: 5, tag: "bus-5", vm: 0.8, va: 0, vmin: 0.9, vmax: 1.1, status: "low" }], branches: [{ device: "branch-a", from: 1, to: 2, on: true, mva: 1, rate_a: 1, rate_c: null, loading: 40, loss_mw: 0, loss_mvar: 0 }] };
  it("the blocks show the view that is open, and nothing once the panel is closed", async () => {
    power = grid;
    await mount();
    expect(text()).toContain("1 of 1 bus voltages is outside the limits.");
    expect(painted!.blocks["b5"]).toMatchObject({ text: "0.800", mark: "too low" });
    await tab("Branches");
    expect(painted!.blocks).toEqual({ la: { text: "40 %", mark: undefined, hue: "warm", step: 2 } });
    await tab("Scenarios");
    expect(painted).toBeUndefined();
    await tab("Power");
    expect(painted).toBeDefined();
    await mount({}, false);
    expect(painted).toBeUndefined();
  });

  it("a press on a result marks its block", async () => {
    const marks: string[] = [];
    power = grid;
    await mount({ onMark: (b) => marks.push(b), selected: "b5" });
    const row = (name: string) => [...host.querySelectorAll<HTMLButtonElement>("button.rk")].find((b) => b.title === `Show ${name} on the canvas`)!;
    expect(row("bus-5").getAttribute("aria-pressed")).toBe("true");
    await tab("Branches");
    await act(async () => row("branch-a").click());
    expect(marks).toEqual(["la"]);
    expect(row("branch-a").getAttribute("aria-pressed")).toBe("false");
  });

  it("the newest result of the N-1 view is on top", async () => {
    await mount();
    await tab("N-1");
    await click("Fast DC screen");
    await click("Run N-1");
    const heads = () => [...host.querySelectorAll("#analyze-N-1 h3")].map((x) => x.textContent).filter((t) => t === "N-1" || t === "Fast DC screen");
    expect(heads()).toEqual(["N-1", "Fast DC screen"]);
    await click("Fast DC screen");
    expect(heads()).toEqual(["Fast DC screen", "N-1"]);
  });

  it("with no run it opens on Safety, and the other two say what they need", async () => {
    await mount({ live: false });
    expect(host.querySelector('[role="tab"][aria-selected="true"]')!.textContent).toBe("Safety");
    await tab("Power");
    expect(text()).toContain("Press Run live first.");
    expect(button("Analyze again")).toBeUndefined();
  });
});
