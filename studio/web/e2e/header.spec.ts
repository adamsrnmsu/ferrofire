import { expect, test, type Page } from "@playwright/test";
import { copyDiagram, json, openEditor, pick, removeDiagram, stopRun } from "./helpers";

// a long name, so the diagram picker is at its widest
const NAME = "substation-protection-and-load-shedding-study-north";

test.afterEach(async ({ request }) => {
  await stopRun(request, NAME);
  await removeDiagram(request, NAME);
});

/** What is wrong with the header at this width; empty when every control is on screen, on one line and clear of the others. */
const faults = (page: Page) =>
  page.evaluate(() => {
    const header = document.querySelector("header")!;
    const items = [...header.children].map((e) => ({ name: e.textContent!.slice(0, 30), r: e.getBoundingClientRect() }));
    const out: string[] = [];
    for (const [i, { name, r }] of items.entries()) {
      for (const { name: other, r: q } of items.slice(i + 1))
        if (r.left < q.right - 0.5 && q.left < r.right - 0.5 && r.top < q.bottom - 0.5 && q.top < r.bottom - 0.5) out.push(`${name} overlaps ${other}`);
    }
    for (const e of header.querySelectorAll("h1, select, button, .sub, .status")) {
      // a label has wrapped when one piece of its text starts below another: any font size, no pixel limit
      const range = document.createRange();
      range.selectNodeContents(e);
      const text = e.matches("select") ? [] : [...range.getClientRects()];
      const r = e.getBoundingClientRect();
      const name = e.textContent!.slice(0, 30);
      if (r.left < 0 || r.right > innerWidth || r.top < 0 || r.bottom > header.getBoundingClientRect().bottom) out.push(`${name} is off screen`);
      if (text.some((a) => text.some((b) => a.top >= b.bottom - 1))) out.push(`${name} wraps`);
    }
    if (document.querySelector("main")!.getBoundingClientRect().top < header.getBoundingClientRect().bottom) out.push("header covers the canvas");
    if (document.documentElement.scrollHeight > innerHeight || document.documentElement.scrollWidth > innerWidth) out.push("the page scrolls");
    return out;
  });

async function fitsEveryWidth(page: Page, state: string) {
  for (const width of [1024, 1200, 1280, 1440, 1600]) {
    await page.setViewportSize({ width, height: 800 });
    expect.soft(await faults(page), `${state} at ${width}px`).toEqual([]);
    for (const button of ["Arrange ▾", "Bundle ▾"]) {
      const toggle = page.locator("header").getByRole("button", { name: button });
      await toggle.click();
      const box = (await page.locator("header [role=menu]").boundingBox())!;
      expect.soft(box.x, `${button} menu left, ${state} at ${width}px`).toBeGreaterThanOrEqual(0);
      expect.soft(box.x + box.width, `${button} menu right, ${state} at ${width}px`).toBeLessThanOrEqual(width);
      await toggle.click();
    }
  }
}

test("every header control stays on screen on a narrow window", async ({ page, request }) => {
  await copyDiagram(request, "ieee9", NAME);
  await openEditor(page);
  await pick(page, NAME);
  await page.getByRole("button", { name: "▶ Run live" }).click();
  await expect(page.locator(".pill.live")).toBeVisible();
  await fitsEveryWidth(page, "live run");

  await page.getByRole("button", { name: "■ Stop" }).click();
  await expect(page.locator(".pill.live")).toHaveCount(0);
  // the studio reports the first load error only, so one issue with a long block id is the widest pill
  const ops = [{ op: "add_block", id: "an_unwired_comparison_block_with_a_very_long_identifier", type: "compare", params: { op: ">" }, at: [0, 0] }];
  expect((await request.post(`/api/diagrams/${NAME}/ops`, { headers: json, data: { ops } })).ok()).toBeTruthy();
  await expect(page.locator("header .pill.warn")).toContainText("1 issue");
  await fitsEveryWidth(page, "a long issue");
});
