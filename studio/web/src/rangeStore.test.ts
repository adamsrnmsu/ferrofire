import { describe, expect, it } from "vitest";
import type { Range, RangeEvent } from "./rangeStore";
import { rangeInitial, rangeReducer, type RangeState } from "./rangeStore";

const range = { name: "r", nodes: [{ host: "a" }, { host: "b" }], edges: [], issues: [], reach: { control: {}, reach: {} }, health: { a: "ok", b: "unreachable" }, connected: false } as unknown as Range;
const ev = (e: RangeEvent, n = 1) => ({ type: "event" as const, ev: { ...e, n } });
const loaded: RangeState = rangeReducer(rangeInitial, { type: "loaded", range });
const write = (o: Partial<Extract<RangeEvent, { kind: "write" }>> = {}): RangeEvent => ({ kind: "write", seq: 1, t_ms: 100, host: "a", by: "ann", via: "tui", tag: "p.v", value: 5, state: "queued", source: "control", ...o });

describe("rangeReducer", () => {
  it("loaded sets the range and its health", () => {
    expect(loaded.range).toBe(range);
    expect(loaded.health).toEqual({ a: "ok", b: "unreachable" });
    expect(rangeReducer(loaded, { type: "loaded", range: null }).range).toBeNull();
  });
  it("status sets the health and the detail of one host", () => {
    const s = rangeReducer(loaded, ev({ kind: "status", host: "b", state: "down", detail: "timeout" }));
    expect(s.health).toEqual({ a: "ok", b: "down" });
    expect(s.detail.b).toBe("timeout");
  });
  it("values merges only the changed tags", () => {
    let s = rangeReducer(loaded, ev({ kind: "values", values: { x: 1, y: 2 } }));
    s = rangeReducer(s, ev({ kind: "values", values: { y: 3 } }, 2));
    expect(s.values).toEqual({ x: 1, y: 3 });
  });
  it("write inserts a row and updates it by host and seq", () => {
    let s = rangeReducer(loaded, ev(write()));
    s = rangeReducer(s, ev(write({ host: "b", state: "acked" }), 2));
    s = rangeReducer(s, ev(write({ state: "acked" }), 3));
    expect(s.writes).toHaveLength(2);
    expect(s.writes.find((w) => w.host === "a")!.state).toBe("acked");
    expect(s.writes.find((w) => w.host === "b")!.state).toBe("acked");
  });
  it("write keeps the newest first", () => {
    let s = rangeReducer(loaded, ev(write({ seq: 1 })));
    s = rangeReducer(s, ev(write({ seq: 2 }), 2));
    expect(s.writes.map((w) => w.seq)).toEqual([2, 1]);
  });
  it("moved attaches to its write", () => {
    let s = rangeReducer(loaded, ev(write()));
    s = rangeReducer(s, ev({ kind: "moved", write_seq: 1, host: "a", tag: "q", before: 1, after: 2, dt_ms: 900, rel: 0.5 }, 2));
    expect(s.writes[0]!.moved).toEqual([{ tag: "q", before: 1, after: 2, dt_ms: 900, rel: 0.5 }]);
  });
  it("moved for a write it has not seen is dropped", () => {
    const s = rangeReducer(loaded, ev({ kind: "moved", write_seq: 9, host: "a", tag: "q", before: 1, after: 2, dt_ms: 9, rel: 0.5 }));
    expect(s.writes).toEqual([]);
  });
  it("write keeps at most 200 rows", () => {
    let s = loaded;
    for (let i = 1; i <= 205; i++) s = rangeReducer(s, ev(write({ seq: i }), i));
    expect(s.writes).toHaveLength(200);
    expect(s.writes[0]!.seq).toBe(205);
  });
  it("tracks the last event number", () => {
    expect(rangeReducer(loaded, ev({ kind: "values", values: {} }, 7)).last).toBe(7);
    expect(rangeReducer(rangeReducer(loaded, ev({ kind: "values", values: {} }, 7)), ev({ kind: "values", values: {} }, 3)).last).toBe(7);
  });
  it("resync clears what events built", () => {
    let s = rangeReducer(loaded, ev(write()));
    s = rangeReducer(s, ev({ kind: "values", values: { x: 1 } }, 2));
    s = rangeReducer(s, ev({ kind: "resync" }, 0));
    expect(s.writes).toEqual([]);
    expect(s.values).toEqual({});
    expect(s.last).toBe(0);
    expect(s.range).toBe(range);
  });
});

describe("rangeReducer stale and failed", () => {
  it("lost marks the view stale, and a resync or a load clears it", () => {
    expect(loaded.stale).toBe(false);
    const s = rangeReducer(loaded, ev({ kind: "lost" }, 0));
    expect(s.stale).toBe(true);
    expect(s.health).toEqual(loaded.health);
    expect(rangeReducer(s, ev({ kind: "resync" }, 0)).stale).toBe(false);
    expect(rangeReducer(s, { type: "loaded", range }).stale).toBe(false);
  });
  it("failed keeps the error until the next load", () => {
    const s = rangeReducer(loaded, { type: "failed", error: "HTTP 500" });
    expect(s.error).toBe("HTTP 500");
    expect(rangeReducer(s, { type: "loaded", range }).error).toBeUndefined();
  });
});

describe("rangeReducer replay", () => {
  it("replays logged events and sets the last values", () => {
    const s = rangeReducer(loaded, { type: "replay", replay: { events: [{ ...write(), n: 4 }, { kind: "status", host: "b", state: "ok", detail: "", n: 5 }], values: { x: 1 }, last: 5 } });
    expect(s.writes).toHaveLength(1);
    expect(s.health.b).toBe("ok");
    expect(s.values).toEqual({ x: 1 });
    expect(s.last).toBe(5);
  });
  it("a replay keeps the writes that a faster live event would have hidden", () => {
    // a live event with a high n came first, then the replay of the older ones
    let s = rangeReducer(loaded, ev(write({ seq: 9 }), 9));
    s = rangeReducer(s, { type: "replay", replay: { events: [{ ...write({ seq: 2 }), n: 2 }, { kind: "moved", write_seq: 2, host: "a", tag: "q", before: 0, after: 1, dt_ms: 5, rel: 0.5, n: 3 }, { ...write({ seq: 9 }), n: 9 }], values: {}, last: 9 } });
    expect(s.writes.map((w) => w.seq).sort()).toEqual([2, 9]);
    expect(s.writes.find((w) => w.seq === 2)?.moved).toHaveLength(1);
    // the same replay again adds nothing
    const t = rangeReducer(s, { type: "replay", replay: { events: [{ kind: "moved", write_seq: 2, host: "a", tag: "q", before: 0, after: 1, dt_ms: 5, rel: 0.5, n: 3 }], values: {}, last: 9 } });
    expect(t.writes.find((w) => w.seq === 2)?.moved).toHaveLength(1);
  });
  it("a replay of a write that went queued then applied shows applied on a fresh page", () => {
    const s = rangeReducer(loaded, { type: "replay", replay: { events: [{ ...write(), n: 1 }, { ...write({ state: "applied" }), n: 2 }], values: {}, last: 2 } });
    expect(s.writes).toHaveLength(1);
    expect(s.writes[0]?.state).toBe("applied");
  });
  it("a replay does not put back an older state of a row a live event made newer", () => {
    let s = rangeReducer(loaded, ev(write({ state: "applied" }), 7));
    s = rangeReducer(s, { type: "replay", replay: { events: [{ ...write(), n: 3 }], values: {}, last: 7 } });
    expect(s.writes[0]?.state).toBe("applied");
  });
  it("skips an event it has seen already", () => {
    const s = rangeReducer(loaded, ev(write(), 4));
    expect(rangeReducer(s, ev(write({ state: "rejected" }), 4))).toBe(s);
  });
  it("connected sets the flag", () => {
    expect(rangeReducer(loaded, { type: "connected", on: true }).connected).toBe(true);
  });
});
