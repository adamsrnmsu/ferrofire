import { expect, test, type APIRequestContext, type Page } from "@playwright/test";
import { auth, handle, json, node, openEditor, pick, removeDiagram, stopRun } from "./helpers";

const NAME = "subsystem";
const diagram = {
  version: 2,
  dt: 0.1,
  blocks: [
    { id: "speed", type: "constant", params: { value: 2 }, at: [0, 0] },
    { id: "k", type: "gain", params: { gain: 3 }, at: [260, 0] },
    { id: "k2", type: "gain", params: { gain: 4 }, at: [260, 160] },
    { id: "flow", type: "output", params: { tag: "flow" }, at: [560, 0] },
    { id: "head", type: "output", params: { tag: "head" }, at: [560, 160] },
  ],
  wires: [
    { from: "speed.out", to: "k.in" },
    { from: "speed.out", to: "k2.in" },
    { from: "k.out", to: "flow.in" },
  ],
};
interface Stored { subsystems?: { id: string; title?: string; in?: string }[]; blocks: { id: string; in?: string; at?: number[] }[]; wires: { from: string; to: string }[] }
const stored = async (request: APIRequestContext) => ((await (await request.get(`/api/diagrams/${NAME}`, { headers: auth })).json()) as { diagram: Stored }).diagram;
const menu = async (page: Page, id: string, item: string) => {
  await node(page, id).click({ button: "right" });
  await page.getByRole("menuitem", { name: item }).click();
};
const crumbs = (page: Page) => page.getByRole("navigation", { name: "Where you are" });
/** `k` and `k2` in a box, by the menu. */
async function group(page: Page) {
  await node(page, "k").click();
  await node(page, "k2").click({ modifiers: ["Shift"] });
  await menu(page, "k", "Make a subsystem");
  await page.getByLabel("Name", { exact: true }).fill("Pump house");
  await page.getByRole("button", { name: "Make it" }).click();
  await expect(node(page, "pump_house")).toBeVisible();
}
async function drag(page: Page, from: { x: number; y: number }, to: { x: number; y: number }) {
  await page.mouse.move(from.x, from.y);
  await page.mouse.down();
  await page.mouse.move((from.x + to.x) / 2, (from.y + to.y) / 2, { steps: 5 });
  await page.mouse.move(to.x, to.y, { steps: 5 });
  await page.mouse.up();
}
const middle = async (l: ReturnType<typeof node>) => {
  const b = (await l.boundingBox())!;
  return { x: b.x + b.width / 2, y: b.y + b.height / 2 };
};

test.describe.configure({ mode: "serial" });
test.beforeEach(async ({ request, page }) => {
  await removeDiagram(request, NAME);
  expect((await request.post("/api/diagrams", { headers: json, data: { name: NAME, diagram } })).ok()).toBeTruthy();
  await openEditor(page);
  await pick(page, NAME);
});
test.afterEach(async ({ request }) => {
  await stopRun(request, NAME);
  await removeDiagram(request, NAME);
});

test("two blocks go in a box, one undo puts them back, and taking the box away does too", async ({ page, request }) => {
  await group(page);
  await expect(node(page, "k")).toHaveCount(0);
  await expect(node(page, "pump_house")).toContainText("Pump house");
  await expect(node(page, "pump_house")).toContainText("2 blocks");
  await expect(handle(page, "pump_house", "k.out")).toBeVisible();
  await expect(page.locator(".react-flow__edge")).toHaveCount(3);
  // selected, so the inspector tells what it is
  await expect(page.locator("aside.insp h2")).toHaveText("Pump house");
  await expect(page.locator("aside.insp")).toContainText("← speed.out");
  await page.getByRole("button", { name: "Undo", exact: true }).click();
  await expect(node(page, "k")).toBeVisible();
  expect(await stored(request)).toEqual(diagram);
  await group(page);
  await menu(page, "pump_house", "Take the box away");
  await expect(node(page, "k")).toBeVisible();
  expect(await stored(request)).toEqual(diagram);
});

test("blocks picked with Shift and a drag have the menu too", async ({ page }) => {
  const [a, b] = [(await node(page, "k").boundingBox())!, (await node(page, "k2").boundingBox())!];
  await page.keyboard.down("Shift");
  await drag(page, { x: a.x - 8, y: a.y - 8 }, { x: b.x + b.width + 8, y: b.y + b.height + 8 });
  await page.keyboard.up("Shift");
  await page.mouse.click(a.x + 20, a.y + 20, { button: "right" });
  await page.getByRole("menu", { name: "2 blocks" }).getByRole("menuitem", { name: "Make a subsystem" }).click();
  await expect(page.getByRole("dialog")).toContainText("These 2 go in one box");
});

test("a double-click goes in, the names of the ports outside are on the edge, and Back comes out", async ({ page, request }) => {
  await group(page);
  await node(page, "pump_house").locator(".id").dblclick();
  await expect(crumbs(page)).toContainText("subsystem›Pump house");
  await expect(node(page, "k")).toBeVisible();
  await expect(node(page, "flow")).toHaveCount(0);
  await expect(page.locator(".outside")).toHaveText(["speed.out", "flow.in"]);
  // a new block goes in the box that is on show
  await page.getByRole("button", { name: "constant", exact: true }).click();
  await expect.poll(async () => (await stored(request)).blocks.find((b) => b.id === "constant_1")?.in).toBe("pump_house");
  // a box in the box
  await menu(page, "constant_1", "Make a subsystem");
  await page.getByLabel("Name", { exact: true }).fill("Spare");
  await page.keyboard.press("Enter");
  await node(page, "spare").getByRole("button", { name: "Look inside Spare" }).click();
  await expect(crumbs(page)).toContainText("Spare");
  await crumbs(page).getByRole("button", { name: "Pump house" }).click();
  await expect(node(page, "spare")).toBeVisible();
  await page.getByRole("button", { name: "← Back" }).click();
  await expect(crumbs(page)).toHaveCount(0);
  await expect(node(page, "pump_house")).toHaveClass(/selected/);
});

test("a wire dropped on the box asks for the port", async ({ page, request }) => {
  await group(page);
  await drag(page, await middle(handle(page, "head", "in")), await middle(node(page, "pump_house").locator(".ty")));
  const ask = page.getByRole("dialog", { name: "A port in Pump house" });
  // only what fits an input: the outputs inside
  await expect(ask.locator(".portlist button")).toHaveText([/k\.out/, /k2\.out/]);
  await ask.getByRole("button", { name: /k2\.out/ }).click();
  await expect.poll(async () => (await stored(request)).wires).toContainEqual({ from: "k2.out", to: "head.in" });
  await expect(handle(page, "pump_house", "k2.out")).toBeVisible();
  // the wire can be taken off again from out here
  await handle(page, "pump_house", "k2.out").waitFor();
  await page.locator('.react-flow__edge[data-id="k2.out->head.in"]').dispatchEvent("click");
  await page.keyboard.press("Delete");
  await expect.poll(async () => (await stored(request)).wires.length).toBe(3);
});

test("a wire can start at the plus of the box", async ({ page, request }) => {
  await group(page);
  await drag(page, await middle(handle(page, "pump_house", "+")), await middle(handle(page, "head", "in")));
  await page.getByLabel("Filter ports").fill("k2");
  await page.getByRole("dialog").getByRole("button", { name: /k2\.out/ }).click();
  await expect.poll(async () => (await stored(request)).wires).toContainEqual({ from: "k2.out", to: "head.in" });
});

test("duplicate, rename, disable and delete act on the whole box", async ({ page, request }) => {
  await group(page);
  await menu(page, "pump_house", "Duplicate");
  await expect.poll(async () => (await stored(request)).subsystems).toMatchObject([{ id: "pump_house", title: "Pump house" }, { id: "pump_house1", title: "Pump house 2" }]);
  expect((await stored(request)).blocks.filter((b) => b.in === "pump_house1").map((b) => b.id)).toEqual(["k1", "k3"]);
  await menu(page, "pump_house1", "Rename");
  await page.getByLabel("New name").fill("Second house");
  await page.keyboard.press("Enter");
  await expect(node(page, "pump_house1")).toContainText("Second house");
  await menu(page, "pump_house1", "Disable");
  await expect(node(page, "pump_house1")).toContainText("disabled");
  await menu(page, "pump_house1", "Delete");
  await expect(node(page, "pump_house1")).toHaveCount(0);
  await expect.poll(async () => (await stored(request)).blocks.map((b) => b.id)).toEqual(["speed", "k", "k2", "flow", "head"]);
});

test("the issue pill goes to the block in its box, and Arrange works on the canvas on show", async ({ page, request }) => {
  await group(page);
  await page.locator('.react-flow__edge[data-id="speed.out->k2.in"]').dispatchEvent("click");
  await page.keyboard.press("Delete");
  const pill = page.locator(".pill.warn");
  await expect(pill).toContainText("Pump house › k2");
  await pill.click();
  await expect(crumbs(page)).toContainText("Pump house");
  await expect(node(page, "k2")).toHaveClass(/selected/);
  const outer = (await stored(request)).blocks.filter((b) => !b.in);
  await page.getByRole("button", { name: /^Arrange/ }).click();
  await page.getByRole("menuitem", { name: "Layered (top to bottom)" }).click();
  await expect(page.getByText(/Arranged \d blocks?\./)).toBeVisible();
  expect((await stored(request)).blocks.filter((b) => !b.in)).toEqual(outer);
});

test("a run gives the same tags, and the values show inside the box", async ({ page, request }) => {
  await group(page);
  await menu(page, "head", "Delete");
  await page.getByRole("button", { name: "▶ Run live" }).click();
  await expect(page.locator(".pill.live")).toBeVisible();
  const run = (await (await request.get(`/api/diagrams/${NAME}/run`, { headers: auth })).json()) as { values: Record<string, number> };
  expect(run.values.flow).toBe(6);
  await node(page, "pump_house").locator(".id").dblclick();
  await expect(node(page, "k").locator(".vals")).toContainText("out=6");
});

test("a pipe port stands on both edges of the box", async ({ page, request }) => {
  const ops = [
    { op: "add_block", id: "t", type: "tank", params: { area: 10, max_level: 5 }, at: [0, 400] },
    { op: "add_block", id: "v", type: "valve", at: [300, 400] },
    { op: "connect", from: "t.w", to: "v.a" },
    { op: "make_subsystem", id: "wet", title: "Wet", ids: ["t"] },
  ];
  const r = await request.post(`/api/diagrams/${NAME}/ops`, { headers: json, data: { ops } });
  expect(r.ok(), await r.text()).toBeTruthy();
  const box = (await node(page, "wet").boundingBox())!;
  for (const [id, edge] of [["t.w", box.x], ["t.w#b", box.x + box.width]] as const) {
    const h = (await node(page, "wet").locator(`[data-handleid="${id}"]`).boundingBox())!;
    expect(Math.abs(h.x + h.width / 2 - edge), id).toBeLessThan(3);
  }
});
