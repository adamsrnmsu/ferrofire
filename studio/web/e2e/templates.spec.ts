import { expect, test, type Page } from "@playwright/test";
import { auth, openEditor, removeDiagram } from "./helpers";

test.describe.configure({ mode: "serial" });
const [DIAGRAM, MODEL, DATA] = ["tpl-e2e-diagram", "tpl-e2e-model", "tpl-e2e-data"] as [string, string, string];
test.afterEach(async ({ request }) => {
  for (const n of [DIAGRAM, MODEL, DATA]) await removeDiagram(request, n);
});

const dialog = (page: Page) => page.getByRole("dialog", { name: "New from template" });

async function start(page: Page, title: string, name: string) {
  await openEditor(page);
  await page.getByRole("button", { name: "New from template…" }).click();
  await dialog(page).getByRole("button", { name: title }).click();
  await dialog(page).getByLabel("Name", { exact: true }).fill(name);
}

test("lists the templates by category", async ({ page }) => {
  await openEditor(page);
  await page.getByRole("button", { name: "New from template…" }).click();
  for (const h of ["Power", "Water", "Industrial"]) await expect(dialog(page).getByRole("heading", { name: h })).toBeVisible();
  await expect(dialog(page).getByRole("button", { name: "Create" })).toBeDisabled();
  await dialog(page).getByRole("button", { name: "Cancel" }).click();
  await expect(dialog(page)).toBeHidden();
});

test("makes a diagram from a template and opens it", async ({ page, request }) => {
  await start(page, "IEEE 14-bus grid", DIAGRAM);
  await expect(dialog(page).getByLabel("Template details")).toContainText("Licence:");
  await dialog(page).getByRole("button", { name: "Create" }).click();
  await expect(dialog(page)).toBeHidden();
  await expect(page.getByLabel("Diagram", { exact: true })).toHaveValue(DIAGRAM);
  const { diagram } = await (await request.get(`/api/diagrams/${DIAGRAM}`, { headers: auth })).json();
  await expect(page.locator(".react-flow__node")).toHaveCount(diagram.blocks.length);
});

test("makes a run-only model that has no canvas", async ({ page }) => {
  await start(page, "Pump station on a 3-bus feeder (run-only: no canvas)", MODEL);
  await dialog(page).getByRole("button", { name: "Create" }).click();
  await expect(dialog(page)).toBeHidden();
  await expect(page.getByLabel("Diagram", { exact: true })).toHaveValue(MODEL);
  await expect(page.locator(".react-flow__node")).toHaveCount(0);
});

test("keeps a notice up when the template needs data first", async ({ page }) => {
  await start(page, "IEEE 123-node feeder (run-only: no canvas)", DATA);
  await dialog(page).getByRole("button", { name: "Create" }).click();
  await expect(dialog(page).getByLabel("Template notice")).toContainText("make ieee123-export");
  await dialog(page).getByRole("button", { name: "Done" }).click();
  await expect(dialog(page)).toBeHidden();
  await expect(page.getByLabel("Diagram", { exact: true })).toHaveValue(DATA);
});

test("refuses a name that already exists", async ({ page }) => {
  await start(page, "IEEE 14-bus grid", "ieee9");
  await dialog(page).getByRole("button", { name: "Create" }).click();
  await expect(dialog(page).locator(".err")).not.toBeEmpty();
  await expect(dialog(page)).toBeVisible();
});
