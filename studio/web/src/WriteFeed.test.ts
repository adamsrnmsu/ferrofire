import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ImpactPlot } from "./ImpactPlot";
import { HostNode } from "./HostNode";
import { rangeInitial, rangeReducer, useWriting, type RangeState, type WriteRow } from "./rangeStore";
import { WriteFeed, movedRows } from "./WriteFeed";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
vi.mock("@xyflow/react", () => ({ Handle: () => null, Position: { Left: "left", Right: "right" } }));

const row = (o: Partial<WriteRow> = {}): WriteRow => ({ host: "rtu-1", seq: 1, t_ms: 1_800_000_000_000, by: "ryan", via: "tui", tag: "pump.cmd", value: 1, state: "queued", moved: [], n: 1, ...o });
const wr = (seq: number, state = "queued") => ({ kind: "write" as const, n: seq, seq, t_ms: 1_800_000_000_000 + seq, host: "rtu-1", by: "ryan", via: "tui", tag: "pump.cmd", value: 1, state });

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
  it("shows host, origin, tag, value and a live region", async () => {
    await draw(createElement(WriteFeed, { writes: [row()], onFocus: () => {} }));
    const t = host.textContent!;
    for (const x of ["rtu-1", "tui", "pump.cmd", "1"]) expect(t).toContain(x);
    await draw(createElement(WriteFeed, { writes: [row({ host: "opc", via: "opcua" })], onFocus: () => {} }));
    expect(host.querySelector(".rolepill")!.textContent).toBe("opcua");
    expect(host.querySelector("[aria-live=polite]")).not.toBeNull();
  });
  it("shows a badge for each state, and the reason of a rejection", async () => {
    await draw(createElement(WriteFeed, { writes: [row({ seq: 4, state: "no_reply" }), row({ seq: 3, state: "rejected", reason: "read only" }), row({ seq: 2, state: "acked" }), row({ seq: 1 })], onFocus: () => {} }));
    expect([0, 1, 2, 3].map((i) => badge(i).textContent!.split(":")[0])).toEqual(["no reply", "rejected", "acked", "queued"]);
    expect(host.textContent).toContain("read only");
  });
  it("queued has no green tick, and applied shows only after a moved item", async () => {
    const m = { tag: "pump.flow", before: 12, after: 18.4, dt_ms: 1200 };
    await draw(createElement(WriteFeed, { writes: [row({ seq: 3, state: "acked", moved: [m] }), row({ seq: 2, state: "acked" }), row({ seq: 1 })], onFocus: () => {} }));
    expect(badge(0).textContent).toContain("applied");
    expect(badge(0).className).toContain("ok");
    expect(badge(1).textContent).toBe("acked");
    expect(badge(1).className).not.toContain("ok");
    expect(badge(2).textContent).not.toContain("✓");
    expect(badge(2).className).not.toContain("ok");
  });
  it("lists the moved tags one row each, the caution as a tooltip", async () => {
    const m = { tag: "pump.flow", before: 12, after: 18.4, dt_ms: 1200 };
    await draw(createElement(WriteFeed, { writes: [row({ state: "acked", moved: [m] })], onFocus: () => {} }));
    const el = host.querySelector(".moved")!;
    expect(el.getAttribute("title")).toBe("observed change, not proof of cause");
    expect(el.querySelector("section.card")).not.toBeNull();
    const rows = [...el.querySelectorAll("ul ul li")].map((l) => l.textContent);
    expect(rows).toEqual(["pump.flow 12 -> 18.4 · +1.2 s"]);
  });
  it("a tag that moved on many polls is one row: first before, last after, delay of the last", () => {
    const at = (after: number, dt_ms: number) => ({ tag: "branch-1_242-245.current", before: after - 0.123456, after, dt_ms });
    expect(movedRows([at(1.123456789, 700), { tag: "b.x", before: 1, after: 2, dt_ms: 800 }, at(2.5, 1200)])).toEqual([
      { tag: "branch-1_242-245.current", note: "1 -> 2.5 · +1.2 s" },
      { tag: "b.x", note: "1 -> 2 · +0.8 s" },
    ]);
  });
  it("shows the first 10 tags, the rest after Show all", async () => {
    const moved = Array.from({ length: 12 }, (_, i) => ({ tag: `t${i}.v`, before: 0, after: 1, dt_ms: 500 }));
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
  it("marks the write and each of the top 3 moved tags at its delay", async () => {
    const mv = (tag: string, dt_ms: number) => ({ tag, before: 1, after: 2, dt_ms });
    await draw(createElement(ImpactPlot, { row: row({ moved: [mv("a", 500), mv("b", 1000), mv("c", 1500), mv("d", 2000)] }) }));
    const svg = host.querySelector("svg[role=img]")!;
    expect(svg.getAttribute("aria-label")).toContain("pump.cmd");
    expect(svg.querySelectorAll("circle.mv")).toHaveLength(3);
    expect(svg.querySelectorAll("line.write")).toHaveLength(1);
  });
  it("asks to pick a write when none is focused", async () => {
    await draw(createElement(ImpactPlot, { row: undefined }));
    expect(host.textContent).toContain("Click a tag in the feed");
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
