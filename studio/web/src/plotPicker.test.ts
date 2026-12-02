import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { describe, expect, it } from "vitest";
import type { TagInfo } from "./api";
import { matches, MAX_SELECT_SHOWN, PlotTagPicker } from "./PlotChart";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const tg = (tag: string): TagInfo => ({ tag, kind: "analog", writable: false, min: null, max: null, refused: null });

describe("matches", () => {
  it("is case-insensitive, word-wise, plain text", () => {
    expect(matches("bus7.v_pu", "bus 7 v")).toBe(true);
    expect(matches("Bus7.V_pu", "BUS7")).toBe(true);
    expect(matches("bus7.v_pu", "gen")).toBe(false);
    expect(matches("anything", "")).toBe(true);
    expect(matches("gen(1.p", "gen(1")).toBe(true);
    expect(matches("genx1", ".")).toBe(false);
    expect(matches("a.b", ".")).toBe(true);
  });
  it("filters 5000 tags well inside a frame budget", () => {
    const all = Array.from({ length: 5000 }, (_, i) => `bus${i}.v_pu`);
    const t0 = performance.now();
    const n = all.filter((x) => matches(x, "bus 49 v")).length;
    expect(n).toBeGreaterThan(0);
    expect(performance.now() - t0).toBeLessThan(100); // measured a few ms; wide margin for CI
  });
});

function mount(tags: TagInfo[], start: string[] = []) {
  const host = document.createElement("div");
  document.body.append(host);
  let picked = start;
  const root = createRoot(host);
  const draw = () => root.render(createElement(PlotTagPicker, { tags, picked, onChange: (n: string[]) => { picked = n; act(draw); } }));
  act(draw);
  const btn = (name: string) => [...host.querySelectorAll("button")].find((b) => b.textContent === name)!;
  const type = (v: string) => {
    const el = host.querySelector<HTMLInputElement>('[aria-label="Filter plot tags"]')!;
    act(() => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(el, v);
      el.dispatchEvent(new Event("input", { bubbles: true }));
    });
  };
  const rows = () => [...host.querySelectorAll(".chips input")].length;
  return { host, btn, type, rows, picked: () => picked, count: () => host.querySelector("[aria-live]")!.textContent };
}

describe("PlotTagPicker", () => {
  const many = Array.from({ length: 40 }, (_, i) => tg(`bus${i}.v`)).concat([tg("gen1.p"), tg("gen2.p")]);
  it("counts, caps Select shown, clears, keeps picks across filters", () => {
    const m = mount(many);
    expect(m.count()).toBe("42 of 42");
    m.type("bus");
    expect(m.count()).toBe("40 of 42");
    act(() => m.btn("Select shown").click());
    expect(m.picked().length).toBe(MAX_SELECT_SHOWN);
    expect(m.host.textContent).toContain("capped at 24");
    m.type("gen");
    act(() => m.btn("Select shown").click());
    expect(m.picked().length).toBe(MAX_SELECT_SHOWN); // already at the cap: gen tags not added
    act(() => m.btn("Clear").click());
    expect(m.picked()).toEqual([]);
  });
  it("Picked only lists checked tags; picks survive a filter change", () => {
    const m = mount(many, ["gen1.p"]);
    m.type("bus");
    expect(m.picked()).toEqual(["gen1.p"]);
    m.type("");
    act(() => m.host.querySelector<HTMLInputElement>('.wr input[type="checkbox"]')!.click());
    expect(m.rows()).toBe(1);
  });
  it("a query with no match, or regex characters, shows 0 and an empty list", () => {
    const m = mount(many);
    m.type("gen(1");
    expect(m.count()).toBe("0 of 42");
    expect(m.rows()).toBe(0);
  });
  it("draws at most 200 rows of a large model", () => {
    const m = mount(Array.from({ length: 5000 }, (_, i) => tg(`t${i}`)));
    expect(m.rows()).toBe(200);
    expect(m.count()).toBe("5000 of 5000");
  });
  it("shows the row-cap notice, and clears the cap note when the filter or Picked only changes", () => {
    const m = mount(Array.from({ length: 5000 }, (_, i) => tg(`t${i}`)));
    expect(m.host.textContent).toContain("Showing the first 200");
    act(() => m.btn("Select shown").click());
    expect(m.host.textContent).toContain("capped at 24");
    m.type("t1");
    expect(m.host.textContent).not.toContain("capped at 24");
    act(() => m.btn("Select shown").click());
    expect(m.host.textContent).toContain("capped at 24");
    act(() => m.host.querySelector<HTMLInputElement>('.wr input[type="checkbox"]')!.click());
    expect(m.host.textContent).not.toContain("capped at 24");
  });
  it("Escape on an empty filter closes the picker and focuses the summary", () => {
    const m = mount(many);
    const d = m.host.querySelector("details")!;
    d.open = true;
    const b = m.btn("Select shown");
    b.focus();
    act(() => { b.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true })); });
    expect(d.open).toBe(false);
    expect(document.activeElement).toBe(d.querySelector("summary"));
  });
});
