import { expect, type Page, test } from "@playwright/test";

import { add, command, layout, overflow, setUp, tab, useServer, widget } from "./support.ts";

useServer();

const guests = (page: Page) => page.getByRole("link", { name: /^VMs and containers/ }).first().click();
const row = (page: Page, name: string) => page.getByRole("listitem", { name, exact: true });

test("the font comes from Rookery", async ({ page }) => {
  await setUp(page);
  expect(await page.evaluate(async () => (await document.fonts.load('1em "Hanken Grotesk"')).length)).toBe(1);
});

test("a menu stays open when its row is drawn again", async ({ page }) => {
  await setUp(page);
  await add(page, 0, "node-a");
  await guests(page);
  const more = row(page, "guest-102").getByRole("button", { name: "Actions of guest-102" });
  await more.click();
  await command('answer 0 /lxc [{"vmid":102,"name":"guest-102","status":"running","cpus":2,"cpu":0.37}]');
  await expect(row(page, "guest-102")).toContainText("CPU 37%");
  await expect(page.getByRole("menu")).toBeVisible();
  await page.keyboard.press("End");
  await expect(page.getByRole("menuitem", { name: "Details" })).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(page.getByRole("menu")).toHaveCount(0);
  await expect(more).toBeFocused();
  // The same button closes it, and so does the rest of the page.
  await more.click();
  await more.click();
  await expect(page.getByRole("menu")).toHaveCount(0);
  await more.click();
  await page.getByRole("heading", { level: 1 }).click();
  await expect(page.getByRole("menu")).toHaveCount(0);
});

test("the tabs of a guest are in the address", async ({ page }) => {
  await setUp(page);
  await add(page, 0, "node-a");
  await guests(page);
  await page.getByRole("link", { name: "guest-102" }).click();
  await expect(page.getByRole("tab", { name: "Overview" })).toHaveAttribute("aria-selected", "true");
  await tab(page, "Options");
  await page.reload();
  await expect(page.getByRole("tab", { name: "Options" })).toHaveAttribute("aria-selected", "true");
  await page.keyboard.press("Tab");
  await page.getByRole("tab", { name: "Options" }).press("ArrowRight");
  await expect(page.getByRole("tabpanel", { name: "Overview" })).toBeVisible();
  // A name that is not there is the first one.
  await page.evaluate(() => (location.hash = "#/guests/1/102?tab=nothing"));
  await expect(page.getByRole("tabpanel", { name: "Overview" })).toBeVisible();
});

test("the list has one tap for what runs", async ({ page }) => {
  await setUp(page);
  await add(page, 0, "node-a");
  await guests(page);
  await expect(row(page, "guest-104")).toBeVisible();
  await page.getByRole("radio", { name: "Running" }).check();
  await expect(row(page, "guest-104")).toHaveCount(0);
  await expect(row(page, "guest-102")).toBeVisible();
  await page.reload();
  await expect(page.getByRole("radio", { name: "Running" })).toBeChecked();
  await page.getByRole("radio", { name: "Stopped" }).check();
  await expect(row(page, "guest-104")).toBeVisible();
  await expect(row(page, "guest-102")).toHaveCount(0);
});

test("the dashboard says in short how things are", async ({ page }) => {
  await setUp(page);
  await add(page, 0, "node-a");
  await page.getByRole("link", { name: "Dashboard" }).click();
  const summary = page.getByRole("list", { name: "In short" });
  await expect(summary).toContainText("1 of 1 node on");
  await expect(summary).toContainText(/\d of \d running/);
  await page.getByRole("button", { name: "Edit", exact: true }).click();
  await expect(summary).toBeHidden();
});

test("a phone has the other pages in a menu, and long names fit", async ({ page }) => {
  const name = "a-very-long-name-without-any-place-to-break-it-at-all-really";
  await setUp(page);
  await command(`answer 0 /lxc [{"vmid":102,"name":"${name}","status":"running","tags":"web;${name}"}]`);
  await add(page, 0, name.slice(0, 40));
  await page.setViewportSize({ width: 360, height: 740 });
  for (const href of ["#/nodes", "#/guests", "#/guests/1/102", "#/new", "#/"]) {
    await page.evaluate((href) => (location.hash = href), href);
    await expect(page.getByRole("heading", { level: 1 })).toBeVisible();
    await page.waitForTimeout(200);
    expect(await overflow(page), href).toBeLessThanOrEqual(0);
  }
  await page.getByRole("button", { name: "More", exact: true }).click();
  await page.getByRole("menuitem", { name: "Settings" }).click();
  await expect(page.getByRole("heading", { name: "Settings" })).toBeVisible();
  await expect(page.getByRole("menu")).toHaveCount(0);
  await page.getByRole("button", { name: "More", exact: true }).click();
  await page.getByRole("menuitem", { name: "Log out" }).click();
  await expect(page.getByLabel("Password")).toBeVisible();
});

test("a widget that was saved small shows its tiles", async ({ page }) => {
  await setUp(page);
  await add(page, 0, "node-a");
  await layout(page, [{ kind: "server", node: 1, w: 6 }]);
  await page.getByRole("link", { name: "Dashboard" }).click();
  // The page can still be drawing them.
  await expect(async () => {
    const tops = await widget(page, "node-a").locator(".tile").evaluateAll((all) => all.map((one) => Math.round(one.getBoundingClientRect().top)));
    expect(tops).toHaveLength(4);
    expect(tops[0]).toBe(tops[1]);
    expect(tops[2]).toBe(tops[3]);
    expect(tops[2]).toBeGreaterThan(tops[0]!);
  }).toPass({ timeout: 5000 });
});
