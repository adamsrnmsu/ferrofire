import { expect, test } from "@playwright/test";
import { json, openEditor } from "./helpers";

test("lesson 1: start, see red, Show me, see green, undo", async ({ page, request }) => {
  await request.delete("/api/diagrams/lesson-tank-to-quadruple", { headers: json }); // a rerun starts clean
  await page.addInitScript(() => localStorage.clear());
  page.on("dialog", (d) => void d.accept());
  await openEditor(page);
  await page.getByRole("button", { name: "Lessons", exact: true }).click();
  const panel = page.getByLabel("Lessons", { exact: true });
  await panel.getByRole("button", { name: /quadruple|tank/i }).first().click();
  await panel.getByRole("button", { name: "Start" }).click();
  await expect(page.getByLabel("Diagram", { exact: true })).toHaveValue("lesson-tank-to-quadruple");

  await panel.getByRole("button", { name: "Check" }).click();
  await expect(panel.locator(".row.fail").first()).toBeVisible();

  await panel.getByRole("button", { name: "Hint 1" }).click();
  await expect(panel.locator(".hint")).toHaveCount(1);

  await panel.getByRole("button", { name: "Show me" }).click();
  await expect(page.locator(".react-flow__node").first()).toBeVisible();
  await panel.getByRole("button", { name: "Check" }).click();
  await expect(panel.locator(".row.ok").first()).toBeVisible();
  await expect(panel.locator(".row.fail")).toHaveCount(0);
  await expect(panel.getByRole("button", { name: "Next step" })).toBeVisible();
  await expect(page.locator(".node.mark-ok").first()).toBeVisible();

  await panel.getByRole("button", { name: "Undo" }).click();
  await expect(page.locator(".react-flow__node")).toHaveCount(0);
  await panel.getByRole("button", { name: "Check" }).click();
  await expect(panel.locator(".row.fail").first()).toBeVisible();
});

test("lesson 1: Reset to step start undoes Show me and clears the check", async ({ page, request }) => {
  await request.delete("/api/diagrams/lesson-tank-to-quadruple", { headers: json });
  await page.addInitScript(() => localStorage.clear());
  page.on("dialog", (d) => void d.accept());
  await openEditor(page);
  await page.getByRole("button", { name: "Lessons", exact: true }).click();
  const panel = page.getByLabel("Lessons", { exact: true });
  await panel.getByRole("button", { name: /quadruple|tank/i }).first().click();
  await panel.getByRole("button", { name: "Start" }).click();
  await expect(page.getByLabel("Diagram", { exact: true })).toHaveValue("lesson-tank-to-quadruple");

  await panel.getByRole("button", { name: "Show me" }).click();
  await expect(page.locator(".react-flow__node").first()).toBeVisible();
  await panel.getByRole("button", { name: "Check" }).click();
  await expect(panel.locator(".row.ok").first()).toBeVisible();

  await panel.getByRole("button", { name: "Reset to step start" }).click();
  await expect(page.locator(".react-flow__node")).toHaveCount(0);
  await expect(panel.locator(".row.ok")).toHaveCount(0); // the old check is gone
  await panel.getByRole("button", { name: "Check" }).click();
  await expect(panel.locator(".row.fail").first()).toBeVisible();
});
