import { expect, test } from "@playwright/test";
import { auth, json, node, openEditor, pick, removeDiagram } from "./helpers";

const NAME = "block-menu";
const diagram = {
  version: 2,
  dt: 0.1,
  blocks: [
    { id: "c", type: "constant", params: { value: 5 }, at: [0, 0] },
    { id: "s1", type: "sensor", params: { min: 0, max: 10 }, at: [220, 0] },
    { id: "o", type: "output", params: { tag: "meas" }, at: [440, 0] },
  ],
  wires: [
    { from: "c.out", to: "s1.in" },
    { from: "s1.out", to: "o.in" },
  ],
};
const stored = async (request: import("@playwright/test").APIRequestContext) =>
  ((await (await request.get(`/api/diagrams/${NAME}`, { headers: auth })).json()) as { diagram: { blocks: { id: string }[]; wires: unknown[] } }).diagram;

test.describe.configure({ mode: "serial" });
test.beforeEach(async ({ request, page }) => {
  await removeDiagram(request, NAME);
  expect((await request.post("/api/diagrams", { headers: json, data: { name: NAME, diagram } })).ok()).toBeTruthy();
  await openEditor(page);
  await pick(page, NAME);
});
test.afterEach(({ request }) => removeDiagram(request, NAME));

test("right-click opens the menu, Delete removes the block and its wires", async ({ page, request }) => {
  await node(page, "s1").click({ button: "right" });
  const menu = page.getByRole("menu", { name: "Block s1" });
  await expect(menu).toBeVisible();
  await expect(menu.getByRole("menuitem")).toHaveText([/Edit parameters/, /Duplicate/, /Rename/, /Copy/, /Copy id/, /Make a subsystem/, /Disable/, /Delete/]);
  await menu.getByRole("menuitem", { name: /Delete/ }).click();
  await expect(menu).toBeHidden();
  await expect(node(page, "s1")).toHaveCount(0);
  await expect.poll(async () => (await stored(request)).blocks.map((b) => b.id)).toEqual(["c", "o"]);
  expect((await stored(request)).wires).toEqual([]);
});

test("Shift+F10 opens it, ArrowDown and Enter pick Duplicate, Escape returns focus", async ({ page, request }) => {
  await node(page, "s1").focus();
  await page.keyboard.press("Shift+F10");
  const menu = page.getByRole("menu", { name: "Block s1" });
  await expect(menu.getByRole("menuitem").first()).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(menu).toBeHidden();
  await expect(node(page, "s1")).toBeFocused();
  await page.keyboard.press("Shift+F10");
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("Enter");
  await expect.poll(async () => (await stored(request)).blocks.map((b) => b.id)).toEqual(["c", "s1", "o", "s2"]);
  expect((await stored(request)).wires).toHaveLength(2);
  // the copy, not the original, is the selected block
  await expect(node(page, "s2")).toHaveClass(/selected/);
  await expect(node(page, "s1")).not.toHaveClass(/selected/);
});

test("the menu opened at the bottom-right corner stays inside the viewport", async ({ page }) => {
  const vp = page.viewportSize()!;
  // a real MouseEvent at the very corner (Playwright's dispatchEvent would build a bare Event with no coordinates)
  await page.evaluate(
    ([x, y]) => document.querySelector(".react-flow__node[data-id='o']")!.dispatchEvent(new MouseEvent("contextmenu", { clientX: x, clientY: y, bubbles: true, cancelable: true })),
    [vp.width - 2, vp.height - 2],
  );
  const r = (await page.getByRole("menu", { name: "Block o" }).boundingBox())!;
  // pushed up and left from the pointer, not left at the origin
  expect(r.x).toBeGreaterThan(vp.width / 2);
  expect(r.y).toBeGreaterThan(vp.height / 2);
  expect(r.x + r.width).toBeLessThanOrEqual(vp.width);
  expect(r.y + r.height).toBeLessThanOrEqual(vp.height);
});

test("a click on the pane closes it", async ({ page }) => {
  await node(page, "c").click({ button: "right" });
  await expect(page.getByRole("menu", { name: "Block c" })).toBeVisible();
  await page.mouse.click(600, 600);
  await expect(page.getByRole("menu")).toHaveCount(0);
});

test("Edit parameters goes to the inspector fields", async ({ page }) => {
  await node(page, "s1").click({ button: "right" });
  await page.getByRole("menuitem", { name: "Edit parameters" }).click();
  await expect(page.locator("aside.insp table input").first()).toBeFocused();
});
