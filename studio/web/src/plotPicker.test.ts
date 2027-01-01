import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { describe, expect, it } from "vitest";
import type { TagInfo } from "./api";
import type { TagGroup } from "./tagGroups";
import { Lanes, matches, MAX_LANES, MAX_SELECT_SHOWN, narrower, Plot, PlotTagPicker } from "./PlotChart";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const tg = (tag: string): TagInfo => ({ tag, kind: "analog", writable: false, min: null, max: null, refused: null });
const sw = (tag: string): TagInfo => ({ ...tg(tag), kind: "binary" });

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
  it("takes * for any text and ? for one character, over the whole tag", () => {
    expect(matches("branch-1_7-8.active", "*.active")).toBe(true);
    expect(matches("branch-1_7-8.active_mw", "*.active")).toBe(false);
    expect(matches("Bus-7.Active", "bus-?.ACTIVE")).toBe(true);
    expect(matches("bus-17.active", "bus-?.active")).toBe(false);
    expect(matches("xbus-7.active", "bus-*")).toBe(false);
    // a dot is a dot, and a plain word beside a pattern still has to occur
    expect(matches("bus-7xactive", "*.active")).toBe(false);
    expect(matches("bus-7.active", "*.active bus")).toBe(true);
    expect(matches("load-7.active", "*.active bus")).toBe(false);
    expect(matches("a(1.p", "a(*")).toBe(true);
  });
  it("filters 5000 tags well inside a frame budget", () => {
    const all = Array.from({ length: 5000 }, (_, i) => `bus${i}.v_pu`);
    const t0 = performance.now();
    const n = all.filter((x) => matches(x, "bus 49 v")).length;
    expect(n).toBeGreaterThan(0);
    expect(performance.now() - t0).toBeLessThan(100); // measured a few ms; wide margin for CI
  });
});

function mount(tags: TagInfo[], start: string[] = [], groups?: TagGroup[]) {
  const host = document.createElement("div");
  document.body.append(host);
  let picked = start;
  let live = groups;
  const root = createRoot(host);
  const draw = () => root.render(createElement(PlotTagPicker, { tags, picked, groups: live, onChange: (n: string[]) => { picked = n; act(draw); } }));
  act(draw);
  const btn = (name: string) => [...host.querySelectorAll("button")].find((b) => b.textContent === name)!;
  const type = (v: string) => {
    const el = host.querySelector<HTMLInputElement>('[aria-label="Filter plot tags"]')!;
    act(() => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(el, v);
      el.dispatchEvent(new Event("input", { bubbles: true }));
    });
  };
  const group = (label: string) => {
    const el = host.querySelector<HTMLSelectElement>('[aria-label="Tag group"]')!;
    act(() => {
      el.value = [...el.options].find((o) => o.text.startsWith(label))!.value;
      el.dispatchEvent(new Event("change", { bubbles: true }));
    });
  };
  const rows = () => [...host.querySelectorAll(".chips input")].length;
  return { host, btn, regroup: (g?: TagGroup[]) => { live = g; act(draw); }, type, group, rows, picked: () => picked, count: () => host.querySelector("[aria-live]")!.textContent };
}

describe("PlotTagPicker", () => {
  const many = Array.from({ length: 40 }, (_, i) => tg(`bus${i}.v`)).concat([tg("gen1.p"), tg("gen2.p")]);
  it("counts, picks what is shown, clears, keeps picks across filters", () => {
    const m = mount(many);
    expect(m.count()).toBe("42 of 42");
    m.type("gen");
    expect(m.count()).toBe("2 of 42");
    act(() => m.btn("Select shown").click());
    m.type("bus1");
    expect(m.count()).toBe("11 of 42");
    act(() => m.btn("Select shown").click());
    expect(m.picked().length).toBe(13);
    act(() => m.btn("Clear").click());
    expect(m.picked()).toEqual([]);
  });
  it("says before the click that the shown tags do not fit, and never picks a part of them", () => {
    const m = mount(many, ["gen1.p"]);
    m.type("bus");
    expect(m.host.textContent).toContain("40 number tags shown and 1 picked, a plot holds 24. Narrow the list with the filter.");
    expect(m.btn("Select shown").disabled).toBe(true);
    act(() => m.btn("Select shown").click());
    expect(m.picked()).toEqual(["gen1.p"]);
    m.type("bus1");
    expect(m.host.querySelector(".over")).toBeNull();
    expect(m.btn("Select shown").disabled).toBe(false);
  });
  it("offers a filter that does fit, on/off tags before numbers, and a click sets it", () => {
    const grid = Array.from({ length: 60 }, (_, i) => [tg(`bus-${i}.voltage`), sw(`bus-${i}.active`)]).flat();
    const m = mount([...grid, tg("gen.p")], [], [{ label: "bus", tags: grid.map((t) => t.tag) }]);
    m.group("bus");
    expect(m.host.textContent).toContain("60 number tags shown, a plot holds 24. Narrow the list, for example *.active");
    act(() => m.btn("*.active").click());
    expect(m.count()).toBe("60 of 121");
    act(() => m.btn("Select shown").click());
    expect(m.picked()).toHaveLength(60);
    expect(m.picked().every((t) => t.endsWith(".active"))).toBe(true);
  });
  it("holds more on/off tags than numbers, and says so past that", () => {
    const m = mount(Array.from({ length: MAX_LANES + 1 }, (_, i) => sw(`k${i}.on`)));
    expect(m.host.textContent).toContain(`${MAX_LANES + 1} on/off tags shown, a plot holds ${MAX_LANES}`);
    m.type("*0.on");
    act(() => m.btn("Select shown").click());
    expect(m.picked()).toHaveLength(21);
  });
  it("narrower finds nothing when no ending helps", () => {
    expect(narrower(many.slice(0, 40))).toBeUndefined();
    expect(narrower([])).toBeUndefined();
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
  it("shows the row-cap notice", () => {
    const m = mount(Array.from({ length: 5000 }, (_, i) => tg(`t${i}`)));
    expect(m.host.textContent).toContain("Showing the first 200");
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
  const abc = ["a.x", "b.x", "c.x"].map(tg);
  const ab = [{ label: "ab", tags: ["a.x", "b.x"] }];
  it("a group narrows the shown tags and Select shown picks them", () => {
    const m = mount(abc, [], ab);
    m.group("ab");
    act(() => m.btn("Select shown").click());
    expect(m.picked()).toEqual(["a.x", "b.x"]);
  });
  it("the group and the text filter both apply", () => {
    const m = mount(abc, [], ab);
    m.group("ab");
    m.type("b");
    expect(m.count()).toBe("1 of 3");
  });
  it("fills a plot up to exactly its cap", () => {
    const t = Array.from({ length: MAX_SELECT_SHOWN + 1 }, (_, i) => tg(`t${i}.x`));
    const m = mount(t, [], [{ label: "fits", tags: t.slice(1).map((x) => x.tag) }]);
    expect(m.btn("Select shown").disabled).toBe(true);
    m.group("fits");
    act(() => m.btn("Select shown").click());
    expect(m.picked()).toHaveLength(MAX_SELECT_SHOWN);
  });
  it("a chosen group that leaves groups[] falls back to all tags", () => {
    const m = mount(abc, [], ab);
    m.group("ab");
    expect(m.count()).toBe("2 of 3");
    m.regroup([{ label: "other", tags: ["c.x"] }]);
    expect(m.host.querySelector<HTMLSelectElement>('[aria-label="Tag group"]')!.value).toBe("");
    expect(m.count()).toBe("3 of 3");
  });
  it("draws no group select without groups", () => {
    expect(mount(abc).host.querySelector('[aria-label="Tag group"]')).toBeNull();
    expect(mount(abc, [], []).host.querySelector('[aria-label="Tag group"]')).toBeNull();
  });
});

describe("plots", () => {
  const draw = (el: ReturnType<typeof createElement>) => {
    const host = document.createElement("div");
    act(() => createRoot(host).render(el));
    return host;
  };
  it("on/off tags get a lane each: the ones that flipped first, with their state in words", () => {
    const lines = [{ name: "bus-1.active", y: [1, 1, 1] }, { name: "cb_100.close", y: [1, 1, 0] }, { name: "cb_200.close", y: [0, 0, 0] }];
    const host = draw(createElement(Lanes, { title: "On/off tags", t: [0, 1, 2], lines }));
    const lane = [...host.querySelectorAll<SVGElement>(".lane")];
    expect(lane.map((l) => l.dataset.tag)).toEqual(["cb_100.close", "bus-1.active", "cb_200.close"]);
    expect(lane.map((l) => l.lastElementChild!.textContent)).toEqual(["open", "on", "open"]);
    expect(lane.map((l) => l.querySelectorAll("rect").length)).toEqual([1, 1, 0]);
    expect(host.textContent).toContain("1 flipped in this plot");
    expect(host.textContent).toContain("2 did not change");
  });
  it("a plot says why a line has a gap", () => {
    const line = { name: "flow", y: [1, NaN, NaN, 2] };
    const t = [0, 1, 2, 3];
    const label = draw(createElement(Plot, { title: "p", t, lines: [{ ...line, gap: "no reading" }] })).querySelector(".gap text")!;
    expect(label.textContent).toBe("flow: no reading");
    expect(label.childNodes).toHaveLength(1); // the outline of a second piece would cover the end of the first
    expect(draw(createElement(Plot, { title: "p", t, lines: [line] })).querySelector(".gap")).toBeNull();
  });
  it("a plot draws a limit with its name, also when no line comes near it", () => {
    const lines = [{ name: "level", y: [1, 2] }];
    const y = (at: number) => {
      const host = draw(createElement(Plot, { title: "p", t: [0, 1], lines, limit: { at, name: `limit ${at}` } }));
      expect(host.querySelector(".limitline text")!.textContent).toBe(`limit ${at}`);
      return Number(host.querySelector(".limitline line")!.getAttribute("y1"));
    };
    expect(y(3.5)).toBeGreaterThan(0); // inside the chart, above the line
    expect(y(3.5)).toBeLessThan(y(0));
    expect(draw(createElement(Plot, { title: "p", t: [0, 1], lines })).querySelector(".limitline")).toBeNull();
  });
});
