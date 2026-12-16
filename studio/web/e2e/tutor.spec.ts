import { expect, test } from "@playwright/test";
import { openEditor, pick } from "./helpers";

// The studio would call api.anthropic.com. The fake provider is the browser's network layer: it answers the three tutor routes, so no key leaves the machine.
test("tutor: disclosure, key, ask and answer, remove key", async ({ page }) => {
  let configured = false;
  let asked: Record<string, unknown> | undefined;
  await page.route("**/api/tutor/key", async (r) => {
    const m = r.request().method();
    if (m === "POST") configured = true;
    if (m === "DELETE") configured = false;
    await r.fulfill({ json: { configured } });
  });
  await page.route("**/api/tutor", async (r) => {
    asked = r.request().postDataJSON();
    await r.fulfill({ json: { answer: "Fake tutor: the tank fills at the inflow rate." } });
  });
  await openEditor(page);
  await pick(page, "ieee9");
  await page.getByRole("button", { name: "Tutor", exact: true }).click();
  const panel = page.getByLabel("Tutor", { exact: true });
  await expect(panel.getByText(/sends your open diagram/)).toBeVisible();

  const ask = panel.getByRole("button", { name: "Ask", exact: true });
  await panel.getByLabel("Question").fill("Why is the tank full?");
  await expect(ask).toBeDisabled(); // no key and no disclosure ack yet
  await panel.getByPlaceholder("Your Anthropic API key").fill("sk-ant-fake-key-0000");
  await panel.getByRole("button", { name: "Use key" }).click();
  await expect(panel.getByText("API key set.")).toBeVisible();
  await expect(ask).toBeDisabled(); // a key is not enough: the disclosure is unread
  await panel.getByRole("button", { name: "I understand" }).click();
  await expect(panel.getByText(/sends your open diagram/)).toHaveCount(0);
  await expect(ask).toBeEnabled();

  await ask.click();
  await expect(panel.getByText("Fake tutor: the tank fills at the inflow rate.")).toBeVisible();
  expect(asked).toMatchObject({ diagram: "ieee9", question: "Why is the tank full?", build_for_me: false });

  await panel.getByRole("button", { name: "Remove key" }).click();
  await expect(panel.getByRole("button", { name: "Use key" })).toBeVisible();
  await expect(ask).toBeDisabled();
});
