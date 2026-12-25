import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import soap from "./fixtures/soapRange.json";
import { ApiError } from "./api";
import { RangePanel } from "./RangePanel";
import { type Range, type SyncReport, type TestResult } from "./rangeApi";
import { emitRange, rangeInitial, rangeReducer, driftCounts, useRange, useSync, type RangeState } from "./rangeStore";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const h = vi.hoisted(() => ({ api: vi.fn() }));
vi.mock("./api", async (orig) => ({ ...(await orig<typeof import("./api")>()), api: h.api }));

const range = soap as unknown as Range;
const loaded: RangeState = rangeReducer(rangeInitial, { type: "loaded", range });
const on: RangeState = rangeReducer(loaded, { type: "connected", on: true });
const item = (o: Partial<SyncReport["groups"]["error"][number]>) => ({ kind: "missing_on_provider", severity: "error" as const, host: "rtu-1", tag: "t", expected: "served", actual: "missing", ...o });
const report = (groups: Partial<SyncReport["groups"]>): SyncReport => ({ live: true, provider_error: null, error: true, issues: [], groups: { error: [], warn: [], info: [], ...groups }, configs: {} });

let host: HTMLElement;
let root: ReturnType<typeof createRoot>;
const draw = (state: RangeState, sync: SyncReport | undefined, hostName = "rtu-1", error?: string) =>
  act(async () => root.render(createElement(RangePanel, { state, host: hostName, sync: { report: sync, error } })));
const tab = (name: string) => act(async () => [...host.querySelectorAll("[role=tab]")].find((t) => t.textContent === name)!.dispatchEvent(new MouseEvent("click", { bubbles: true })));
const press = (label: string) => act(async () => [...host.querySelectorAll("button")].find((b) => b.textContent === label)!.dispatchEvent(new MouseEvent("click", { bubbles: true })));

beforeEach(() => {
  h.api.mockReset();
  host = document.createElement("div");
  root = createRoot(host);
});
afterEach(async () => act(() => root.unmount()));

describe("RangePanel tabs", () => {
  it("has Node, Sync, Test and Arm tabs and selects one at a time", async () => {
    await draw(on, undefined);
    expect([...host.querySelectorAll("[role=tab]")].map((t) => t.textContent)).toEqual(["Node", "Sync", "Test", "Arm"]);
    expect(host.querySelector("[role=tab][aria-selected=true]")!.textContent).toBe("Node");
    await tab("Sync");
    expect(host.querySelector("[role=tab][aria-selected=true]")!.textContent).toBe("Sync");
    expect(host.querySelector("[aria-label=Points]")).toBeNull();
  });
  it("arrow keys, Home and End move between the tabs, with one tab stop and linked panel", async () => {
    h.api.mockResolvedValue({ lines: [] });
    await draw(on, undefined);
    const tabs = () => [...host.querySelectorAll<HTMLElement>("[role=tab]")];
    const key = (k: string) => act(async () => void tabs().find((t) => t.getAttribute("aria-selected") === "true")!.dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true })));
    expect(tabs().map((t) => t.tabIndex)).toEqual([0, -1, -1, -1]);
    const panel = host.querySelector("[role=tabpanel]")!;
    expect(tabs()[0]!.getAttribute("aria-controls")).toBe(panel.id);
    expect(panel.getAttribute("aria-labelledby")).toBe(tabs()[0]!.id);
    await key("ArrowRight");
    expect(host.querySelector("[role=tab][aria-selected=true]")!.textContent).toBe("Sync");
    expect(tabs().map((t) => t.tabIndex)).toEqual([-1, 0, -1, -1]);
    await key("ArrowLeft");
    await key("ArrowLeft"); // wraps
    expect(host.querySelector("[role=tab][aria-selected=true]")!.textContent).toBe("Arm");
    await key("ArrowRight"); // wraps
    expect(host.querySelector("[role=tab][aria-selected=true]")!.textContent).toBe("Node");
    await key("End");
    expect(host.querySelector("[role=tab][aria-selected=true]")!.textContent).toBe("Arm");
    await key("Home");
    expect(host.querySelector("[role=tab][aria-selected=true]")!.textContent).toBe("Node");
    await key("a");
    expect(host.querySelector("[role=tab][aria-selected=true]")!.textContent).toBe("Node");
  });
  it("the Node tab says unreachable from Studio for a host that never answered", async () => {
    await draw(on, undefined);
    expect(host.textContent).toContain("unreachable from Studio");
    const seen = rangeReducer(on, { type: "event", ev: { kind: "status", host: "rtu-1", state: "ok", detail: "STATUS ok", n: 1 } });
    await draw(seen, undefined);
    expect(host.textContent).not.toContain("unreachable from Studio");
    expect(host.textContent).toContain("STATUS ok");
  });
  it("the point table of a gateway shows the values the hub keys host:tag, not a provider tag of the same name", async () => {
    const rtu = range.nodes.find((n) => n.host === "rtu-1")!;
    const gw = { ...rtu, host: "opc", role: "opc-gateway", config: { ...rtu.config!, tags: ["bus-242.voltage"], outputs: [] } };
    const loadedGw = rangeReducer(on, { type: "loaded", range: { ...range, nodes: [...range.nodes, gw] } });
    const s = rangeReducer(loadedGw, { type: "event", ev: { kind: "values", values: { "bus-242.voltage": 1.0125, "opc:bus-242.voltage": 7 }, n: 1 } });
    await draw(s, undefined, "opc");
    const row = [...host.querySelectorAll("tr")].find((r) => r.textContent!.includes("bus-242.voltage"))!;
    expect(row.lastElementChild!.textContent).toBe("7");
    await draw(s, undefined, "rtu-1");
    const own = [...host.querySelectorAll("tr")].find((r) => r.textContent!.includes("bus-242.voltage"))!;
    expect(own.lastElementChild!.textContent).toBe("1.0125");
  });
  it("the point table shows live values", async () => {
    const s = rangeReducer(on, { type: "event", ev: { kind: "values", values: { "bus-242.voltage": 1.0125 }, n: 1 } });
    await draw(s, undefined);
    const row = [...host.querySelectorAll("tr")].find((r) => r.textContent!.includes("bus-242.voltage"))!;
    expect(row.textContent).toContain("1.0125");
  });
});

describe("Sync tab", () => {
  const missing = (tags: string[]) => tags.map((tag) => item({ tag, expected: "served by the provider", actual: "absent" }));
  const eight = ["alert.a", "alert.b", "alert.c", "alert.d", "alert.e", "alert.f", "alert.g", "alert.h"].map((t) => `bus-${t}`);
  it("sums up the host, then one card for each kind with a plain title and the shared help text", async () => {
    await draw(on, report({ error: missing(eight), warn: [item({ severity: "warn", kind: "output_endpoint", tag: "", expected: "tcp://a", actual: "tcp://b" })], info: [item({ severity: "info", host: "other", tag: "x" })] }));
    await tab("Sync");
    expect(host.querySelector("[aria-label='Sync summary']")!.textContent).toContain("rtu-1: 9 problems in 2 kinds");
    const cards = [...host.querySelectorAll("section")];
    expect(cards.map((c) => c.querySelector("h3")!.textContent)).toEqual(["Tags the provider does not serve (8)", "Device writes to another provider (1)"]);
    const first = cards[0]!.textContent!;
    expect(first).toContain("Error");
    expect(first).toContain("What this means");
    expect(first).toContain("What to check");
    expect(first).not.toContain("served by the provider served by the provider");
  });
  it("groups the rows by element, one line for each tag, and shows expected and actual once when all rows match", async () => {
    await draw(on, report({ error: missing(eight) }));
    await tab("Sync");
    const card = host.querySelector("section")!;
    expect(card.textContent).toContain("bus-alert");
    expect(card.textContent).toContain("8 fields");
    expect(card.querySelectorAll("li li")).toHaveLength(8);
    expect(card.textContent!.match(/served by the provider/g)).toHaveLength(1);
    expect(card.textContent!.match(/absent/g)).toHaveLength(1);
  });
  it("breaks a tag name only at the dot", async () => {
    await draw(on, report({ error: missing(["bus-alert.gen_mw"]) }));
    await tab("Sync");
    const t = host.querySelector("li li code")!;
    expect(t.textContent).toBe("bus-alert.gen_mw");
    expect(t.querySelectorAll("wbr")).toHaveLength(1);
    expect(t.querySelector("span")!.textContent).toBe("bus-alert");
  });
  it("shows expected and actual for a row only when the rows differ", async () => {
    await draw(on, report({ error: [item({ tag: "a.x", actual: "absent" }), item({ tag: "a.y", actual: "read-only" })] }));
    await tab("Sync");
    const t = host.querySelector("section")!.textContent!;
    expect(t).toContain("absent");
    expect(t).toContain("read-only");
  });
  it("lists the first 20 rows and the rest after Show all", async () => {
    const many = Array.from({ length: 25 }, (_, i) => `e${i % 2}.f${i}`);
    await draw(on, report({ error: missing(many) }));
    await tab("Sync");
    expect(host.querySelectorAll("section li li")).toHaveLength(20);
    await press("Show all (25)");
    expect(host.querySelectorAll("section li li")).toHaveLength(25);
  });
  it("says so when there is no drift, and when Studio only knows the endpoints", async () => {
    await draw(on, { ...report({}), live: false, error: false });
    await tab("Sync");
    expect(host.textContent).toContain("No problems found for rtu-1");
    expect(host.textContent).toContain("Connect to compare tags with the provider");
  });
  it("shows the provider error and a failed fetch", async () => {
    await draw(on, { ...report({}), provider_error: "timeout" }, "rtu-1", "HTTP 500");
    await tab("Sync");
    expect(host.textContent).toContain("timeout");
    expect(host.textContent).toContain("HTTP 500");
  });
  it("Check again asks for a new report, and Copy report copies plain text", async () => {
    const again = vi.fn();
    const write = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", { value: { writeText: write }, configurable: true });
    await act(async () => root.render(createElement(RangePanel, { state: on, host: "rtu-1", sync: { report: report({ error: missing(["a.x"]) }), at: Date.UTC(2026, 11, 10, 12, 0, 0), again } })));
    await tab("Sync");
    await press("Check again");
    expect(again).toHaveBeenCalled();
    await press("Copy report");
    expect(write.mock.calls[0]![0]).toContain("rtu-1: 1 problem in 1 kind");
    expect(write.mock.calls[0]![0]).toContain("a.x");
    expect(host.querySelector("[role=status]")!.textContent).toContain("Copied");
  });
});

describe("side panel", () => {
  const panel = () => host.querySelector("aside")!;
  const handle = () => host.querySelector<HTMLElement>("[role=separator]")!;
  beforeEach(() => localStorage.clear());
  it("has a resize handle with its width, and the arrow keys move it within 320px and 70vw", async () => {
    await draw(on, undefined);
    expect(handle().getAttribute("aria-valuemin")).toBe("320");
    expect(handle().getAttribute("aria-valuemax")).toBe(String(Math.floor(window.innerWidth * 0.7)));
    const w0 = Number(handle().getAttribute("aria-valuenow"));
    const key = (k: string) => act(async () => void handle().dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true })));
    await key("ArrowLeft");
    expect(Number(handle().getAttribute("aria-valuenow"))).toBeGreaterThan(w0);
    await key("Home");
    expect(handle().getAttribute("aria-valuenow")).toBe("320");
    await key("ArrowRight");
    expect(handle().getAttribute("aria-valuenow")).toBe("320");
    expect(localStorage.getItem("ff.rangePanel.width")).toBe("320");
    expect((panel() as HTMLElement).style.getPropertyValue("--pw")).toBe("320px");
  });
  it("keeps the width after a reload", async () => {
    localStorage.setItem("ff.rangePanel.width", "500");
    await draw(on, undefined);
    expect(handle().getAttribute("aria-valuenow")).toBe("500");
  });
  it("Expand widens the panel and Restore brings it back", async () => {
    await draw(on, undefined);
    await press("Expand panel");
    expect(panel().classList.contains("expanded")).toBe(true);
    await press("Restore panel size");
    expect(panel().classList.contains("expanded")).toBe(false);
  });
  it("Collapse hides the content to a rail with a Show panel button", async () => {
    await draw(on, undefined);
    await press("Collapse panel");
    expect(panel().classList.contains("collapsed")).toBe(true);
    expect(host.querySelector("[role=tablist]")).toBeNull();
    await press("Show panel");
    expect(host.querySelector("[role=tablist]")).not.toBeNull();
  });
});

describe("Test tab", () => {
  type S = TestResult["steps"][number];
  const step = (o: Partial<S> & { step: S["step"] }): S => ({ status: "pass", title: o.step + " title", endpoint: null, ms: 5, summary: o.step + " summary", kind: null, items: [], endpoints: [], ok: (o.status ?? "pass") === "pass", detail: "", ...o });
  const result = (...steps: S[]): TestResult => ({ host: "rtu-1", ok: steps.every((s) => s.ok), steps });
  const hop = (endpoint: string, status: "ok" | "refused" = "ok") => ({ endpoint, status, ms: 3, error: status === "ok" ? "" : "connection refused" });
  const pass = result(
    step({ step: "reach", title: "Studio reaches the device", summary: "3 endpoints", endpoints: [hop("tcp://p:5555"), hop("tcp://a:1340"), hop("tcp://a:20000")] }),
    step({ step: "query", title: "The provider answers QUERY", endpoint: "tcp://p:5555", summary: "9 tags" }),
    step({ step: "read_all", title: "Every configured tag is served", summary: "9 of 9 tags read" }),
    step({ step: "control", title: "The device reports its status", summary: "cycle 3" }),
  );
  const fail = result(
    step({ step: "reach", summary: "3 endpoints" }),
    step({ step: "query", summary: "9 tags" }),
    step({ step: "read_all", title: "Every configured tag is served", status: "fail", kind: "missing_on_provider", summary: "1 of 9 tags read", items: [...Array(8).keys()].map((i) => ({ tag: `bus-alert.f${i}`, error: "the provider does not serve this tag" })).concat([{ tag: "ghost.level", error: "the provider does not serve this tag" }]) }),
    step({ step: "control", status: "not_run", summary: "its endpoint did not accept a connection" }),
  );
  const open = async (r: TestResult) => {
    h.api.mockResolvedValue(r);
    await draw(on, undefined);
    await tab("Test");
    await press("Run test");
  };
  it("a pass shows a summary and one card for each step in run order, with endpoints one for each line", async () => {
    await open(pass);
    expect(h.api).toHaveBeenCalledWith("POST", "/api/range/rtu-1/test?poll=true");
    expect(host.querySelector("[aria-label='Test summary']")!.textContent).toContain("4 of 4 checks passed.");
    expect([...host.querySelectorAll("section h3")].map((x) => x.textContent)).toEqual(["Studio reaches the device", "The provider answers QUERY", "Every configured tag is served", "The device reports its status"]);
    expect(host.querySelectorAll("section")[0]!.textContent).toContain("Pass");
    expect(host.querySelectorAll("table")).toHaveLength(0);
    expect(host.querySelectorAll("[aria-label=Endpoints] li")).toHaveLength(3);
    expect(host.textContent).toContain("tcp://p:5555");
    expect(host.textContent).toContain("9 of 9 tags read");
    expect([...host.querySelectorAll("button")].some((b) => b.textContent === "Run again")).toBe(true);
  });
  it("a fail keeps the later steps, groups the failing tags with the reason of each, and gives the help text", async () => {
    await open(fail);
    expect(host.querySelector("[aria-label='Test summary']")!.textContent).toContain("2 of 4 checks passed. The main problem: tags the provider does not serve.");
    const cards = host.querySelectorAll("section");
    expect(cards).toHaveLength(4);
    const read = cards[2]!;
    expect(read.textContent).toContain("Fail");
    expect(read.textContent).toContain("What this means");
    expect(read.textContent).toContain("What to check");
    expect(read.textContent).toContain("bus-alert · 8 fields");
    expect(read.textContent).toContain("ghost · 1 field");
    expect(read.querySelectorAll("li li")).toHaveLength(9);
    expect(read.textContent).toContain("the provider does not serve this tag");
    expect(read.querySelector("li li code")!.querySelectorAll("wbr")).toHaveLength(1);
  });
  it("a step that did not run says Not run and why, with no help text", async () => {
    await open(fail);
    const c = host.querySelectorAll("section")[3]!;
    expect(c.textContent).toContain("Not run");
    expect(c.textContent).toContain("Not run: its endpoint did not accept a connection.");
    expect(c.textContent).not.toContain("What to check");
  });
  it("a failed reach lists each endpoint as ok or refused with its time", async () => {
    await open(result(step({ step: "reach", status: "fail", kind: "refused", summary: "x", endpoints: [hop("tcp://p:5555"), hop("tcp://a:20000", "refused")] })));
    const li = [...host.querySelectorAll("[aria-label=Endpoints] li")].map((x) => x.textContent!);
    expect(li[0]).toContain("ok");
    expect(li[1]).toContain("refused");
    expect(li[1]).toContain("3 ms");
    expect(host.textContent).toContain("The endpoint refuses the connection");
  });
  it("says a poll can cost another master its session, and shows one card for each polled port with its points", async () => {
    const poll = (title: string, endpoint: string) => step({ step: "poll", title, endpoint, status: "fail", kind: "poll_bad", summary: "1 of 2 points ok", items: [{ tag: "var_x (analog-input 0)", error: "bad: the master read 1, the control port says 2" }] });
    await open(result(poll("DNP3 master poll", "tcp://a:20000"), poll("IEC 104 master poll", "tcp://a:2404")));
    expect(host.textContent).toContain("A device with room for one master may refuse this session or drop its other master.");
    expect([...host.querySelectorAll("section h3")].map((x) => x.textContent)).toEqual(["DNP3 master poll", "IEC 104 master poll"]);
    expect(host.textContent).toContain("The protocol port serves another value");
    expect(host.textContent).toContain("bad: the master read 1, the control port says 2");
    // a point is not a provider element: no group heading repeats it
    expect(host.textContent).not.toContain("1 field");
  });
  it("polls IEC 104 only when its box is ticked, and shows no box for a host without it", async () => {
    await open(pass);
    expect(host.querySelector("input[type=checkbox]")).toBeNull();
    const n = on.range!.nodes.find((x) => x.host === "rtu-1")!;
    const before = n.endpoints.protocols;
    n.endpoints.protocols = [["iec60870-5-104", "tcp://a:2404"]];
    try {
      await draw(on, undefined);
      const box = host.querySelector<HTMLInputElement>("input[type=checkbox]")!;
      expect([box.checked, box.closest("label")!.textContent!.trim()]).toEqual([false, "Also poll IEC 104"]);
      await act(async () => box.click());
      await press("Run again");
      expect(h.api).toHaveBeenLastCalledWith("POST", "/api/range/rtu-1/test?poll=true&iec104=true");
    } finally {
      n.endpoints.protocols = before;
    }
  });
  it("Open the Sync tab leads to the Sync tab for missing tags", async () => {
    await open(fail);
    await press("Open the Sync tab");
    expect(host.querySelector("[role=tab][aria-selected=true]")!.textContent).toBe("Sync");
  });
  it("Show all lists the rest of a long list of failing tags", async () => {
    const items = [...Array(25).keys()].map((i) => ({ tag: `e${i % 3}.f${i}`, error: "bad" }));
    await open(result(step({ step: "read_all", status: "fail", kind: "missing_on_provider", items })));
    expect(host.querySelectorAll("section li li")).toHaveLength(20);
    await press("Show all (25)");
    expect(host.querySelectorAll("section li li")).toHaveLength(25);
  });
  it("Copy report copies a plain-text report with the steps and the tags", async () => {
    const write = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", { value: { writeText: write }, configurable: true });
    await open(fail);
    await press("Copy report");
    const t = write.mock.calls[0]![0] as string;
    expect(t).toContain("Test of rtu-1");
    expect(t).toContain("2 of 4 checks passed.");
    expect(t).toContain("Every configured tag is served: Fail");
    expect(t).toContain("ghost.level: the provider does not serve this tag");
    expect(t).toContain("Not run: its endpoint did not accept a connection");
    expect(t).toContain("What to check:");
    expect(host.querySelector("[role=status]")!.textContent).toContain("Copied");
  });
  it("needs Connect first", async () => {
    await draw(loaded, undefined);
    await tab("Test");
    expect(host.textContent).toContain("Connect first");
    expect([...host.querySelectorAll("button")].find((b) => b.textContent === "Run test")!.disabled).toBe(true);
  });
  it("shows the reason when the run fails", async () => {
    h.api.mockRejectedValue(new Error("409 conflict"));
    await draw(on, undefined);
    await tab("Test");
    await press("Run test");
    expect(host.textContent).toContain("409 conflict");
  });
  it("keeps the result of one host when another is shown", async () => {
    await open(pass);
    await draw(on, undefined, "rtu-2");
    expect(host.querySelectorAll("section")).toHaveLength(0);
    await draw(on, undefined, "rtu-1");
    expect(host.querySelectorAll("section")).toHaveLength(4);
  });
});

describe("useRange", () => {
  let st: ReturnType<typeof useRange>;
  const Probe = () => ((st = useRange()), null);
  beforeEach(() => {
    h.api.mockImplementation(async (_m: string, p: string) => {
      if (p.startsWith("/api/range/events")) return { events: [], values: {}, last: 0 };
      if (p === "/api/range/connect" || p === "/api/range/disconnect") return { connected: p.endsWith("/connect") };
      if (p === "/api/range") return range;
      return {};
    });
  });
  it("Connect posts and the state follows, then status events set the health", async () => {
    await act(async () => root.render(createElement(Probe)));
    expect(st.state.connected).toBe(false);
    await act(async () => st.setConnected(true));
    expect(h.api).toHaveBeenCalledWith("POST", "/api/range/connect");
    expect(st.state.connected).toBe(true);
    await act(async () => emitRange({ kind: "status", host: "rtu-1", state: "down", detail: "timeout", n: 1 }));
    expect(st.state.health["rtu-1"]).toBe("down");
    await act(async () => st.setConnected(false));
    expect(h.api).toHaveBeenCalledWith("POST", "/api/range/disconnect");
    expect(st.state.connected).toBe(false);
  });
  it("a failed load shows its error, and the next good load clears it", async () => {
    h.api.mockRejectedValue(new Error("HTTP 502"));
    await act(async () => root.render(createElement(Probe)));
    expect(st.state.error).toBe("HTTP 502");
    h.api.mockImplementation(async (_m: string, p: string) => (p === "/api/range" ? range : { events: [], values: {}, last: 0 }));
    await act(async () => emitRange({ kind: "resync", n: 0 }));
    expect(st.state.error).toBeUndefined();
  });
  it("a resync event loads the range again", async () => {
    await act(async () => root.render(createElement(Probe)));
    const n = h.api.mock.calls.filter((c) => c[1] === "/api/range").length;
    await act(async () => emitRange({ kind: "resync", n: 0 }));
    expect(h.api.mock.calls.filter((c) => c[1] === "/api/range").length).toBe(n + 1);
  });
  it("useSync asks for the sync report once there is a range, and again when Connect changes", async () => {
    let sy: ReturnType<typeof useSync>;
    const Q = ({ connected }: { connected: boolean }) => ((sy = useSync(range, connected)), null);
    h.api.mockImplementation(async () => report({ error: [item({})] }));
    await act(async () => root.render(createElement(Q, { connected: false })));
    expect(h.api).toHaveBeenCalledTimes(1);
    expect(h.api).toHaveBeenCalledWith("GET", "/api/range/sync");
    expect(sy!.report!.groups.error).toHaveLength(1);
    await act(async () => root.render(createElement(Q, { connected: true })));
    expect(h.api).toHaveBeenCalledTimes(2);
    h.api.mockRejectedValue(new Error("HTTP 500"));
    await act(async () => root.render(createElement(Q, { connected: false })));
    expect(sy!.error).toBe("HTTP 500");
  });
  it("useSync asks for nothing without a range", async () => {
    const Q = () => (useSync(null, false), null);
    await act(async () => root.render(createElement(Q)));
    expect(h.api).not.toHaveBeenCalled();
  });
});

describe("driftCounts", () => {
  it("counts the items of each host and leaves out range-wide ones", () => {
    const r = report({ error: [item({}), item({ tag: "b" })], warn: [item({ host: "rtu-2", severity: "warn" }), item({ host: "" })] });
    expect(driftCounts(r)).toEqual({ "rtu-1": 2, "rtu-2": 1 });
    expect(driftCounts(undefined)).toEqual({});
  });
});

describe("Running config card", () => {
  const sha = (c: string) => c.repeat(64);
  const with_ = (c: Omit<SyncReport["configs"][string], "push" | "undo">): SyncReport => ({ ...report({}), configs: { "rtu-1": { ...c, push: null, undo: false } } });
  const card = () => host.querySelector("[aria-label='Running config']");

  it("says same, different or unknown with a mark, words and 12 characters of both hashes", async () => {
    await draw(on, with_({ state: "same", why: null, file_sha256: sha("a"), device_sha256: sha("a") }));
    await tab("Sync");
    expect(card()!.querySelector(".mark.pass")).not.toBeNull();
    expect(card()!.textContent).toContain("The device runs the file that Studio has.");
    expect(card()!.textContent).toContain("File aaaaaaaaaaaa, device aaaaaaaaaaaa");
    expect(card()!.textContent).not.toContain(sha("a").slice(0, 13));
    await draw(on, with_({ state: "different", why: null, file_sha256: sha("a"), device_sha256: sha("b") }));
    expect(card()!.querySelector(".mark.warn")).not.toBeNull();
    expect(card()!.textContent).toContain("The device runs another config than the file.");
    expect(card()!.textContent).toContain("device bbbbbbbbbbbb");
    expect(host.querySelector("[aria-label='Sync summary']")!.textContent).toContain("No tag problems found for rtu-1");
    await draw(on, with_({ state: "unknown", why: "timeout", file_sha256: sha("a"), device_sha256: null }));
    expect(card()!.querySelector(".mark.info")).not.toBeNull();
    expect(card()!.textContent).toContain("Unknown: timeout");
    expect(card()!.textContent).toContain("device not known");
  });

  it("is in the copied report, and a host with no config has no card", async () => {
    const written = vi.fn(() => Promise.resolve());
    vi.stubGlobal("navigator", { clipboard: { writeText: written } });
    await draw(on, with_({ state: "different", why: null, file_sha256: sha("a"), device_sha256: sha("b") }));
    await tab("Sync");
    await press("Copy report");
    expect(written).toHaveBeenCalledWith(expect.stringMatching(/^No tag problems found for rtu-1\n/));
    expect(written).toHaveBeenCalledWith(expect.stringContaining("Running config\n  The device runs another config than the file.\n  File aaaaaaaaaaaa, device bbbbbbbbbbbb"));
    await draw(on, report({}));
    expect(card()).toBeNull();
    vi.unstubAllGlobals();
  });
});

describe("Push config", () => {
  const sha = (c: string) => c.repeat(64);
  const config = (o: Partial<SyncReport["configs"][string]> = {}): SyncReport["configs"][string] => ({
    state: "different", why: null, file_sha256: sha("a"), device_sha256: sha("b"), push: { path: "/live/rtu-1/config.xml", why: null }, undo: false, ...o,
  });
  const withConfig = (c = config()): SyncReport => ({ ...report({}), configs: { "rtu-1": c, "rtu-2": c } });
  const armed = (hosts = ["rtu-1", "rtu-2"]) => ({ armed: { hosts, endsAt: Date.now() + 60_000 }, arm: vi.fn(), disarm: vi.fn(), lost: vi.fn() });
  const again = vi.fn();
  const show = (c = config(), arm: ReturnType<typeof armed> | undefined = armed(), state = on, hostName = "rtu-1") =>
    act(async () => root.render(createElement(RangePanel, { state, host: hostName, sync: { report: withConfig(c), again }, arm })));
  const btn = (label: string) => [...host.querySelectorAll("button")].find((b) => b.textContent === label);
  const confirm = () => host.querySelector("[aria-label='Confirm push']");
  const later = (ms: number) => act(async () => void vi.advanceTimersByTime(ms));
  beforeEach(() => {
    again.mockReset();
    h.api.mockResolvedValue({ host: "rtu-1", sha256: sha("a") });
  });
  afterEach(() => vi.useRealTimers());

  it("is there only for a path and a state other than same, and undo only when there is one", async () => {
    await show(config({ push: null }));
    await tab("Sync");
    expect(host.textContent).toContain("Studio has no push path for this host. Add push: to range.yaml.");
    expect(btn("Push config")).toBeUndefined();
    await show(config({ state: "same", device_sha256: sha("a") }));
    expect(btn("Push config")).toBeUndefined();
    expect(btn("Undo last push")).toBeUndefined();
    await show(config({ state: "same", undo: true }));
    expect(btn("Undo last push")!.disabled).toBe(false);
    await show();
    expect(btn("Push config")!.disabled).toBe(false);
    await show(config({ state: "unknown", device_sha256: null }));
    expect(btn("Push config")!.disabled).toBe(false);
  });

  it("is disabled with the reason: not armed, another host armed, not connected, a bad path", async () => {
    await show(config(), armed(["rtu-2"]));
    await tab("Sync");
    expect(btn("Push config")!.disabled).toBe(true);
    expect(host.textContent).toContain("Arm this host first (Arm tab).");
    await show(config(), null as never); // no arm control at all
    expect(btn("Push config")!.disabled).toBe(true);
    await show(config(), armed(), loaded);
    expect(btn("Push config")!.disabled).toBe(true);
    expect(host.textContent).toContain("Connect first.");
    await show(config({ push: { path: "/live/x", why: "/live: the folder is not writable" }, undo: true }));
    expect(btn("Push config")!.disabled).toBe(true);
    expect(btn("Undo last push")!.disabled).toBe(true);
    expect(host.textContent).toContain("the folder is not writable");
  });

  it("asks first, naming the host, both paths and both hashes, and sends the hash the person saw", async () => {
    await show();
    await tab("Sync");
    await press("Push config");
    const text = confirm()!.textContent!;
    const file = range.nodes.find((n) => n.host === "rtu-1")!.config!.path;
    for (const s of ["rtu-1", file, "/live/rtu-1/config.xml", "File aaaaaaaaaaaa, device bbbbbbbbbbbb", "restarts", "ledger is lost"]) expect(text).toContain(s);
    expect(text).not.toContain("Studio cannot check the result");
    expect(h.api).not.toHaveBeenCalledWith("POST", "/api/range/rtu-1/push", expect.anything());
    await press("Cancel");
    expect(confirm()).toBeNull();
    await press("Push config");
    await show(config({ file_sha256: sha("c") })); // the file changes while the confirm is open
    await press("Push to rtu-1");
    expect(h.api).toHaveBeenCalledWith("POST", "/api/range/rtu-1/push", { sha256: sha("a") });
  });

  it("asks sync 1 s after each answer until the device reports the new hash", async () => {
    vi.useFakeTimers();
    await show();
    await tab("Sync");
    await press("Push config");
    await press("Push to rtu-1");
    again.mockClear();
    await later(1000);
    expect(again).toHaveBeenCalledTimes(1);
    await later(1000); // no answer yet: no second ask
    expect(again).toHaveBeenCalledTimes(1);
    await show(); // an answer, still the old hash
    await later(1000);
    expect(again).toHaveBeenCalledTimes(2);
    await show(config({ state: "same", device_sha256: sha("a") }));
    expect(host.textContent).toContain("The device reports the new hash.");
    await later(20_000);
    expect(again).toHaveBeenCalledTimes(2);
    expect(host.textContent).not.toContain("did not report");
  });

  it("says so after 15 s without the new hash", async () => {
    vi.useFakeTimers();
    await show();
    await tab("Sync");
    await press("Push config");
    await press("Push to rtu-1");
    await later(14_999);
    expect(host.textContent).not.toContain("did not report");
    await later(1);
    expect(host.textContent).toContain("The device did not report the new hash. Check that watch watches this path.");
    expect(btn("Push config")!.disabled).toBe(false);
  });

  it("does not wait for a hash from a host with no control endpoint", async () => {
    const blind = { ...on, range: { ...range, nodes: range.nodes.map((n) => ({ ...n, endpoints: { ...n.endpoints, control: null } })) } };
    await show(config(), armed(), blind);
    await tab("Sync");
    await press("Push config");
    expect(confirm()!.textContent).toContain("Studio cannot check the result: this host has no control endpoint");
    await press("Push to rtu-1");
    expect(host.textContent).toContain("Written. Studio cannot see the hash of this host: it has no control endpoint.");
    expect(host.textContent).not.toContain("Waiting for the device");
  });

  it("undoes with the same confirm, and shows a refusal", async () => {
    const arm = armed();
    await show(config({ undo: true }), arm);
    await tab("Sync");
    await press("Undo last push");
    expect(host.querySelector("[aria-label='Confirm undo']")!.textContent).toContain("/live/rtu-1/config.xml");
    h.api.mockRejectedValueOnce(new ApiError(403, "the host is outside the arm scope"));
    await press("Undo on rtu-1");
    expect(h.api).toHaveBeenCalledWith("POST", "/api/range/rtu-1/push/undo", {});
    expect(host.textContent).toContain("outside the arm scope");
    expect(arm.lost).toHaveBeenCalled();
  });

  it("drops the confirm and the wait when another host is selected", async () => {
    await show();
    await tab("Sync");
    await press("Push config");
    await show(config(), armed(), on, "rtu-2");
    expect(confirm()).toBeNull();
    await show();
    expect(confirm()).toBeNull();
    await press("Push config");
    await press("Push to rtu-1");
    expect(host.textContent).toContain("Waiting for the device");
    await show(config(), armed(), on, "rtu-2");
    expect(host.textContent).not.toContain("Waiting for the device");
  });
});
