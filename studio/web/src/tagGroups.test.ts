import { describe, expect, it } from "vitest";
import type { TagInfo } from "./api";
import { tagGroups } from "./tagGroups";

const tg = (tag: string): TagInfo => ({ tag, kind: "analog", writable: false, min: null, max: null, refused: null });
const reg = [{ name: "breaker", group: "power" }, { name: "bus", group: "power" }, { name: "tank", group: "water" }];
const blocks = [{ id: "br1", type: "breaker" }, { id: "br2", type: "breaker" }, { id: "bus_1", type: "bus" }, { id: "t1", type: "tank" }];

describe("tagGroups", () => {
  it("groups diagram tags by block type, then by family", () => {
    const g = tagGroups([tg("br1.closed"), tg("bus_1.v_pu"), tg("br2.closed"), tg("t1.level")], blocks, reg);
    expect(g).toEqual([
      { label: "breaker", tags: ["br1.closed", "br2.closed"] },
      { label: "bus", tags: ["bus_1.v_pu"] },
      { label: "tank", tags: ["t1.level"] },
      { label: "all power", tags: ["br1.closed", "bus_1.v_pu", "br2.closed"] },
    ]);
  });
  it("groups tags with no block by their leading letters", () => {
    expect(tagGroups([tg("load-1_bus-3.active"), tg("bus-3.voltage"), tg("load-2_bus-4.active"), tg("9x.y")], [], reg)).toEqual([
      { label: "bus", tags: ["bus-3.voltage"] },
      { label: "load", tags: ["load-1_bus-3.active", "load-2_bus-4.active"] },
      { label: "other", tags: ["9x.y"] },
    ]);
  });
  it("puts the on/off tags first, in a group of their own", () => {
    const g = tagGroups([tg("br1.p"), { ...tg("br1.closed"), kind: "binary" }], blocks, reg);
    expect(g).toEqual([{ label: "on/off", tags: ["br1.closed"] }, { label: "breaker", tags: ["br1.p", "br1.closed"] }]);
  });
  it("gives no family group for a family with one type", () => {
    expect(tagGroups([tg("t1.level")], blocks, reg).map((x) => x.label)).toEqual(["tank"]);
  });
  it("groups 5000 tags inside a frame budget", () => {
    const bl = Array.from({ length: 50 }, (_, i) => ({ id: `b${i}`, type: i % 2 ? "breaker" : "bus" }));
    const tags = Array.from({ length: 5000 }, (_, i) => tg(`b${i % 50}.p${i}`));
    const t0 = performance.now();
    const g = tagGroups(tags, bl, reg);
    expect(performance.now() - t0).toBeLessThan(50);
    expect(g.map((x) => x.label)).toEqual(["breaker", "bus", "all power"]);
    expect(g[2]!.tags).toHaveLength(5000);
  });
});
