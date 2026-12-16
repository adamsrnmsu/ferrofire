import { expect, test } from "@playwright/test";
import { auth, copyDiagram, node, openEditor, pick, removeDiagram } from "./helpers";

test.describe.configure({ mode: "serial" });
const NAME = "inspectcopy";

test.beforeEach(async ({ request, page }) => {
  await copyDiagram(request, "ieee9", NAME);
  await openEditor(page);
  await pick(page, NAME);
});
test.afterEach(async ({ request }) => removeDiagram(request, NAME));

// ieee9 nodes overlap; a click on the node's top-left corner lands on it, not on a neighbour
const pickNode = (page: import("@playwright/test").Page, id: string) => node(page, id).click({ position: { x: 3, y: 3 } });

const stored = async (request: import("@playwright/test").APIRequestContext) =>
  (await (await request.get(`/api/diagrams/${NAME}`, { headers: auth })).json()) as { rev: number; diagram: { blocks: { id: string; params?: Record<string, unknown> }[] } };
const param = (d: Awaited<ReturnType<typeof stored>>, id: string, p: string) => d.diagram.blocks.find((b) => b.id === id)!.params?.[p];

test("a numeric edit is stored and advances the revision", async ({ page, request }) => {
  const before = await stored(request);
  await pickNode(page, "gen_1");
  await expect(page.locator(".insp h2")).toHaveText("gen_1");
  const field = page.locator(".insp").getByLabel("pmax", { exact: true });
  await expect(field).toHaveValue("250");
  await field.fill("260");
  await field.blur();
  await expect.poll(async () => param(await stored(request), "gen_1", "pmax")).toBe(260);
  expect((await stored(request)).rev).toBeGreaterThan(before.rev);
  await expect(field).toHaveValue("260");
});

test("every parameter of the block's type has a field labelled by its name", async ({ page, request }) => {
  const reg = (await (await request.get("/api/blocks", { headers: auth })).json()) as { name: string; params: { name: string }[] }[];
  const gen = reg.find((b) => b.name === "generator")!;
  expect(gen.params.length).toBeGreaterThan(0);
  await pickNode(page, "gen_1");
  await expect(page.locator(".insp h2")).toHaveText("gen_1");
  for (const p of gen.params) await expect(page.locator(".insp").getByLabel(p.name, { exact: true })).toHaveCount(1);
});

// ferrofire-1ic: the plan expected a refusal or revert; the editor saves the text and validation flags it
test("a non-number in a number field is kept as text and flagged, and retyping a number clears it", async ({ page, request }) => {
  await expect(page.locator(".pill.ok")).toBeVisible();
  await pickNode(page, "gen_1");
  const field = page.locator(".insp").getByLabel("pmax", { exact: true });
  await field.fill("lots");
  await field.blur();
  // the editor saves what was typed; validation names the problem on the block and in the pill
  await expect.poll(async () => param(await stored(request), "gen_1", "pmax")).toBe("lots");
  await expect(node(page, "gen_1")).toContainText("must be a number");
  await expect(page.locator(".pill.ok")).toHaveCount(0);
  await field.fill("250");
  await field.blur();
  await expect.poll(async () => param(await stored(request), "gen_1", "pmax")).toBe(250);
  await expect(node(page, "gen_1")).not.toContainText("must be a number");
  await expect(page.locator(".pill.ok")).toBeVisible();
});

test("selecting another block shows that block's parameters", async ({ page }) => {
  await pickNode(page, "gen_1");
  await expect(page.locator(".insp h2")).toHaveText("gen_1");
  await expect(page.locator(".insp").getByLabel("pmax", { exact: true })).toHaveValue("250");
  await pickNode(page, "gen_2");
  await expect(page.locator(".insp h2")).toHaveText("gen_2");
  await expect(page.locator(".insp").getByLabel("h_s", { exact: true })).toHaveValue("6.4");
  await expect(page.locator(".insp").getByLabel("pmax", { exact: true })).not.toHaveValue("250");
});
