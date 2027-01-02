import { expect, type Page, test } from "@playwright/test";

import { add, card, command, overflow, setUp, useServer } from "./support.ts";

useServer();

const dialog = (page: Page) => page.getByRole("dialog", { name: "Find" });
const field = (page: Page) => dialog(page).getByRole("combobox");
const results = (page: Page) => dialog(page).getByRole("option");

test("one field finds nodes and guests", async ({ page }) => {
  await setUp(page);
  await command("answer 0 /qemu []");
  await command(`answer 0 /lxc ${JSON.stringify([
    { vmid: 102, name: "proxy", status: "running", tags: "web;front" },
    { vmid: 103, name: "<b>files</b>", status: "stopped" },
  ])}`);
  await add(page, 0, "node-a");
  await page.getByRole("button", { name: "Find" }).click();
  await expect(field(page)).toBeFocused();
  await expect(results(page)).toHaveCount(0);
  for (const text of ["PROXY", "102", "front"]) {
    await field(page).fill(text);
    await expect(results(page).first(), text).toContainText("proxy");
  }
  await field(page).fill("<b>");
  await expect(results(page).first()).toContainText("<b>files</b>");
  await field(page).fill("node-a");
  await expect(results(page).first()).toContainText("node-a");
  await page.keyboard.press("Enter");
  await expect(dialog(page)).toBeHidden();
  await expect(card(page, "node-a")).toBeFocused();

  // The key works outside the fields.
  await page.keyboard.press("/");
  await field(page).fill("f");
  await expect(results(page)).toHaveCount(3);
  await page.keyboard.press("ArrowDown");
  await expect(results(page).nth(1)).toHaveAttribute("aria-selected", "true");
  await page.keyboard.press("ArrowUp");
  await page.keyboard.press("Enter");
  await expect(page.getByRole("heading", { name: "proxy" })).toBeVisible();
  await page.getByRole("link", { name: "VMs and containers", exact: true }).first().click();
  await page.getByRole("searchbox").fill("a/b");
  await expect(page.getByRole("searchbox")).toHaveValue("a/b");
  await expect(dialog(page)).toBeHidden();
});

test("the last line opens the list, also on a phone", async ({ page }) => {
  await setUp(page);
  await add(page, 0, "node-a");
  await page.setViewportSize({ width: 360, height: 740 });
  await page.getByRole("button", { name: "More" }).click();
  await page.getByRole("menuitem", { name: "Find" }).click();
  await field(page).fill("nothing & more");
  await expect(dialog(page).getByText("Nothing with this text.")).toBeVisible();
  expect(await overflow(page)).toBe(0);
  await results(page).last().click();
  await expect(page.getByRole("searchbox")).toHaveValue("nothing & more");
});
