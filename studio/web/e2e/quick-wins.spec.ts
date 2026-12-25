import { expect, test, type Page } from "@playwright/test";
import { json, node, openEditor, openLadder, pick, plcDiagram, rects, removeDiagram, settled, stopRun } from "./helpers";

const PLC = "e2e-escape";
/** one name for all of them: `openEditor` wants a single name with "ieee9" in it */
const TIDY = "e2e-tidy";
const TEMPLATES = ["ieee9", "ieee14", "banshee-feeder1", "lock-and-dam", "quadruple-tank", "kundur-two-area", "wind-collector", "water-network"];
test.afterEach(async ({ request }) => {
  await stopRun(request, "lock-and-dam");
  for (const n of [PLC, TIDY]) await removeDiagram(request, n);
});

const zoom = (page: Page) => page.locator(".react-flow__viewport").evaluate((v) => new DOMMatrix(getComputedStyle(v).transform).a);
/** The blocks whose whole rectangle is inside the canvas. */
const inView = async (page: Page) => {
  const c = (await page.locator(".react-flow").boundingBox())!;
  return Object.values(await rects(page)).filter(([l, t, r, b]) => l! >= c.x && t! >= c.y && r! <= c.x + c.width && b! <= c.y + c.height).length;
};

for (const t of TEMPLATES) {
  test(`${t} opens with readable names and no block on another`, async ({ page, request }) => {
    expect((await request.post(`/api/templates/${t}/new`, { headers: json, data: { name: TIDY } })).ok()).toBeTruthy();
    await page.setViewportSize({ width: 1440, height: 900 });
    await openEditor(page);
    await pick(page, TIDY);
    expect(await zoom(page)).toBeGreaterThanOrEqual(0.7);
    const r = Object.entries(await rects(page));
    for (const [i, [a, p]] of r.entries())
      for (const [b, q] of r.slice(i + 1)) expect(p[2]! <= q[0]! || q[2]! <= p[0]! || p[3]! <= q[1]! || q[3]! <= p[1]!, `${a} meets ${b}`).toBe(true);
    expect(await inView(page)).toBeGreaterThan(r.length / 3);
    await page.getByRole("button", { name: "Fit View" }).click();
    await expect.poll(() => inView(page)).toBe(r.length);
  });
}

test("zoom buttons work, and only a big diagram has a map", async ({ page }) => {
  await openEditor(page);
  await pick(page, "tank-start-stop");
  await expect(page.locator(".react-flow__minimap")).toHaveCount(0);
  const z = await zoom(page);
  await page.getByRole("button", { name: "Zoom In" }).click();
  await expect.poll(() => zoom(page)).toBeGreaterThan(z);
  await pick(page, "ieee9");
  await expect(page.locator(".react-flow__minimap")).toBeVisible();
});

for (const [button, name] of [["New from template…", "New from template"], ["Import…", "Import a case"]] as const) {
  test(`Escape closes ${name} and gives the focus back`, async ({ page }) => {
    await openEditor(page);
    await page.getByRole("button", { name: button }).click();
    await expect(page.getByRole("dialog", { name })).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(page.getByRole("dialog", { name })).toHaveCount(0);
    await expect(page.getByRole("button", { name: button })).toBeFocused();
  });
}

test("in the ladder Escape closes the tag picker, then clears the selection, then closes the dialog", async ({ page, request }) => {
  await plcDiagram(request, PLC);
  await openLadder(page, PLC);
  const [box, app] = [page.getByRole("dialog"), page.getByRole("application", { name: "Ladder editor" })];
  await page.getByRole("button", { name: "Add rung" }).click();
  await page.getByRole("button", { name: "NO contact" }).click();
  await expect(page.getByRole("combobox", { name: "Tag" })).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(page.getByRole("combobox", { name: "Tag" })).toHaveCount(0);
  await expect(box).toBeVisible();
  await app.focus();
  await page.keyboard.press("ArrowRight");
  await expect(app).toHaveAttribute("aria-activedescendant", /./);
  await page.keyboard.press("Escape");
  await expect(app).not.toHaveAttribute("aria-activedescendant", /./);
  await expect(box).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(box).toHaveCount(0);
});

test("an off switch is gray and named, and the plots stay after Stop", async ({ page }) => {
  await openEditor(page);
  await pick(page, "lock-and-dam");
  await page.getByRole("button", { name: "▶ Run live" }).click();
  const sw = page.getByRole("switch", { name: "br23.closed" });
  await expect(sw).toHaveAttribute("aria-checked", "true");
  const row = page.locator("aside.insp .row", { has: sw });
  await expect(row).toContainText("closed");
  await sw.click();
  await expect(sw).toHaveAttribute("aria-checked", "false");
  await expect(row.locator(".swt")).toHaveText("open");
  await expect(sw).toHaveCSS("background-color", "rgb(100, 116, 139)");
  await page.getByRole("button", { name: "■ Stop" }).click();
  await expect(page.getByRole("button", { name: "▶ Run live" })).toBeVisible();
  await expect(page.locator(".drawer")).toContainText("Last run");
  await expect(page.locator(".drawer svg path[stroke]").first()).toBeAttached();
  await page.getByRole("button", { name: "Simulate" }).click();
  await expect(page.locator(".drawer")).not.toContainText("Last run");
  await page.getByRole("button", { name: "Simulate" }).click();
  await page.getByRole("button", { name: "Close plots" }).click();
  await expect(page.locator(".drawer")).toHaveCount(0);
});

test("the issue pill brings a block outside the view into it", async ({ page, request }) => {
  expect((await request.post("/api/templates/ieee14/new", { headers: json, data: { name: TIDY } })).ok()).toBeTruthy();
  const op = { op: "add_block", id: "far", type: "gain", at: [9000, 9000] };
  expect((await request.post(`/api/diagrams/${TIDY}/ops`, { headers: json, data: { ops: [op] } })).ok()).toBeTruthy();
  await openEditor(page);
  await pick(page, TIDY);
  const inside = async () => {
    const [n, c] = [(await node(page, "far").boundingBox())!, (await page.locator(".react-flow").boundingBox())!];
    return n.x >= c.x && n.y >= c.y && n.x + n.width <= c.x + c.width && n.y + n.height <= c.y + c.height;
  };
  expect(await inside()).toBe(false);
  await page.locator("header .pill.warn").click();
  await settled(page, ".react-flow__viewport");
  await expect.poll(inside).toBe(true);
});
