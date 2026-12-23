import { expect, test, type Page } from "@playwright/test";
import { copyDiagram, openEditor, pick, removeDiagram } from "./helpers";

// A phone turned on its side crosses 700px: the header folds or unfolds, and what was open in it must stay
const NAME = "rotated9";
const NARROW = { width: 414, height: 896 };
const WIDE = { width: 896, height: 414 };

test.beforeEach(async ({ request }) => {
  await copyDiagram(request, "ieee9", NAME);
});
test.afterEach(async ({ request }) => {
  await removeDiagram(request, NAME);
});

async function start(page: Page, size: typeof NARROW) {
  await openEditor(page);
  await pick(page, NAME);
  await turn(page, size);
}
/** Resize and wait until the header has redrawn for the new width. */
async function turn(page: Page, size: typeof NARROW) {
  await page.setViewportSize(size);
  await expect(page.locator("header .more")).toHaveCount(size.width <= 700 ? 1 : 0);
}
const more = (page: Page) => page.locator("header").getByRole("button", { name: "More" });
/** Click a header button, through More when the header is folded. */
async function press(page: Page, name: string) {
  if (await more(page).count()) await more(page).click();
  await page.locator("header").getByRole("button", { name, exact: true }).click();
}

for (const [first, second] of [[NARROW, WIDE], [WIDE, NARROW]] as const) {
  test(`the coordinates dialog keeps its text from ${first.width} to ${second.width} and back`, async ({ page }) => {
    await start(page, first);
    await press(page, "Arrange ▾");
    await page.getByRole("menuitem", { name: "Geographic..." }).click();
    const box = page.getByRole("textbox", { name: "Coordinates" });
    await box.fill("bus_1, 10, 20");
    for (const size of [second, first]) {
      await turn(page, size);
      await expect(page.getByRole("dialog", { name: "Geographic coordinates" })).toBeVisible();
      await expect(box).toHaveValue("bus_1, 10, 20");
      await expect(box).toBeFocused();
      // a phone keeps the large touch targets it had when the dialog was part of the header
      if (size === NARROW) expect((await page.getByRole("dialog").getByRole("button", { name: "Cancel" }).boundingBox())!.height).toBeGreaterThanOrEqual(40);
    }
    // the opener was remounted on the way: the focus still lands on a button
    await page.keyboard.press("Escape");
    await expect(page.getByRole("dialog")).toHaveCount(0);
    await expect(first === NARROW ? more(page) : page.getByRole("button", { name: "Arrange ▾" })).toBeFocused();
  });

  test(`focus lands on a button when the dialog closes after ${first.width} to ${second.width}`, async ({ page }) => {
    await start(page, first);
    await press(page, "Arrange ▾");
    await page.getByRole("menuitem", { name: "Geographic..." }).click();
    await turn(page, second);
    await page.getByRole("dialog").getByRole("button", { name: "Cancel" }).click();
    await expect(second === NARROW ? more(page) : page.getByRole("button", { name: "Arrange ▾" })).toBeFocused();
  });
}

test("a bundle build that ends after a rotation shows its link, and the link stays", async ({ page }) => {
  let answer!: () => void;
  const held = new Promise<void>((r) => (answer = r));
  await page.route("**/bundle", async (route) => {
    await held;
    await route.fulfill({ json: { path: "x", url: "/api/bundles/rotated9-aarch64" } });
  });
  await start(page, NARROW);
  await press(page, "Bundle ▾");
  await page.getByRole("menuitem", { name: "aarch64" }).click();
  await turn(page, WIDE);
  await expect(page.getByRole("button", { name: "Bundling…" })).toBeDisabled();
  answer();
  const link = page.getByRole("link", { name: "Download rotated9-aarch64" });
  await expect(link).toBeVisible();
  await turn(page, NARROW);
  await more(page).click();
  await expect(link).toBeVisible();
  // another mode starts clean, as before
  await page.locator("header").getByRole("button", { name: "Range", exact: true }).click();
  await page.locator("header").getByRole("button", { name: "Range", exact: true }).click();
  await more(page).click();
  await expect(page.getByRole("button", { name: "Bundle ▾" })).toBeVisible();
  await expect(link).toHaveCount(0);
});
