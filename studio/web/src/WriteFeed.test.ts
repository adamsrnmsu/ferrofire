import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ImpactPlot } from "./ImpactPlot";
import { loadSource, pushTrace, saveSource, topMoved, traceTags } from "./plotTrace";
import { rangeApi, type Source } from "./rangeApi";
import { HostNode } from "./HostNode";
import { rangeInitial, rangeReducer, useWriting, type RangeState, type WriteRow } from "./rangeStore";
import { WriteFeed, movedRows } from "./WriteFeed";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
vi.mock("@xyflow/react", () => ({ Handle: () => null, Position: { Left: "left", Right: "right" } }));

const row = (o: Partial<WriteRow> = {}): WriteRow => ({ host: "rtu-1", seq: 1, t_ms: 1_800_000_000_000, by: "ryan", via: "tui", tag: "pump.cmd", value: 1, state: "queued", source: "control", moved: [], n: 1, ...o });
const wr = (seq: number, state = "queued") => ({ kind: "write" as const, n: seq, seq, t_ms: 1_800_000_000_000 + seq, host: "rtu-1", by: "ryan", via: "tui", tag: "pump.cmd", value: 1, state, source: "unknown" as Source });

let host: HTMLElement;
let root: ReturnType<typeof createRoot>;
const draw = (el: ReturnType<typeof createElement>) => act(async () => root.render(el));
beforeEach(() => {
  host = document.createElement("div");
  root = createRoot(host);
});
afterEach(async () => act(() => root.unmount()));
const badge = (i = 0) => host.querySelectorAll(".state")[i]!;

describe("WriteFeed", () => {
  it("lists the newest row first and updates a row by host and seq", async () => {
    let s: RangeState = rangeReducer(rangeInitial, { type: "event", ev: wr(1) });
    s = rangeReducer(s, { type: "event", ev: wr(2) });
    s = rangeReducer(s, { type: "event", ev: { ...wr(1, "acked"), n: 3 } });
    await draw(createElement(WriteFeed, { writes: s.writes, onFocus: () => {} }));
    expect(host.querySelectorAll("li")).toHaveLength(2);
    expect(badge(0).textContent).toBe("queued");
    expect(badge(1).textContent).toBe("acked");
  });
  it("shows a run of repeated commands as one row with its count", async () => {
    const rep = (seq: number, count: number, n = seq) => ({ ...wr(seq, "acked"), n, first: 2, count });
    const play = (s: RangeState, ...evs: ReturnType<typeof wr>[]) => evs.reduce((t, ev) => rangeReducer(t, { type: "event", ev }), s);
    let s = play(rangeInitial, wr(1, "acked"), rep(2, 1), { ...rep(3, 1), host: "rtu-2" }, { ...rep(4, 1), tag: "fan.cmd" }, rep(5, 3));
    expect(s.writes.map((w) => [w.host, w.tag, w.seq])).toEqual([["rtu-1", "pump.cmd", 5], ["rtu-1", "fan.cmd", 4], ["rtu-2", "pump.cmd", 3], ["rtu-1", "pump.cmd", 1]]);
    // a replay that is older than the live stream does not bring the old row back
    s = rangeReducer(s, { type: "replay", replay: { events: [rep(2, 1)], values: {}, last: 2 } });
    expect(s.writes.map((w) => w.seq)).toEqual([5, 4, 3, 1]);
    await draw(createElement(WriteFeed, { writes: s.writes, onFocus: () => {} }));
    const text = [...host.querySelectorAll("li")].map((l) => l.textContent);
    expect(text[0]).toContain("repeat 3");
    expect(text[3]).not.toContain("repeat");
  });
  it("keeps the real writes when a client repeats many tags in a loop", () => {
    let s = rangeReducer(rangeInitial, { type: "event", ev: wr(1, "acked") });
    for (let i = 2; i < 500; i++) s = rangeReducer(s, { type: "event", ev: { ...wr(i, "acked"), tag: `t${i}`, first: i, count: 1 } });
    expect(s.writes).toHaveLength(51);
    expect([s.writes[0]!.seq, s.writes[50]!.seq]).toEqual([499, 1]);
  });
  it("shows host, origin, tag, value and a live region", async () => {
    await draw(createElement(WriteFeed, { writes: [row()], onFocus: () => {} }));
    const t = host.textContent!;
    for (const x of ["rtu-1", "tui", "pump.cmd", "1"]) expect(t).toContain(x);
    await draw(createElement(WriteFeed, { writes: [row({ host: "opc", via: "opcua" })], onFocus: () => {} }));
    expect(host.querySelector(".rolepill")!.textContent).toBe("opcua");
    expect(host.querySelector("[aria-live=polite]")).not.toBeNull();
  });
  it("says in words where each write came from, and only no source is red", async () => {
    const all: [Source, string][] = [["studio", "sent by Studio"], ["hmi", "from the HMI"], ["control", "control port"], ["unknown", "source unknown"], ["changed", "changed on the way"], ["no_source", "no source"]];
    await draw(createElement(WriteFeed, { writes: all.map(([source], i) => row({ seq: 9 - i, source })), onFocus: () => {} }));
    const src = [...host.querySelectorAll(".src")];
    expect(src.map((e) => e.textContent)).toEqual(all.map(([, words]) => words));
    expect(src.map((e) => e.classList.contains("no_source"))).toEqual([false, false, false, false, false, true]);
  });
  it("updates the source of a row when the server learns more, and keeps its moved tags", async () => {
    const moved = { kind: "moved" as const, n: 2, write_seq: 1, host: "rtu-1", tag: "q", before: 1, after: 2, dt_ms: 900, rel: 0.5 };
    let s = rangeInitial;
    for (const ev of [wr(1, "acked"), moved, { ...wr(1, "acked"), n: 3, source: "no_source" as Source }]) s = rangeReducer(s, { type: "event", ev });
    await draw(createElement(WriteFeed, { writes: s.writes, onFocus: () => {} }));
    expect([...host.querySelectorAll(".src")].map((e) => e.textContent)).toEqual(["no source"]);
    expect(badge().textContent).toContain("applied");
  });
  it("says how many writes of a host Studio never saw", async () => {
    let s = rangeInitial;
    for (const [n, count] of [[1, 40], [2, 7], [2, 7]] as const) s = rangeReducer(s, { type: "event", ev: { kind: "missed", n, host: "rtu-1", count } });
    await draw(createElement(WriteFeed, { writes: s.writes, missed: s.missed, onFocus: () => {} }));
    expect(host.querySelector(".warn")!.textContent).toBe("rtu-1: 47 writes came too fast for Studio and are not in this list.");
  });
  it("says who wrote when it is not the way, and for a write of Studio what the tag read", async () => {
    const said = { source: "studio" as Source, via: "provider", by: "studio", state: "acked", reason: "was 0, reads 1 now" };
    await draw(createElement(WriteFeed, { writes: [row({ seq: 3, ...said, own: "var_pump" }), row({ seq: 2, via: "modbus", by: "10.0.0.9" }), row({ via: "dnp3", by: "dnp3" })], onFocus: () => {} }));
    const text = [...host.querySelectorAll("li")].map((l) => l.textContent);
    expect(text[0]).toContain("was 0, reads 1 now");
    expect(text[0]).not.toContain("by studio");
    expect(text[1]).toContain("by 10.0.0.9");
    expect(text[2]).not.toContain(" by ");
    expect(host.querySelector(".tag")!.getAttribute("title")).toBe("rtu-1 calls it var_pump");
  });
  it("with no write yet says what makes one, with a button for the next step", async () => {
    const [onSend, onConnect] = [vi.fn(), vi.fn()];
    const show = (o: object) => draw(createElement(WriteFeed, { writes: [], onSend, onConnect, onFocus: () => {}, ...o }));
    const names = () => [...host.querySelectorAll("button")].map((b) => b.textContent);
    await show({ connected: false });
    expect(host.textContent).toContain("when you send a value from the Node tab, when an operator writes on the HMI, or when somebody writes to an RTU");
    expect(names()).toEqual(["Connect"]);
    await act(async () => host.querySelector("button")!.click());
    await show({ connected: true, blind: ["rtu-9"] });
    expect(names()).toEqual(["Send a value"]);
    expect(host.textContent).toContain("No control port, so no writes from: rtu-9.");
    await act(async () => host.querySelector("button")!.click());
    expect([onConnect.mock.calls.length, onSend.mock.calls.length]).toEqual([1, 1]);
    await show({ writes: [row()] });
    expect(host.textContent).not.toContain("No writes seen yet");
  });
  it("shows each contact of a decoy as an alert: who, how, how often and what it wrote", async () => {
    const onPick = vi.fn();
    const tried = [1, 2, 3, 4].map((v) => row({ host: "rtu-3", tag: "valve", value: v }));
    const alert = (o: object) => ({ host: "rtu-3", from: "10.0.0.9", t_ms: 1, via: ["modbus", "dnp3"], count: 2, writes: tried, ...o });
    await draw(createElement(WriteFeed, { writes: [], alerts: [alert({}), alert({ from: "10.0.0.8", name: "hmi", via: ["modbus"], count: 1, writes: [] })], onPick, onFocus: () => {} }));
    const lines = [...host.querySelectorAll("[role=alert] li")].map((l) => l.textContent);
    expect(lines[0]).toContain("10.0.0.9 contacted the decoy rtu-3 by modbus and dnp3, 2 times. It wrote valve = 1, valve = 2, valve = 3 and 1 more.");
    expect(lines[1]).toContain("10.0.0.8 (hmi) contacted the decoy rtu-3 by modbus, once. It wrote nothing.");
    await act(async () => host.querySelector<HTMLElement>("[role=alert] button")!.click());
    expect(onPick).toHaveBeenCalledWith("rtu-3");
  });
  it("shows a badge for each state, and the reason of a rejection", async () => {
    await draw(createElement(WriteFeed, { writes: [row({ seq: 4, state: "no_reply" }), row({ seq: 3, state: "rejected", reason: "read only" }), row({ seq: 2, state: "acked" }), row({ seq: 1 })], onFocus: () => {} }));
    expect([0, 1, 2, 3].map((i) => badge(i).textContent!.split(":")[0])).toEqual(["no reply", "rejected", "acked", "queued"]);
    expect(host.textContent).toContain("read only");
  });
  it("queued has no green tick, and applied shows only after a moved item", async () => {
    const m = { tag: "pump.flow", before: 12, after: 18.4, dt_ms: 1200, rel: 0.5 };
    await draw(createElement(WriteFeed, { writes: [row({ seq: 3, state: "acked", moved: [m] }), row({ seq: 2, state: "acked" }), row({ seq: 1 })], onFocus: () => {} }));
    expect(badge(0).textContent).toContain("applied");
    expect(badge(0).className).toContain("ok");
    expect(badge(1).textContent).toBe("acked");
    expect(badge(1).className).not.toContain("ok");
    expect(badge(2).textContent).not.toContain("✓");
    expect(badge(2).className).not.toContain("ok");
  });
  it("lists the moved tags one row each, the caution as a tooltip", async () => {
    const m = { tag: "pump.flow", before: 12, after: 18.4, dt_ms: 1200, rel: 0.5 };
    await draw(createElement(WriteFeed, { writes: [row({ state: "acked", moved: [m] })], onFocus: () => {} }));
    const el = host.querySelector(".moved")!;
    expect(el.getAttribute("title")).toBe("observed change, not proof of cause");
    expect(el.querySelector("section.card")).not.toBeNull();
    const rows = [...el.querySelectorAll("ul ul li")].map((l) => l.textContent);
    expect(rows).toEqual(["pump.flow 12 -> 18.4 · +1.2 s"]);
  });
  it("says by time only when no model tied the tags to the write", async () => {
    const m = { tag: "bus.v", before: 1, after: 2, dt_ms: 500, rel: 0.5 };
    await draw(createElement(WriteFeed, { writes: [row({ seq: 2, state: "acked", moved: [{ ...m, by_time: true }] }), row({ state: "acked", moved: [m] })], onFocus: () => {} }));
    expect([...host.querySelectorAll(".moved p")].map((p) => p.textContent)).toEqual(["Moved after the write (by time only)", "Moved after the write"]);
  });

  it("a tag that moved on many polls is one row: first before, last after, delay of the last", () => {
    const at = (after: number, dt_ms: number) => ({ tag: "branch-1_242-245.current", before: after - 0.123456, after, dt_ms, rel: 0.5 });
    expect(movedRows([at(1.123456789, 700), { tag: "b.x", before: 1, after: 2, dt_ms: 800, rel: 0.5 }, at(2.5, 1200)])).toEqual([
      { tag: "branch-1_242-245.current", note: "1 -> 2.5 · +1.2 s" },
      { tag: "b.x", note: "1 -> 2 · +0.8 s" },
    ]);
  });
  it("shows the first 10 tags, the rest after Show all", async () => {
    const moved = Array.from({ length: 12 }, (_, i) => ({ tag: `t${i}.v`, before: 0, after: 1, dt_ms: 500, rel: 0.5 }));
    await draw(createElement(WriteFeed, { writes: [row({ state: "acked", moved })], onFocus: () => {} }));
    const n = () => host.querySelectorAll(".moved ul ul li").length;
    expect(n()).toBe(10);
    const more = [...host.querySelectorAll("button")].find((b) => b.textContent === "Show all (12)")!;
    await act(async () => more.dispatchEvent(new MouseEvent("click", { bubbles: true })));
    expect(n()).toBe(12);
  });
  it("a click on the tag focuses it", async () => {
    const f = vi.fn();
    const r = row();
    await draw(createElement(WriteFeed, { writes: [r], onFocus: f }));
    await act(async () => (host.querySelector("button.tag") as HTMLElement).dispatchEvent(new MouseEvent("click", { bubbles: true })));
    expect(f).toHaveBeenCalledWith(r);
  });
  it("without writes says so", async () => {
    await draw(createElement(WriteFeed, { writes: [], onFocus: () => {} }));
    expect(host.textContent).toContain("No writes seen yet");
  });
});

describe("HostNode pulse", () => {
  const data = { host: "rtu-1", role: "fd", ip: "", health: "ok" as const, label: "ok", drift: 0, writing: true };
  const node = () => createElement(HostNode as never, { id: "x", data, selected: false });
  const media = (reduce: boolean) => vi.stubGlobal("matchMedia", (q: string) => ({ matches: reduce && q.includes("reduce") }));
  afterEach(() => vi.unstubAllGlobals());
  it("pulses while writing", async () => {
    media(false);
    await draw(node());
    expect(host.querySelector(".hnode.pulse")).not.toBeNull();
    expect(host.textContent).toContain("writing");
  });
  it("the pulse animation is in the no-preference media query, so reduced motion keeps the label only", async () => {
    const { readFileSync } = await import("node:fs");
    const css = readFileSync("src/theme.css", "utf8");
    expect(css).toMatch(/@media \(prefers-reduced-motion: no-preference\) \{ \.hnode\.pulse \{ animation/);
    expect(css).not.toMatch(/^\.hnode\.pulse \{ animation/m);
    media(true);
    await draw(node());
    expect(host.textContent).toContain("writing");
  });
});

describe("ImpactPlot", () => {
  const mv = (tag: string, dt_ms: number) => ({ tag, before: 1, after: 2, dt_ms, rel: 0.5 });
  const NOW = 1_800_000_100_000;
  const moved = [mv("a", 500), mv("b", 1000), mv("c", 1500), mv("d", 2000)];
  const mounted = (props: Partial<Parameters<typeof ImpactPlot>[0]> = {}) => draw(createElement(ImpactPlot, { row: row({ moved }), writes: [], trace: {}, ...props }));
  beforeEach(() => {
    localStorage.clear();
    vi.spyOn(Date, "now").mockReturnValue(NOW);
    vi.spyOn(rangeApi, "history").mockResolvedValue({ series: { "pump.cmd": [[NOW - 60_000, 0], [NOW - 30_000, 1]], a: [[NOW - 90_000, 5]] }, now_ms: NOW });
  });
  afterEach(() => vi.restoreAllMocks());

  it("traces the written tag and the top 3 moved tags, with a marker at each write of them", async () => {
    const trace = { "pump.cmd": [[NOW - 50_000, 1]] as [number, number][], d: [[NOW - 50_000, 1]] as [number, number][] };
    const writes = [row({ seq: 1, t_ms: NOW - 20_000 }), row({ seq: 2, t_ms: NOW - 200_000 }), row({ seq: 3, tag: "other", t_ms: NOW - 10_000 })];
    await mounted({ trace, writes });
    const svg = host.querySelector("svg[role=img]")!;
    expect(svg.getAttribute("aria-label")).toContain("pump.cmd, a, b, c");
    expect(svg.querySelectorAll("path.trace")).toHaveLength(4);
    expect(svg.querySelectorAll("path.trace")[0]!.getAttribute("d")).toMatch(/^M/);
    expect(svg.querySelectorAll("path.trace")[3]!.getAttribute("d")).toBe("");
    expect(svg.querySelectorAll("line.mark"), "one write is in the window and of a traced tag").toHaveLength(1);
    expect(host.querySelectorAll("li")).toHaveLength(3);
  });
  it("starts on since page open and does not draw the server history", async () => {
    await mounted();
    expect((host.querySelector("input[type=radio]:checked")!.parentElement!).textContent).toContain("Since page open");
    expect(host.querySelectorAll("path.trace")[0]!.getAttribute("d")).toBe("");
  });
  it("puts a marker by the server clock when the browser clock is off", async () => {
    vi.spyOn(rangeApi, "history").mockResolvedValue({ series: {}, now_ms: NOW + 10_000 });
    const writes = [row({ seq: 1, t_ms: NOW + 5_000 })];
    await mounted({ writes });
    expect(host.querySelectorAll("line.mark"), "the write is before the server now, after the browser now").toHaveLength(1);
  });
  it("draws the page trace on the server clock", async () => {
    vi.spyOn(rangeApi, "history").mockResolvedValue({ series: {}, now_ms: NOW + 10_000 });
    await mounted({ trace: { "pump.cmd": [[NOW - 5_000, 1], [NOW - 4_000, 2]] } });
    const x0 = 10 + ((NOW + 5_000 - (NOW + 10_000 - 120_000)) / 120_000) * 280;
    expect(host.querySelectorAll("path.trace")[0]!.getAttribute("d")).toMatch(new RegExp(`^M${x0},`));
  });
  it("slides the window when nothing changes", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    await mounted({ trace: { "pump.cmd": [[NOW - 60_000, 1]] } });
    const before = host.querySelectorAll("path.trace")[0]!.getAttribute("d");
    vi.spyOn(Date, "now").mockReturnValue(NOW + 30_000);
    await act(async () => vi.advanceTimersByTime(1000));
    expect(host.querySelectorAll("path.trace")[0]!.getAttribute("d")).not.toBe(before);
    vi.useRealTimers();
  });
  it("ranks the top 3 by the size of the change, not the order the server sent", () => {
    const m = (tag: string, rel: number) => ({ tag, before: 0, after: 1, dt_ms: 1, rel });
    expect(traceTags(row({ moved: [m("a", 0.1), m("b", 0.9), m("c", 0.5), m("d", 0.7)] }))).toEqual(["pump.cmd", "b", "d", "c"]);
  });
  it("counts a tag once when it moved on many polls, at its biggest move", () => {
    const m = (tag: string, rel: number) => ({ tag, before: 0, after: 1, dt_ms: 1, rel });
    const moved = [m("a", 0.9), m("a", 0.8), m("a", 0.95), m("b", 0.5), m("c", 0.4), m("d", 0.1)];
    expect(topMoved(row({ moved }))).toEqual([m("a", 0.95), m("b", 0.5), m("c", 0.4)]);
  });
  it("shows the server history when toggled, and keeps the choice", async () => {
    await mounted();
    const server = host.querySelectorAll<HTMLInputElement>("input[type=radio]")[1]!;
    await act(async () => server.click());
    expect(rangeApi.history).toHaveBeenCalled();
    expect(localStorage.getItem("ff.impactPlot.source")).toBe("server");
    expect(host.querySelectorAll("path.trace")[0]!.getAttribute("d")).toContain("V");
    await act(() => root.unmount());
    root = createRoot(host);
    await mounted();
    expect(host.querySelectorAll<HTMLInputElement>("input[type=radio]")[1]!.checked).toBe(true);
    await act(async () => host.querySelectorAll<HTMLInputElement>("input[type=radio]")[0]!.click());
    expect(localStorage.getItem("ff.impactPlot.source")).toBe("page");
  });
  it("says so when the history fails", async () => {
    localStorage.setItem("ff.impactPlot.source", "server");
    vi.spyOn(rangeApi, "history").mockRejectedValue(new Error("boom"));
    await mounted();
    expect(host.querySelector("[role=alert]")!.textContent).toContain("boom");
  });
  it("asks to pick a write when none is focused", async () => {
    await mounted({ row: undefined });
    expect(host.textContent).toContain("Click a tag in the feed");
  });
});

describe("pushTrace", () => {
  it("adds points, drops those older than 120 s but keeps the newest one before the window", () => {
    let t = pushTrace({}, { x: 1 }, 0);
    t = pushTrace(t, { x: 2 }, 50_000);
    t = pushTrace(t, { x: 3 }, 130_000);
    expect(t.x, "the start of the window is 10 s: the point at 0 is the value then").toEqual([[0, 1], [50_000, 2], [130_000, 3]]);
    t = pushTrace(t, { x: 4, y: 9 }, 200_000);
    expect(t).toEqual({ x: [[50_000, 2], [130_000, 3], [200_000, 4]], y: [[200_000, 9]] });
  });
  it("lists the tag of a write first, then 3 moved tags, each once", () => {
    const m = (tag: string) => ({ tag, before: 0, after: 1, dt_ms: 1, rel: 0.5 });
    expect(traceTags(row({ moved: [m("a"), m("pump.cmd"), m("b"), m("c"), m("d")] }))).toEqual(["pump.cmd", "a", "b"]);
  });
  it("records value events in the reducer with the browser time", () => {
    vi.spyOn(Date, "now").mockReturnValue(5_000);
    const s = rangeReducer(rangeInitial, { type: "event", ev: { kind: "values", n: 1, values: { x: 2 } } });
    expect(s.trace).toEqual({ x: [[5_000, 2]] });
    vi.restoreAllMocks();
  });
  it("falls back to page when storage fails", () => {
    vi.spyOn(Storage.prototype, "getItem").mockImplementation(() => { throw new Error("no"); });
    vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => { throw new Error("no"); });
    expect(loadSource()).toBe("page");
    expect(() => saveSource("server")).not.toThrow();
    vi.restoreAllMocks();
  });
});

describe("useWriting", () => {
  afterEach(() => vi.useRealTimers());
  it("pulses a host for 5 s after a new write, and not for an old one", async () => {
    vi.useFakeTimers();
    let w: Set<string>;
    const P = ({ writes }: { writes: WriteRow[] }) => ((w = useWriting(writes)), null);
    const old = row({ seq: 1, t_ms: Date.now() - 60_000 });
    await draw(createElement(P, { writes: [old] }));
    expect(w!.size).toBe(0);
    await draw(createElement(P, { writes: [row({ seq: 2, host: "rtu-2", t_ms: Date.now() }), old] }));
    expect([...w!]).toEqual(["rtu-2"]);
    await act(async () => void vi.advanceTimersByTime(5001));
    expect(w!.size).toBe(0);
  });
});
