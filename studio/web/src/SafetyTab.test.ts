import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiError, type Margin, type Proof, type Safety } from "./api";
import type { Paint } from "./paint";
import { SafetyTab } from "./SafetyTab";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const h = vi.hoisted(() => ({ load: vi.fn(), prove: vi.fn(), margin: vi.fn() }));
vi.mock("./api", async (orig) => ({ ...(await orig<typeof import("./api")>()), loadSafety: h.load, proveRules: h.prove, findMargin: h.margin }));
vi.mock("./store", async (orig) => ({ ...(await orig<typeof import("./store")>()), useStore: () => ({ state: { open: { rev: 1, diagram: { blocks: [{ id: "drain_in", type: "input", params: { tag: "drain.open" } }] } } } }) }));
vi.mock("./PlotChart", async (orig) => ({ ...(await orig<typeof import("./PlotChart")>()), Plot: ({ title, lines, limit }: { title: string; lines: { name: string }[]; limit?: { name: string } }) => createElement("div", { "data-plot": title }, [...lines, ...(limit ? [limit] : [])].map((l) => l.name).join("|")) })); // no layout in jsdom

const info = (tag: string) => ({ tag, kind: "analog", writable: true, min: null, max: null, refused: null });
const rtus = { from: "files", names: ["tank-rtu"], left: [] } as const;
const look = (over: Partial<Safety> = {}): Safety => ({ tags: ["drain.open", "pump.run", "tank.level"].map(info), rtus: { ...rtus, names: ["tank-rtu"], left: [] }, blocks: { "bus-9": "bus_9" }, ...over }) as Safety;
const proof = (never: string, moments: [number, number][], over: Partial<Proof> = {}): Proof => ({
  never, result: moments.length ? "found" : "none found", findings: moments.length ? [{ provider_tag: "drain.open", value: 0, hits: 1, moments, rtu_point: "tank-rtu analog-output 1", sent_at: 0 }] : [],
  searched: { every: 6, for: 60, moments: 10, runs: 40, points: [1, 2] }, without_a_write: null, not_searched: [], note: "a note", ...over,
});
const margin = (over: Partial<Margin> = {}): Margin => ({
  event: "drain.open=0", limit: "tank.level < 3.5", action: "pump.run=false", horizon: 100, result: "last moment", breaks: 72.1, last: 21.9, note: "a note", rtus: { ...rtus, names: ["tank-rtu"], left: [] },
  layers: [{ layer: "HMI person", verdict: "in time", left: 15.7, delay: 6.2, parts: { "HMI poll": 5 } }, { layer: "RTU logic", verdict: "in time", left: 20.7, delay: 1.2, parts: {} }],
  curve: { tag: "tank.level", t: [0, 1], lines: [{ act: null, v: [1, 2] }, { act: 21.9, v: [1, 1] }] }, ...over,
});

let host: HTMLElement;
let root: ReturnType<typeof createRoot>;
let paints: (Paint | undefined)[];
let marks: string[];
beforeEach(() => {
  localStorage.clear();
  host = document.createElement("div");
  document.body.append(host); // a form in no document does not submit
  root = createRoot(host);
  paints = [];
  marks = [];
  h.load.mockReset().mockResolvedValue(look());
  h.prove.mockReset().mockImplementation(async (_: string, rules: string[]) => ({ results: rules.map((r, i) => proof(r, i === 0 ? [[0, 12]] : [[0, 30]])), quiet: { t: [0, 60], lines: [{ tag: "tank.level", v: [1, 3] }, { tag: "pump.run", v: [1, 1] }] }, rtus }));
  h.margin.mockReset().mockResolvedValue(margin());
});
afterEach(async () => {
  await act(() => root.unmount());
  host.remove();
});
const show = (name = "tank") => act(async () => root.render(createElement(SafetyTab, { name, open: true, onMark: (b) => marks.push(b), onPaint: (p) => paints.push(p) })));
const button = (label: string) => host.querySelector<HTMLButtonElement>(`button[aria-label="${label}"]`) ?? [...host.querySelectorAll("button")].find((b) => b.textContent === label)!;
const click = (label: string) => act(async () => button(label).click());
const type = (label: string, value: string) =>
  act(async () => {
    const el = host.querySelector<HTMLInputElement>(`[aria-label="${label}"]`)!;
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(el, value);
    el.dispatchEvent(new Event("input", { bubbles: true }));
  });
const strips = () => [...host.querySelectorAll("button.strip")].map((s) => [`${s.querySelector("b")!.textContent}: ${s.querySelector(".count")!.textContent}`, s.getAttribute("aria-pressed"), [...s.querySelectorAll(".cells i")].map((c) => (c.className === "weak" ? "#" : ".")).join("")]);
const answers = () => [...host.querySelectorAll(".answer")].map((a) => a.textContent);

describe("which rule is easier to break", () => {
  it("draws one strip for each rule, says which is the easiest and picks it", async () => {
    await show();
    await click("Find the weak moments");
    expect(h.prove).toHaveBeenCalledWith("tank", ["tank.level > 3.5", "!pump.run"], 60);
    expect(answers()).toEqual(["Pump is the easiest to attack: one write is enough, at 6 of 10 moments. Next is Tank level, at 3."]);
    expect(strips()).toEqual([["Tank level: one write is enough: 3 of 10 moments", "false", "###......."], ["Pump: one write is enough: 6 of 10 moments", "true", "######...."]]);
    // what the plant does with no write: only what moves
    expect(host.querySelector("[data-plot^='Why']")!.textContent).toBe("tank.level");
    expect(host.querySelector("table[aria-label='Writes that break Pump']")!.textContent).toContain("drain.open = 00 s to 30 stank-rtu analog-output 1");
  });

  it("a press on a strip shows its writes and marks the block that the write lands on", async () => {
    await show();
    await click("Find the weak moments");
    await act(async () => host.querySelector<HTMLButtonElement>("button.strip")!.click());
    expect(host.querySelector("table[aria-label='Writes that break Tank level']")!.textContent).toContain("0 s to 12 s");
    expect(marks).toEqual(["drain_in"]);
    expect(paints.at(-1)!.blocks).toEqual({ drain_in: { text: "= 0", mark: "one write" } });
  });

  it("a rule that cannot be read keeps its place, with the reason, beside the others", async () => {
    h.prove.mockResolvedValue({ results: [{ never: "x", error: "unknown identifier `x`" }, proof("y", [])], quiet: null, rtus });
    await show();
    await click("Find the weak moments");
    expect(host.querySelector(".strip [role=alert]")!.textContent).toBe("unknown identifier `x`");
    expect(strips()).toEqual([["Pump: one write is enough: 0 of 10 moments", "false", ".........."]]);
    expect(answers()[0]).toMatch(/^No single write breaks a rule\./);
  });

  it("a rule of your own is spelled for the engine, sent, and still there the next time", async () => {
    await show();
    await click("Remove rule Pump");
    await type("Rule name", "Town");
    await type("Rule", "bus-9.voltage < 0.9");
    await click("Add rule");
    await type("Seconds to test", "30");
    await click("Find the weak moments");
    expect(h.prove).toHaveBeenCalledWith("tank", ["tank.level > 3.5", "bus_9.voltage < 0.9"], 30);
    await act(() => root.unmount());
    root = createRoot(host);
    await show();
    expect([...host.querySelectorAll(".rules b")].map((b) => b.textContent)).toEqual(["Tank level", "Town"]);
  });
});

describe("how long there is to act", () => {
  it("starts from an example that fits, and answers with the time of a person, the bar and the limit on the plot", async () => {
    await show();
    await click("Find the time left");
    expect(h.margin).toHaveBeenCalledWith("tank", { event: "drain.open=0", limit: "tank.level < 3.5", action: "pump.run=false", hmi_poll: 5 });
    expect(answers()).toEqual(["A person has 15.7 s to notice, decide and act."]);
    expect([...host.querySelectorAll(".leftbar[role=img]")].map((b) => b.getAttribute("aria-label"))).toEqual(["A person: 15.7 s to act", "The RTU by itself: 20.7 s to act"]);
    expect(host.querySelector("[data-plot='tank.level']")!.textContent).toBe("nobody acts|pump.run=false at 21.9 s|limit 3.5");
  });

  it("nobody can save it: one bar with no time", async () => {
    h.margin.mockResolvedValue(margin({ result: "action never helps", last: null, layers: [], curve: null }));
    await show();
    await click("The same with a lower limit");
    await click("Find the time left");
    expect(h.margin.mock.calls[0]![1]).toMatchObject({ limit: "tank.level < 3.2" });
    expect(answers()[0]).toMatch(/^Nobody can save it with pump\.run=false/);
    expect([...host.querySelectorAll(".leftbar[role=img]")].map((b) => b.getAttribute("aria-label"))).toEqual(["No time to act"]);
  });

  it("shows the reason of a refusal, and the button works again", async () => {
    h.margin.mockRejectedValue(new ApiError(422, "event: no tag `x`"));
    await show();
    await click("Find the time left");
    expect(host.querySelector("[role=alert]")!.textContent).toBe("event: no tag `x`");
    expect(button("Find the time left").disabled).toBe(false);
  });
});

it("says which RTU the writes go through, what was left out, and that a model without one gets one", async () => {
  h.load.mockResolvedValue(look({ rtus: { from: "files", names: ["rtu-1", "rtu-2"], left: ["bad.xml: no server"] } }));
  await show();
  expect(host.textContent).toContain("Writes go through rtu-1 and rtu-2, from the config files beside the model. Left out: bad.xml: no server.");
  h.load.mockResolvedValue(look({ rtus: { from: "made", names: ["rtu"], left: [] } }));
  await show("other");
  expect(host.textContent).toContain("This model has no RTU, so the test uses one that can write every input.");
});
