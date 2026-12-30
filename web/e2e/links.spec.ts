import { expect, type Page, test } from "@playwright/test";

import { add, command, layout, overflow, setUp, useServer, widget } from "./support.ts";

useServer();

async function open(page: Page): Promise<void> {
  await setUp(page);
  await add(page, 0, "node-a");
  await page.getByRole("link", { name: /^VMs and containers/ }).first().click();
  await page.getByRole("link", { name: "guest-102" }).click();
  await expect(page.getByText("192.0.2.20", { exact: true })).toBeVisible();
}

test("a web page is added, opened and removed", async ({ page }) => {
  await open(page);
  const card = page.getByRole("region", { name: "Web pages" });
  const dialog = page.getByRole("dialog");
  await card.getByRole("button", { name: "Edit" }).click();
  await dialog.getByLabel("Name").fill("Bad");
  await dialog.getByLabel("Address").fill("javascript:alert(1)");
  await dialog.getByRole("button", { name: "Save" }).click();
  await expect(dialog.getByRole("alert")).toContainText("A link needs a name");
  await dialog.getByLabel("Name").fill("Home <b>page</b>");
  await dialog.getByLabel("Address").fill(":8123/admin");
  await dialog.getByRole("button", { name: "Add", exact: true }).click();
  await dialog.getByLabel("Name").last().fill("Other");
  await dialog.getByLabel("Address").last().fill("https://host.example/");
  await dialog.getByRole("button", { name: "Save" }).click();
  await expect(dialog).toBeHidden();
  const link = card.getByRole("link", { name: "Home <b>page</b>" });
  await expect(link).toHaveAttribute("href", "http://192.0.2.20:8123/admin");
  await expect(link).toHaveAttribute("rel", "noopener noreferrer");
  await expect(link).toHaveAttribute("target", "_blank");
  await page.setViewportSize({ width: 360, height: 800 });
  expect(await overflow(page)).toBeLessThanOrEqual(0);
  await card.getByRole("button", { name: "Edit" }).click();
  expect(await overflow(page)).toBeLessThanOrEqual(0);
  if (process.env.SHOTS) await page.screenshot({ path: `${process.env.SHOTS}/links-edit.png` });
  await dialog.getByRole("button", { name: "Remove" }).first().click();
  await dialog.getByRole("button", { name: "Save" }).click();
  await expect(link).toHaveCount(0);
  await expect(card.getByRole("link", { name: "Other" })).toBeVisible();
});

test("the widget opens web pages only while the guest is on", async ({ page }) => {
  await open(page);
  await page.getByRole("region", { name: "Web pages" }).getByRole("button", { name: "Edit" }).click();
  await page.getByRole("dialog").getByLabel("Name").fill("Home");
  await page.getByRole("dialog").getByRole("button", { name: "Save" }).click();
  await layout(page, [{ kind: "links" }]);
  await page.getByRole("link", { name: "Dashboard" }).click();
  await expect(page.getByRole("heading", { name: "Dashboard" })).toBeVisible();
  const card = widget(page, "Web pages");
  await expect(card.getByRole("link", { name: "Home" })).toHaveAttribute("href", "http://192.0.2.20");
  if (process.env.SHOTS) {
    await expect(page.getByRole("heading", { name: "Dashboard" })).toBeVisible();
    await page.screenshot({ path: `${process.env.SHOTS}/links-widget.png` });
  }
  await command("stop 0");
  await expect(card.getByRole("link", { name: "Home" })).toBeDisabled();
  await expect(card.getByRole("link", { name: "Home" })).toContainText("It opens when the VM or container is on");
});

test("what is found is added one by one", async ({ page }) => {
  await open(page);
  await page.route("**/links/suggest", (route) =>
    route.fulfill({ json: [{ name: "", address: "" }, { name: "", address: "https://192.0.2.20:8443" }] }),
  );
  const card = page.getByRole("region", { name: "Web pages" });
  await card.getByRole("button", { name: "Look for web pages" }).click();
  const dialog = page.getByRole("dialog");
  await expect(dialog).toContainText("These answered");
  await expect(card.getByRole("link")).toHaveCount(0);
  await dialog.getByLabel("Name").last().fill("Admin");
  await dialog.getByRole("button", { name: "Add https://192.0.2.20:8443" }).click();
  await expect(dialog).toContainText("Admin https://192.0.2.20:8443");
  await dialog.getByRole("button", { name: "Add :80" }).click();
  await expect(dialog.getByRole("button", { name: /^Add/ })).toHaveCount(0);
  await page.keyboard.press("Escape");
  await expect(card.getByRole("link", { name: "Admin" })).toBeVisible();
  await expect(card.getByRole("link", { name: "guest-102" })).toHaveAttribute("href", "http://192.0.2.20");
});

test("two pages that are added quickly both stay", async ({ page }) => {
  await open(page);
  await page.route("**/links/suggest", (route) =>
    route.fulfill({ json: [{ name: "", address: "" }, { name: "", address: "https://192.0.2.20:8443" }] }),
  );
  // The first answer is slow, so the second click comes before the news of the first.
  await page.route("**/guests/102/links", async (route) => {
    await new Promise((done) => setTimeout(done, 300));
    await route.continue();
  });
  const card = page.getByRole("region", { name: "Web pages" });
  await card.getByRole("button", { name: "Look for web pages" }).click();
  const dialog = page.getByRole("dialog");
  await dialog.getByLabel("Name").last().fill("Admin");
  await dialog.getByRole("button", { name: "Add https://192.0.2.20:8443" }).click();
  await dialog.getByRole("button", { name: "Add :80" }).click();
  await expect(dialog.getByRole("button", { name: /^Add/ })).toHaveCount(0);
  await page.keyboard.press("Escape");
  await expect(card.getByRole("link")).toHaveText(["Admin", "guest-102"]);
});
