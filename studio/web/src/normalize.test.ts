import { describe, expect, it } from "vitest";
import { NORMALIZE, NORMALIZE_LABEL, NORMALIZE_UNIT, normalize, ratingTag } from "./normalize";

const known = (...ts: string[]) => (t: string) => ts.includes(t);
const line = (name: string, ...y: number[]) => ({ name, y });
const none = () => undefined;

describe("ratingTag", () => {
  it("takes the mva_max tag of the same block", () => {
    expect(ratingTag("branch-1_8-9.source_mw", known("branch-1_8-9.mva_max", "branch-1_8-9.mw_max"))).toBe("branch-1_8-9.mva_max");
  });
  it("falls back to mw_max", () => {
    expect(ratingTag("generator-1_bus-1.mw", known("generator-1_bus-1.mw_max"))).toBe("generator-1_bus-1.mw_max");
  });
  it("gives none for a tag with no rating, no block, or the rating itself", () => {
    expect(ratingTag("bus-1.voltage", known("bus-2.mva_max"))).toBeUndefined();
    expect(ratingTag("mva_max", known(".mva_max", "mva_max"))).toBeUndefined();
    expect(ratingTag("b.mva_max", known("b.mva_max"))).toBeUndefined();
    expect(ratingTag(".mw", known(".mva_max"))).toBeUndefined();
  });
  it("skips the rating itself for the next one", () => {
    expect(ratingTag("g.mva_max", known("g.mva_max", "g.mw_max"))).toBe("g.mw_max");
  });
});

describe("normalize", () => {
  it("none gives the lines back", () => {
    const ls = [line("a", 1, -2)];
    expect(normalize(ls, "none", none)).toEqual({ lines: ls, skipped: [] });
  });
  it("abs makes every value positive", () => {
    expect(normalize([line("a", -3, 0, 2)], "abs", none).lines).toEqual([line("a", 3, 0, 2)]);
  });
  it("change subtracts the first finite value of each line", () => {
    expect(normalize([line("a", NaN, 10, 12, 7), line("b", -5, -6), line("c", 0, 5)], "change", none).lines).toEqual([
      line("a", NaN, 0, 2, -3),
      line("b", 0, -1),
      line("c", 0, 5),
    ]);
  });
  it("unit maps each line from its own lowest to highest value", () => {
    expect(normalize([line("a", 10, 15, 20, NaN), line("b", -4, 0)], "unit", none).lines).toEqual([line("a", 0, 0.5, 1, NaN), line("b", 0, 1)]);
  });
  it("unit puts a flat line at 0", () => {
    expect(normalize([line("a", 7, 7)], "unit", none).lines).toEqual([line("a", 0, 0)]);
  });
  it("rating gives |value| as a percent of the rating sample by sample", () => {
    const r = (n: string) => (n === "a" ? [200, 100, 0, -50, 0.5] : undefined);
    const out = normalize([line("a", -50, 50, 10, 10, 1), line("b", 1)], "rating", r);
    expect(out.lines).toEqual([line("a", 25, 50, NaN, NaN, 200)]);
    expect(out.skipped).toEqual(["b"]);
  });
});

describe("labels", () => {
  it("has a label and a unit for every mode, and no unit for none", () => {
    for (const m of NORMALIZE) expect(NORMALIZE_LABEL[m]).toBeTruthy();
    expect(NORMALIZE_UNIT.none).toBe("");
    expect(NORMALIZE.filter((m) => m !== "none").every((m) => NORMALIZE_UNIT[m])).toBe(true);
  });
});
