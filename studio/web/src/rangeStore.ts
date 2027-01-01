// The range view's own reducer. The diagram `State` in store.ts is not touched: its stream handler only hands the
// `range` events to `emitRange`.
import { useCallback, useEffect, useMemo, useReducer, useRef, useState } from "react";
import { errText } from "./api";
import { pushTrace, type Trace } from "./plotTrace";
import { rangeApi, type Health, type Range, type Replay, type Source, type Stamped, type SyncReport } from "./rangeApi";

export type { Health, Range, RangeEvent, REdge, RNode, Stamped } from "./rangeApi";

/** A tag that moved after a write (observed change, not proof of cause). */
/** `rel`: the change as a fraction of the span of the tag, the rank among the moved tags */
export interface Moved { tag: string; before: number; after: number; dt_ms: number; rel: number; by_time?: boolean }
/** A ledger entry of one field device. `seq` repeats between hosts, so a row is `host` plus `seq`. */
export interface WriteRow {
  host: string;
  seq: number;
  t_ms: number;
  by: string;
  via: string;
  /** as the provider names it */
  tag: string;
  /** as the device names it, when that is another name */
  own?: string;
  value: unknown;
  state: string;
  source: Source;
  reason?: string;
  /** a repeated command: the row takes the place of the one with the same host, tag and `first` */
  first?: number;
  count?: number;
  moved: Moved[];
  /** the number of the event that set this row */
  n: number;
}
/** A host that has no business with the decoy `host` and contacted it. */
export interface Contact { host: string; from: string; via: string; first_ms: number; t_ms: number; count: number; n: number }
export interface RangeState {
  /** undefined before the first load, null when Studio has no range */
  range: Range | null | undefined;
  connected: boolean;
  health: Record<string, Health>;
  detail: Record<string, string>;
  values: Record<string, number>;
  /** the value changes seen since the page opened, about 120 s of them (browser clock) */
  trace: Trace;
  /** newest first, 200 at most */
  writes: WriteRow[];
  /** by host: how many writes left its ledger before Studio read them */
  missed: Record<string, number>;
  /** newest first, one for each decoy, address and protocol */
  contacts: Contact[];
  /** the number of the last event seen */
  last: number;
  /** the stream dropped: health and values may be old until it reopens */
  stale: boolean;
  /** why the last load failed */
  error?: string;
}
export type RangeAction =
  | { type: "loaded"; range: Range | null }
  | { type: "event"; ev: Stamped }
  | { type: "replay"; replay: Replay }
  | { type: "connected"; on: boolean }
  | { type: "failed"; error: string };

export const rangeInitial: RangeState = { range: undefined, connected: false, health: {}, detail: {}, values: {}, trace: {}, writes: [], missed: {}, contacts: [], last: 0, stale: false };
const KEEP = 200;

/** Repeats keep a quarter of the rows at most, so a client that repeats many tags in a loop leaves the real writes. */
const room = (writes: WriteRow[]) => {
  let n = 0;
  return writes.filter((w) => w.first === undefined || ++n <= KEEP / 4);
};

const same = (w: WriteRow, host: string, seq: number) => w.host === host && w.seq === seq;

export function rangeReducer(s: RangeState, a: RangeAction): RangeState {
  switch (a.type) {
    case "loaded":
      return { ...rangeInitial, range: a.range, connected: a.range?.connected ?? false, health: a.range?.health ?? {} };
    case "connected":
      return { ...s, connected: a.on };
    case "failed":
      return { ...s, error: a.error };
    case "replay": {
      // Live events can come before the replay: a live value or row is newer, so the replay adds missing writes and
      // moved tags only, and the `n <= last` guard does not drop them.
      const start = { ...s, values: { ...a.replay.values, ...s.values } };
      return a.replay.events.reduce((t, ev) => {
        // a row keeps its newest state: a live event may be newer than the replay, a later replay event newer than an earlier one
        if (ev.kind === "write" && t.writes.some((x) => same(x, ev.host, ev.seq) && x.n >= ev.n)) return { ...t, last: Math.max(t.last, ev.n) };
        if (ev.kind === "moved" && t.writes.some((x) => same(x, ev.host, ev.write_seq) && x.moved.some((m) => m.tag === ev.tag && m.dt_ms === ev.dt_ms))) return t;
        // status and values are state: the `n <= last` guard keeps a newer live one
        if (ev.kind !== "write" && ev.kind !== "moved" && ev.kind !== "contact") return rangeReducer(t, { type: "event", ev });
        const r = rangeReducer({ ...t, last: 0 }, { type: "event", ev });
        return { ...r, last: Math.max(t.last, ev.n) };
      }, start);
    }
    case "event": {
      const e = a.ev;
      if (e.kind === "lost") return { ...s, stale: true };
      if (e.kind === "resync") return { ...rangeInitial, range: s.range, connected: s.connected, health: s.health };
      // a replay and the live stream can overlap
      if (e.n > 0 && e.n <= s.last) return s;
      const t = { ...s, last: Math.max(s.last, e.n) };
      switch (e.kind) {
        case "status":
          return { ...t, health: { ...t.health, [e.host]: e.state }, detail: { ...t.detail, [e.host]: e.detail } };
        case "values":
          return { ...t, values: { ...t.values, ...e.values }, trace: pushTrace(t.trace, e.values, Date.now()) };
        case "missed":
          return { ...t, missed: { ...t.missed, [e.host]: (t.missed[e.host] ?? 0) + e.count } };
        case "contact": {
          const { kind: _k, ...c } = e;
          const is = (x: Contact) => x.host === c.host && x.from === c.from && x.via === c.via;
          if (t.contacts.some((x) => is(x) && x.n > c.n)) return t;
          return { ...t, contacts: [c, ...t.contacts.filter((x) => !is(x))] };
        }
        case "write": {
          const { kind: _k, point, ...w } = e;
          const names = point === undefined ? { tag: e.tag } : { tag: point, own: e.tag };
          const run = (x: WriteRow) => e.first !== undefined && x.first === e.first && x.host === e.host && x.tag === names.tag && x.seq !== e.seq;
          // a replay can hold an older one of the run than the live stream brought
          if (t.writes.some((x) => run(x) && x.n > e.n)) return t;
          const writes = t.writes.filter((x) => !run(x));
          const old = writes.find((x) => same(x, e.host, e.seq));
          const row: WriteRow = { ...w, ...names, moved: old?.moved ?? [] };
          return { ...t, writes: old ? writes.map((x) => (x === old ? row : x)) : room([row, ...writes]).slice(0, KEEP) };
        }
        case "moved": {
          const { tag, before, after, dt_ms, rel, by_time } = e;
          return { ...t, writes: t.writes.map((x) => (same(x, e.host, e.write_seq) ? { ...x, moved: [...x.moved, { tag, before, after, dt_ms, rel, by_time }] } : x)) };
        }
      }
    }
  }
}

/** What one address did on one decoy: how often it came, and what it wrote. */
export interface DecoyAlert { host: string; from: string; /** the host of the range that has this address */ name?: string; /** the last time */ t_ms: number; via: string[]; count: number; writes: WriteRow[] }

/** The contacts and the writes on the decoys, one entry for each decoy and address, newest first. */
export function decoyAlerts({ range, contacts, writes }: RangeState): DecoyAlert[] {
  const decoys = new Set(range?.nodes.filter((n) => n.decoy).map((n) => n.host));
  const all = new Map<string, DecoyAlert>();
  const at = (host: string, from: string, t_ms: number) => {
    const name = range?.nodes.find((n) => n.ifaces.some((i) => i.address === from))?.host;
    const a = all.get(`${host}/${from}`) ?? { host, from, name, t_ms, via: [], count: 0, writes: [] };
    all.set(`${host}/${from}`, a);
    a.t_ms = Math.max(a.t_ms, t_ms);
    return a;
  };
  for (const c of contacts.filter((c) => decoys.has(c.host))) {
    const a = at(c.host, c.from, c.t_ms);
    a.via.push(c.via);
    a.count += c.count;
  }
  for (const w of writes.filter((w) => decoys.has(w.host) && w.source !== "studio")) at(w.host, w.by, w.t_ms).writes.push(w);
  return [...all.values()].sort((a, b) => b.t_ms - a.t_ms);
}

/** Where "Send a value" leads: the host on screen when it has a tag that takes a value, else a device, else the provider. */
export function sendHost(range: Range, current?: string): string | undefined {
  const can = range.nodes.filter((n) => Object.keys(range.writable[n.host] ?? {}).length > 0);
  return (can.find((n) => n.host === current) ?? can.find((n) => n.role !== "provider" && !n.decoy) ?? can[0])?.host;
}

type Listener = (e: Stamped) => void;
const listeners = new Set<Listener>();
/** store.ts calls this for each `range` event, and with a `resync` after the stream reopens. */
export const emitRange: Listener = (e) => listeners.forEach((l) => l(e));

/** The range view's state. It loads once, then follows the `range` events; a resync loads it again. */
export function useRange() {
  const [state, dispatch] = useReducer(rangeReducer, rangeInitial);
  const reload = useCallback(async () => {
    const range = await rangeApi.get();
    dispatch({ type: "loaded", range });
    if (range) dispatch({ type: "replay", replay: await rangeApi.events(0) });
  }, []);
  useEffect(() => {
    const fail = (e: unknown) => dispatch({ type: "failed", error: errText(e) });
    void reload().catch(fail);
    const on: Listener = (e) => {
      dispatch({ type: "event", ev: e });
      if (e.kind === "resync") void reload().catch(fail);
    };
    listeners.add(on);
    return () => void listeners.delete(on);
  }, [reload]);
  const setConnected = useCallback(async (on: boolean) => {
    await (on ? rangeApi.connect() : rangeApi.disconnect());
    dispatch({ type: "connected", on });
  }, []);
  /** show the range in `dir` and connect it */
  const openRange = useCallback(async (dir: string) => {
    await rangeApi.open(dir);
    await rangeApi.connect();
    await reload();
  }, [reload]);
  return { state, dispatch, reload, setConnected, openRange };
}

/** How many sync items name each host (the range-wide ones, with no host, belong to none). */
export function driftCounts(r: SyncReport | undefined): Record<string, number> {
  const n: Record<string, number> = {};
  for (const i of Object.values(r?.groups ?? {}).flat()) if (i.host) n[i.host] = (n[i.host] ?? 0) + 1;
  return n;
}

export interface SyncState { report?: SyncReport; error?: string; /** when the report came, browser clock */ at?: number; /** ask the server again */ again?: () => void }

/** The sync report of the range: asked for when there is a range, and again when Connect changes (then the provider answers too). */
export function useSync(range: Range | null | undefined, connected: boolean): SyncState {
  const [s, set] = useState<SyncState>({});
  const [round, setRound] = useState(0);
  useEffect(() => {
    if (!range) return;
    let live = true;
    rangeApi
      .sync()
      .then((report) => live && set({ report, at: Date.now() }))
      .catch((e: unknown) => live && set((o) => ({ ...o, error: errText(e) })));
    return () => void (live = false);
  }, [range, connected, round]);
  const again = useCallback(() => setRound((r) => r + 1), []);
  return useMemo(() => ({ ...s, again }), [s, again]);
}

/** The hosts with a write seen in the last 5 s. A row that only changes its state does not pulse again. */
export function useWriting(writes: WriteRow[]): Set<string> {
  const [hosts, setHosts] = useState<Set<string>>(new Set());
  const seen = useRef(new Set<string>());
  const timers = useRef(new Map<string, ReturnType<typeof setTimeout>>());
  useEffect(() => {
    const news = writes.filter((w) => !seen.current.has(`${w.host}/${w.seq}`));
    news.forEach((w) => seen.current.add(`${w.host}/${w.seq}`));
    // ponytail: an old write (a replay) must not pulse, so age by the wall clock; a device clock 5 s slow shows no pulse
    const fresh = news.filter((w) => Date.now() - w.t_ms <= 5000);
    for (const h of new Set(fresh.map((w) => w.host))) {
      setHosts((s) => new Set(s).add(h));
      // one timer for each host: a second write restarts it, so the first timer cannot end the pulse early
      clearTimeout(timers.current.get(h));
      timers.current.set(h, setTimeout(() => setHosts((s) => (s.delete(h), new Set(s))), 5000));
    }
  }, [writes]);
  useEffect(() => () => timers.current.forEach((t) => clearTimeout(t)), []);
  return hosts;
}

/** What Studio is armed for. `endsAt` is the browser clock; the server keeps its own and refuses with 403 when it ran out. */
export interface Armed { hosts: string[]; endsAt: number }
export interface ArmCtl {
  armed: Armed | undefined;
  /** rejects with the refusal of the server */
  arm(minutes: number, hosts: string[], ack: string, id: number): Promise<void>;
  disarm(): void;
  /** the server says it is not armed (it ran out): clear the bar without a request */
  lost(): void;
}

export function useArm(): ArmCtl {
  const [armed, setArmed] = useState<Armed>();
  // each change counts: an answer to an older status request does not undo a newer arm or disarm
  const gen = useRef(0);
  const set = useCallback((a: Armed | undefined) => ((gen.current += 1), setArmed(a)), []);
  // a reload, a stream that reopens, or a return to this tab (another tab can arm or disarm) shows what the server
  // says: the countdown is the time left on the server clock
  useEffect(() => {
    const ask = () => {
      const g = ++gen.current;
      void rangeApi.armStatus().then(
        (a) => g === gen.current && setArmed(a.armed ? { hosts: a.hosts, endsAt: Date.now() + (a.expires_ms - a.now_ms) } : undefined),
        () => {}, // the bar keeps what it shows; the server still refuses a write that is not armed
      );
    };
    ask();
    const on: Listener = (e) => e.kind === "resync" && ask();
    listeners.add(on);
    window.addEventListener("focus", ask);
    return () => (listeners.delete(on), window.removeEventListener("focus", ask));
  }, []);
  const arm = useCallback(async (minutes: number, hosts: string[], ack: string, id: number) => {
    await rangeApi.arm(minutes, ack, hosts, id);
    set({ hosts, endsAt: Date.now() + minutes * 60_000 });
  }, [set]);
  // the bar goes at once; a failed DELETE leaves the server record, which ends by itself in 15 min at most
  const disarm = useCallback(() => {
    set(undefined);
    rangeApi.disarm().catch(() => {});
  }, [set]);
  const lost = useCallback(() => set(undefined), [set]);
  return { armed, arm, disarm, lost };
}
