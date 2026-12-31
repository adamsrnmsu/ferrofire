import { expect, test, type Page } from "@playwright/test";
import { auth, json, openEditor, pick, removeDiagram, stopRun } from "./helpers";

test.describe.configure({ mode: "serial" });
test.afterEach(async ({ request }) => {
  await stopRun(request, "lock-and-dam");
  await stopRun(request, "e2e-net1");
  await removeDiagram(request, "e2e-net1");
});

const bar = (page: Page) => page.getByRole("region", { name: "Time of the run" });
const moment = (page: Page) => page.getByLabel("Moment of the run");
/** Where the boat of the lock picture is, in pixels. */
const boat = (page: Page) => page.locator(".lockview .boat").evaluate((g) => g.getBoundingClientRect().left);

test("the boat goes faster, back with the slider, and on from there", async ({ page, request }) => {
  const run = async () => (await request.get("/api/diagrams/lock-and-dam/run", { headers: auth })).json();
  await openEditor(page);
  await pick(page, "lock-and-dam");
  await expect(bar(page)).toHaveCount(0);
  await page.getByRole("button", { name: "▶ Run live" }).click();
  await expect(bar(page)).toContainText("1x: real time");
  // the lower gate is shut: the boat waits there, 50 s from the start
  await page.getByLabel("Speed").fill("7");
  await expect(bar(page)).toContainText("20x: faster than real time");
  await expect(page.locator(".lockview")).toContainText("The boat waits at the lower gate");
  expect((await run()).t).toBeGreaterThan(45);
  const held = await boat(page);

  await moment(page).fill("20");
  await expect(bar(page)).toContainText("You are looking at the past.");
  await expect(page.locator(".lockview")).toContainText("The boat in the lower pool, going up");
  await expect.poll(() => boat(page)).toBeLessThan(held - 50);
  const then = await run();
  expect(then.clock.paused).toBe(true);
  await page.getByRole("button", { name: "Back to now" }).click();
  await expect.poll(async () => (await run()).t).toBeGreaterThan(then.t);
  await expect.poll(() => boat(page)).toBeGreaterThan(held - 5);

  // the slower turtle, then on from 20 s with the boat stopped: another run than before
  await page.getByRole("button", { name: "Slower" }).click();
  await moment(page).fill("20");
  await page.getByRole("button", { name: "Go on from here" }).click();
  await expect(bar(page)).not.toContainText("You are looking at the past.");
  expect((await run()).t).toBeLessThan(45);
  await page.getByRole("switch", { name: "vessel.go" }).click();
  await expect.poll(async () => (await run()).t).toBeGreaterThan(60);
  await expect(page.locator(".lockview")).toContainText("The boat in the lower pool, going up");
});

test("pause, one step and go on", async ({ page, request }) => {
  const t = async () => (await (await request.get("/api/diagrams/lock-and-dam/run", { headers: auth })).json()).t as number;
  await openEditor(page);
  await pick(page, "lock-and-dam");
  await page.getByRole("button", { name: "▶ Run live" }).click();
  await page.getByRole("button", { name: "❚❚ Pause" }).click();
  await expect(page.locator(".pill.live")).toContainText("PAUSED");
  const at = await t();
  await page.getByRole("button", { name: "One step" }).click();
  await expect.poll(t).toBeCloseTo(at + 0.1, 6);
  await page.getByRole("button", { name: "▶ Go on" }).click();
  await expect.poll(t).toBeGreaterThan(at + 0.5);
});

test("net1 says how fast its own clock goes", async ({ page, request }) => {
  await removeDiagram(request, "e2e-net1");
  expect((await request.post("/api/templates/net1/new", { headers: json, data: { name: "e2e-net1" } })).ok()).toBeTruthy();
  await openEditor(page);
  await pick(page, "e2e-net1");
  await page.getByRole("button", { name: "▶ Run live" }).click();
  await expect(bar(page)).toContainText("Model clock: 1 hour in 10 s");
  await page.getByRole("button", { name: "Faster" }).click();
  await expect(bar(page)).toContainText("720 times faster than real time");
  await expect(bar(page)).toContainText("1 hour in 5 s");
});
