import AxeBuilder from "@axe-core/playwright";
import { expect, test, type APIRequestContext } from "@playwright/test";
import { auth, json, node, openEditor, pick, removeDiagram } from "./helpers";

const NAME = "block-edit";
const OTHER = "block-edit-other";
const diagram = {
  version: 2,
  dt: 0.1,
  blocks: [
    { id: "c", type: "constant", params: { value: 5 }, at: [0, 0] },
    { id: "g1", type: "gain", params: { gain: 2 }, at: [220, 0] },
    { id: "o", type: "output", params: { tag: "meas" }, at: [440, 0] },
  ],
  wires: [
    { from: "c.out", to: "g1.in" },
    { from: "g1.out", to: "o.in" },
  ],
};
interface Stored {
  blocks: { id: string; disabled?: boolean }[];
  wires: { from: string; to: string }[];
}
const stored = async (request: APIRequestContext, name = NAME) => ((await (await request.get(`/api/diagrams/${name}`, { headers: auth })).json()) as { diagram: Stored }).diagram;
const ids = async (request: APIRequestContext, name = NAME) => (await stored(request, name)).blocks.map((b) => b.id);

test.describe.configure({ mode: "serial" });
test.beforeEach(async ({ request, page }) => {
  await removeDiagram(request, NAME);
  await removeDiagram(request, OTHER);
  expect((await request.post("/api/diagrams", { headers: json, data: { name: NAME, diagram } })).ok()).toBeTruthy();
  expect((await request.post("/api/diagrams", { headers: json, data: { name: OTHER } })).ok()).toBeTruthy();
  await openEditor(page);
  await pick(page, NAME);
});
test.afterEach(async ({ request }) => {
  await removeDiagram(request, NAME);
  await removeDiagram(request, OTHER);
});

test("Disable dims the block and its wires, says so, and Enable brings it back", async ({ page, request }) => {
  await node(page, "g1").click({ button: "right" });
  await page.getByRole("menuitem", { name: "Disable" }).click();
  await expect(node(page, "g1")).toContainText("disabled");
  await expect(page.locator(".react-flow__edge.off")).toHaveCount(2);
  await expect.poll(async () => (await stored(request)).blocks[1]!.disabled).toBe(true);
  // its reader lost its driver: the normal error
  await expect(node(page, "o")).toContainText("input `in` is not connected");
  for (const theme of ["dark", "light"]) {
    if ((await page.evaluate(() => document.documentElement.dataset.theme)) !== theme) await page.getByLabel("Toggle theme").click();
    await expect(page.locator("html")).toHaveAttribute("data-theme", theme);
    const results = await new AxeBuilder({ page }).analyze();
    expect(results.violations.map((v) => ({ id: v.id, targets: v.nodes.map((n) => n.target.join(" ")) }))).toEqual([]);
  }
  await node(page, "g1").click({ button: "right" });
  await page.getByRole("menuitem", { name: "Enable" }).click();
  await expect(node(page, "g1")).not.toContainText("disabled");
  await expect(page.locator(".react-flow__edge.off")).toHaveCount(0);
  await expect.poll(async () => (await stored(request)).blocks[1]!.disabled).toBeUndefined();
});

test("Rename: a taken id shows why, Escape cancels, Enter applies with the wires", async ({ page, request }) => {
  const rename = async () => {
    await node(page, "g1").click({ button: "right" });
    await page.getByRole("menuitem", { name: "Rename" }).click();
    return page.getByRole("dialog", { name: "Rename g1" });
  };
  let dialog = await rename();
  await dialog.getByLabel("New id").fill("o");
  await page.keyboard.press("Enter");
  await expect(dialog.getByRole("alert")).toHaveText("block o: duplicate id");
  await page.keyboard.press("Escape");
  await expect(dialog).toBeHidden();
  expect(await ids(request)).toEqual(["c", "g1", "o"]);
  dialog = await rename();
  await dialog.getByLabel("New id").fill("boost");
  await page.keyboard.press("Enter");
  await expect(dialog).toBeHidden();
  await expect(node(page, "boost")).toHaveClass(/selected/);
  await expect
    .poll(async () => (await stored(request)).wires)
    .toEqual([
      { from: "c.out", to: "boost.in" },
      { from: "boost.out", to: "o.in" },
    ]);
});

test("Copy from the menu and Paste on the empty canvas of another diagram, one undo step", async ({ page, request }) => {
  await node(page, "c").click();
  await node(page, "g1").click({ modifiers: ["Shift"] });
  await node(page, "g1").click({ button: "right" });
  await page.getByRole("menu", { name: "2 blocks" }).getByRole("menuitem", { name: "Copy" }).click();
  await page.getByLabel("Diagram", { exact: true }).selectOption(OTHER);
  await expect(page.locator(".react-flow__node")).toHaveCount(0);
  await page.locator(".react-flow__pane").click({ button: "right", position: { x: 200, y: 200 } });
  await page.getByRole("menu", { name: "Canvas" }).getByRole("menuitem", { name: "Paste" }).click();
  await expect.poll(() => ids(request, OTHER)).toEqual(["c1", "g2"]);
  expect((await stored(request, OTHER)).wires).toEqual([{ from: "c1.out", to: "g2.in" }]);
  await page.getByRole("button", { name: "Undo" }).click();
  await expect.poll(() => ids(request, OTHER)).toEqual([]);
});

test("Ctrl+C and Ctrl+V copy the selection; in a text field they stay the field's own", async ({ page, request }) => {
  await node(page, "g1").click();
  await page.keyboard.press("ControlOrMeta+c");
  await page.keyboard.press("ControlOrMeta+v");
  await expect.poll(() => ids(request)).toEqual(["c", "g1", "o", "g2"]);
  await node(page, "g2").click();
  await page.getByPlaceholder(/search/i).first().focus();
  await page.keyboard.press("ControlOrMeta+v");
  // a later canvas paste is the only one that adds a block
  await node(page, "c").click();
  await page.keyboard.press("ControlOrMeta+v");
  await expect.poll(() => ids(request)).toEqual(["c", "g1", "o", "g2", "g3"]);
});
