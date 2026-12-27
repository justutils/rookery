import { expect, type Locator, type Page, test } from "@playwright/test";

import { add, command, info, layout, overflow, setUp, useServer, widget } from "./support.ts";

useServer();

const button = (page: Page, name: string) => page.getByRole("button", { name, exact: true });

/** Column, row, width and height, counted from 1. */
const place = (found: Locator) =>
  found.evaluate((element: HTMLElement) =>
    ["--x", "--y", "--w", "--h"].map((name) => element.style.getPropertyValue(name)).join(" "),
  );

async function open(page: Page): Promise<void> {
  await setUp(page);
  await add(page, 0, "node-a");
  await page.getByRole("link", { name: "Dashboard" }).click();
  await expect(widget(page, "CPU")).toBeVisible();
}

async function drag(page: Page, handle: Locator, columns: number, rows: number): Promise<void> {
  await handle.scrollIntoViewIfNeeded();
  const box = (await handle.boundingBox())!;
  const grid = (await page.locator(".grid").boundingBox())!;
  const from = { x: box.x + box.width / 2, y: box.y + box.height / 2 };
  await page.mouse.move(from.x, from.y);
  await page.mouse.down();
  await page.mouse.move(from.x + (columns * (grid.width + 16)) / 12, from.y + rows * 96, { steps: 6 });
  await page.mouse.up();
}

test("widgets move and resize with the pointer", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 1100 });
  await open(page);
  await expect(button(page, "Move CPU")).toBeHidden();
  await button(page, "Edit").click();
  expect(await place(widget(page, "CPU"))).toBe("1 4 6 3");
  await drag(page, button(page, "Move CPU"), 6, 0);
  expect(await place(widget(page, "CPU"))).toBe("7 4 6 3");
  // RAM was there. It went down and the rows that became free closed.
  expect(await place(widget(page, "RAM"))).toBe("7 7 6 3");
  await drag(page, button(page, "Resize CPU"), -2, 1);
  expect(await place(widget(page, "CPU"))).toBe("7 4 4 4");
  await button(page, "Save").click();
  await expect(button(page, "Edit")).toBeFocused();
  await page.reload();
  await expect(widget(page, "CPU")).toBeVisible();
  expect(await place(widget(page, "CPU"))).toBe("7 4 4 4");
});

test("widgets move and resize with the keyboard", async ({ page }) => {
  await open(page);
  await button(page, "Edit").press("Enter");
  const move = button(page, "Move CPU");
  await move.press("Enter");
  for (let i = 0; i < 6; i++) await move.press("ArrowRight");
  await expect(page.getByText("CPU: column 7, row 4, 6 wide, 3 high")).toBeAttached();
  await move.press("Enter");
  await expect(move).toBeFocused();
  expect(await place(widget(page, "CPU"))).toBe("7 4 6 3");

  const resize = button(page, "Resize CPU");
  await resize.press("Enter");
  await resize.press("ArrowLeft");
  await resize.press("ArrowDown");
  expect(await place(widget(page, "CPU"))).toBe("7 4 5 4");
  await resize.press("Escape");
  expect(await place(widget(page, "CPU"))).toBe("7 4 6 3");
});

test("widgets are added, renamed and removed", async ({ page }) => {
  await open(page);
  await button(page, "Edit").click();
  await button(page, "Add widget").click();
  const dialog = page.getByRole("dialog");
  await dialog.getByLabel("Content").selectOption("Log");
  await expect(dialog.getByLabel("Messages")).toBeVisible();
  await expect(dialog.getByLabel("Values")).toBeHidden();
  await dialog.getByLabel("Content").selectOption("Network");
  await expect(dialog.getByLabel("Values")).toBeVisible();
  await dialog.getByLabel("Server").selectOption("node-a");
  await expect(dialog.getByLabel("Values")).toBeHidden();
  await dialog.getByRole("button", { name: "Add" }).click();
  await expect(widget(page, "Network: node-a")).toBeVisible();

  await button(page, "Settings of Network: node-a").click();
  await dialog.getByLabel("Title").fill("<b>Uplink</b>");
  await dialog.getByRole("button", { name: "Apply" }).click();
  await expect(widget(page, "<b>Uplink</b>")).toBeVisible();
  await button(page, "Remove RAM").click();
  await expect(widget(page, "RAM")).toHaveCount(0);
  await button(page, "Save").click();
  await expect(button(page, "Edit")).toBeVisible();
  await page.reload();
  await expect(widget(page, "<b>Uplink</b>")).toBeVisible();
  await expect(widget(page, "RAM")).toHaveCount(0);
});

test("cancel and leaving give nothing up by surprise", async ({ page }) => {
  await open(page);
  await button(page, "Edit").click();
  await button(page, "Remove RAM").click();
  await button(page, "Cancel").click();
  await expect(widget(page, "RAM")).toBeVisible();

  await button(page, "Edit").click();
  await button(page, "Remove RAM").click();
  await page.getByRole("link", { name: "Servers" }).click();
  await button(page, "Stay here").click();
  await expect(button(page, "Save")).toBeVisible();
  await page.getByRole("link", { name: "Servers" }).click();
  await button(page, "Leave").click();
  await expect(page.getByRole("heading", { name: "Servers", exact: true })).toBeVisible();
});

test("two pages that edit do not lose work", async ({ page, context }) => {
  await open(page);
  const other = await context.newPage();
  await other.goto(info.url);
  for (const tab of [page, other]) await button(tab, "Edit").click();
  await button(page, "Remove RAM").click();
  await button(page, "Save").click();
  await expect(other.getByRole("status").filter({ hasText: "changed on another device" })).toBeVisible();
  await expect(widget(other, "RAM")).toBeVisible();

  await button(other, "Remove Disks").click();
  await button(other, "Save").click();
  await button(other, "Keep mine").click();
  await expect(button(other, "Edit")).toBeVisible();
  await expect(widget(page, "RAM")).toBeVisible();
  await expect(widget(page, "Disks")).toHaveCount(0);

  for (const tab of [page, other]) await button(tab, "Edit").click();
  await button(page, "Remove CPU").click();
  await button(page, "Save").click();
  await button(other, "Remove RAM").click();
  await button(other, "Save").click();
  await button(other, "Load that one").click();
  await expect(widget(other, "CPU")).toHaveCount(0);
  await expect(widget(other, "RAM")).toBeVisible();
});

test("a removed server leaves the other widgets working", async ({ page }) => {
  await open(page);
  await button(page, "Edit").click();
  await button(page, "Settings of CPU").click();
  await page.getByRole("dialog").getByLabel("Server").selectOption("node-a");
  await page.getByRole("dialog").getByRole("button", { name: "Apply" }).click();
  await button(page, "Save").click();
  await page.getByRole("link", { name: "Servers" }).click();
  await add(page, 1, "node-b");
  await page.getByRole("article", { name: "node-a" }).getByRole("button", { name: "Remove" }).click();
  await page.getByRole("dialog").getByRole("button", { name: "Remove" }).click();
  await page.getByRole("link", { name: "Dashboard" }).click();
  await expect(widget(page, "Status").getByText("node-b")).toBeVisible();
  await expect(widget(page, "CPU").getByText("This server was removed")).toBeVisible();
  await button(page, "Remove the widget").click();
  await expect(page.getByText("This server was removed")).toHaveCount(0);
});

test("a node is powered from the dashboard", async ({ page }) => {
  await setUp(page);
  await add(page, 0, "node-a", { mac: "02:00:00:00:00:01", hostsPanel: true });
  await page.getByRole("link", { name: "Dashboard" }).click();
  await command("stop 0");
  await widget(page, "Status").getByRole("button", { name: "Power on" }).click();
  await expect(widget(page, "Status").getByText("starting")).toBeVisible();
});

test("one column on a phone", async ({ page }) => {
  await page.setViewportSize({ width: 360, height: 740 });
  await open(page);
  expect(await overflow(page)).toBe(0);
  const names = () => page.locator(".widget-head h2").allTextContents();
  expect(await names()).toEqual(["Status", "CPU", "RAM", "Disks", "Updates", "Recent tasks"]);
  await button(page, "Edit").click();
  expect(await overflow(page)).toBe(0);
  await expect(button(page, "Resize RAM")).toBeHidden();
  await button(page, "Move RAM up").click();
  expect(await names()).toEqual(["Status", "RAM", "CPU", "Disks", "Updates", "Recent tasks"]);
  await expect(button(page, "Move RAM up")).toBeFocused();
  await button(page, "Move Status down").click();
  expect((await names()).slice(0, 2)).toEqual(["RAM", "Status"]);
});

test("leaving waits for a save on its way", async ({ page }) => {
  await open(page);
  await button(page, "Edit").click();
  await button(page, "Remove RAM").click();
  let release = () => {};
  const held = new Promise<void>((resolve) => (release = resolve));
  await page.route("**/api/dashboard", async (route) => {
    await held;
    await route.continue();
  });
  await button(page, "Save").click();
  // What changes now would not be in the save.
  await expect(page.locator(".grid")).toHaveJSProperty("inert", true);
  await page.getByRole("link", { name: "Servers" }).click();
  release();
  await expect(page.getByRole("heading", { name: "Servers", exact: true })).toBeVisible();
  await expect(page.getByRole("dialog")).toHaveCount(0);
});

test("logging out asks before changes are lost", async ({ page }) => {
  await open(page);
  await button(page, "Edit").click();
  await button(page, "Remove RAM").click();
  await button(page, "Log out").click();
  await button(page, "Stay here").click();
  await expect(button(page, "Save")).toBeVisible();
  await button(page, "Log out").click();
  await button(page, "Leave").click();
  await expect(page.getByRole("heading", { name: "Log in" })).toBeVisible();
});

test("a full dashboard says so before the form", async ({ page }) => {
  await setUp(page);
  await add(page, 0, "node-a");
  await layout(page, Array.from({ length: 60 }, () => ({ kind: "updates" })));
  await page.getByRole("link", { name: "Dashboard" }).click();
  await button(page, "Edit").click();
  await button(page, "Add widget").click();
  await expect(page.getByRole("alert").filter({ hasText: "at most 60 widgets" })).toBeVisible();
  await expect(page.getByRole("dialog")).toHaveCount(0);
});
