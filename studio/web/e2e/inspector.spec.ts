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

test("a non-number in a number field is refused: nothing is saved, the field goes back and says why", async ({ page, request }) => {
  await expect(page.locator(".pill.ok")).toBeVisible();
  await pickNode(page, "gen_1");
  const insp = page.locator(".insp");
  const field = insp.getByLabel("pmax", { exact: true });
  const before = await stored(request);
  await field.fill("lots");
  await field.press("Enter");
  await expect(insp.getByRole("alert")).toHaveText('"lots" is not a number. pmax did not change.');
  await expect(field).toHaveValue("250");
  await expect(field).toHaveAttribute("aria-invalid", "true");
  await expect(field).toHaveAccessibleDescription('"lots" is not a number. pmax did not change. Most power The most it can make.');
  await expect(page.locator(".pill.ok")).toBeVisible();
  expect((await stored(request)).rev).toBe(before.rev);
  await field.fill("260");
  await field.blur();
  await expect.poll(async () => param(await stored(request), "gen_1", "pmax")).toBe(260);
  await expect(insp.getByRole("alert")).toHaveCount(0);
  await expect(field).not.toHaveAttribute("aria-invalid", "true");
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

test("a click on a block tells what it is, what it connects to and what each parameter changes", async ({ page }) => {
  await pickNode(page, "gen_1");
  const insp = page.locator(".insp");
  await expect(insp).toContainText("A power plant.");
  await expect(insp).toContainText("Plugs into one bus.");
  await expect(insp.getByLabel("pmax", { exact: true })).toHaveAccessibleDescription("Most power The most it can make.");
});

test("settings stand in groups: the filter opens a folded one, and a setting with fixed words is a list", async ({ page, request }) => {
  await request.post(`/api/diagrams/${NAME}/ops`, { headers: { ...auth, "Content-Type": "application/json" }, data: { ops: [{ op: "add_block", id: "sen", type: "sensor", params: { min: 0, max: 5 }, at: [-400, 0] }], base_rev: (await stored(request)).rev } });
  await page.getByRole("button", { name: "Fit View" }).click();
  await pickNode(page, "sen");
  const insp = page.locator(".insp");
  const noise = insp.getByLabel("noise", { exact: true });
  await expect(insp.getByLabel("max", { exact: true })).toBeVisible();
  await expect(noise).toBeHidden();
  await insp.getByLabel("Filter parameters").fill("shakes");
  await expect(noise).toBeVisible();
  await noise.selectOption("jitter");
  await expect.poll(async () => param(await stored(request), "sen", "noise")).toBe("jitter");
  await insp.getByLabel("Filter parameters").fill("");
  await expect(insp.getByLabel("step", { exact: true })).toBeHidden();
});
