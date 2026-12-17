import { expect, test, type Page } from "@playwright/test";
import { copyDiagram, node, openEditor, pick, rects, removeDiagram, settled, transforms, type Diagram } from "./helpers";

test.describe.configure({ mode: "serial" });
const NINE = "arranged9b";
const LAD = "arrangedlad";

test.afterEach(async ({ request }) => {
  await removeDiagram(request, NINE);
  await removeDiagram(request, LAD);
});

const arrange = (page: Page, item: string) => page.getByRole("button", { name: /^Arrange/ }).click().then(() => page.getByRole("menuitem", { name: item }).click());
// an earlier arrange's toast stays up for 30 s, so wait for one more toast, not for any toast
const toasts = (page: Page) => page.locator(".toast", { hasText: "Arranged" });
const same = async (page: Page, before: Record<string, string>) => JSON.stringify(await transforms(page)) === JSON.stringify(before);

/** Arrange with `item`, wait for the canvas to differ and settle; returns the transforms before. */
async function run(page: Page, item: string) {
  const before = await transforms(page);
  const n = await toasts(page).count();
  await arrange(page, item);
  await expect(toasts(page)).toHaveCount(n + 1);
  await expect.poll(async () => !(await same(page, before))).toBe(true);
  await settled(page);
  // every block must still be drawn: a redraw that loses the measured sizes leaves the canvas blank (ferrofire-js8b)
  await expect(page.locator(".react-flow__node:visible")).toHaveCount(Object.keys(before).length);
  return before;
}

async function undo(page: Page, before: Record<string, string>) {
  await page.locator(".toast .undo").last().click();
  await expect.poll(() => same(page, before)).toBe(true);
}

async function noOverlap(page: Page, count: number) {
  const r = Object.entries(await rects(page));
  expect(r.length).toBe(count);
  for (const [i, [a, p]] of r.entries()) {
    for (const [b, q] of r.slice(i + 1)) {
      expect(p[2]! <= q[0]! || q[2]! <= p[0]! || p[3]! <= q[1]! || q[3]! <= p[1]!, `${a} meets ${b}`).toBe(true);
    }
  }
}

async function open(page: Page, request: Parameters<typeof copyDiagram>[0], from: string, to: string): Promise<Diagram> {
  const d = await copyDiagram(request, from, to);
  await openEditor(page);
  await pick(page, to);
  await expect(node(page, d.blocks[0]!.id)).toBeVisible();
  await settled(page);
  return d;
}

for (const [item, axis] of [["Layered (left to right)", "lr"], ["Layered (top to bottom)", "tb"]] as const) {
  test(`${item} puts a source before its sink, then undo`, async ({ page, request }) => {
    const d = await open(page, request, "ieee9", NINE);
    const before = await run(page, item);
    const r = await rects(page);
    const i = axis === "lr" ? 0 : 1;
    // every wire of the copied diagram runs source then sink, except the one that closes ieee9's ring
    const back: string[] = [];
    for (const w of d.wires) {
      const [a, b] = [w.from.split(".")[0]!, w.to.split(".")[0]!];
      if (!(r[a]![i]! < r[b]![i]!)) back.push(`${a}->${b}`);
    }
    expect(d.wires.length).toBeGreaterThan(0);
    expect(back.length, `back wires: ${back}`).toBeLessThanOrEqual(1);
    await noOverlap(page, d.blocks.length); // every block, connected or not, gets its own place
    await undo(page, before);
  });
}

test("process flow leaves no two blocks overlapping, then undo", async ({ page, request }) => {
  const d = await open(page, request, "lock-and-dam", LAD);
  const before = await run(page, "Process flow");
  await noOverlap(page, d.blocks.length);
  await undo(page, before);
});

test("by subsystem moves blocks, then undo", async ({ page, request }) => {
  const d = await open(page, request, "ieee9", NINE);
  const before = await run(page, "By subsystem");
  // regions run left to right: the grid (buses, loads), then the controls (governors, AGC)
  const r = await rects(page);
  const ids = (t: string[]) => d.blocks.filter((b) => t.includes(b.type)).map((b) => b.id);
  const grid = ids(["bus", "load"]);
  const ctl = ids(["governor", "agc"]);
  expect(grid.length).toBeGreaterThan(0);
  expect(ctl.length).toBeGreaterThan(0);
  expect(Math.max(...grid.map((id) => r[id]![2]!))).toBeLessThan(Math.min(...ctl.map((id) => r[id]![0]!)));
  await undo(page, before);
});

test("force-directed leaves no two blocks overlapping, then undo", async ({ page, request }) => {
  const d = await open(page, request, "ieee9", NINE);
  const before = await run(page, "Force-directed");
  await noOverlap(page, d.blocks.length);
  await undo(page, before);
});

test("geographic places buses by the pasted coordinates, then undo", async ({ page, request }) => {
  const d = await open(page, request, "ieee9", NINE);
  const buses = d.blocks.filter((b) => b.type === "bus").map((b) => b.id);
  // a 3-wide grid: column = index % 3, row = index / 3; the layout is y up (geographic.rs), so row 1 sits above row 0
  const text = buses.map((id, i) => `${id}, ${(i % 3) * 1000}, ${Math.floor(i / 3) * 1000}`).join("\n");
  const before = await transforms(page);
  await page.getByRole("button", { name: /^Arrange/ }).click();
  await page.getByRole("menuitem", { name: "Geographic..." }).click();
  await page.getByRole("textbox", { name: "Coordinates" }).fill(text);
  await page.getByRole("dialog").getByRole("button", { name: "Arrange", exact: true }).click();
  await expect(page.locator(".toast", { hasText: "Arranged" })).toBeVisible();
  await expect.poll(async () => !(await same(page, before))).toBe(true);
  await settled(page);
  const r = await rects(page);
  expect(r[buses[0]!]![0]!).toBeLessThan(r[buses[1]!]![0]!); // column 0 left of column 1
  expect(r[buses[1]!]![0]!).toBeLessThan(r[buses[2]!]![0]!);
  expect(r[buses[3]!]![1]!).toBeLessThan(r[buses[0]!]![1]!); // y up: row 1 is above row 0
  await undo(page, before);
});

test("arrange selection moves only the picked blocks, then undo", async ({ page, request }) => {
  await open(page, request, "ieee9", NINE);
  await run(page, "One-line"); // ieee9's stored layout has blocks stacked on each other, so they cannot be clicked
  const before = await transforms(page);
  await node(page, "gen_1").click();
  await node(page, "gen_2").click({ modifiers: ["Shift"] });
  await expect(page.getByRole("button", { name: "Arrange selection ▾" })).toBeVisible();
  const n = await toasts(page).count();
  await arrange(page, "Layered (left to right)");
  await expect(toasts(page)).toHaveCount(n + 1);
  await expect.poll(async () => !(await same(page, before))).toBe(true);
  await settled(page);
  const after = await transforms(page);
  const moved = Object.keys(after).filter((id) => after[id] !== before[id]);
  expect(moved.length).toBeGreaterThan(0);
  for (const id of moved) expect(["gen_1", "gen_2"], `${id} moved`).toContain(id);
  await undo(page, before);
});
