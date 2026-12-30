import { expect, type Locator, type Page, test } from "@playwright/test";

import { add, card, choose, command, info, layout, overflow, setUp, useServer, widget } from "./support.ts";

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
  await expect(widget(page, "VMs and containers")).toBeVisible();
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
  await expect(button(page, "Move VMs and containers")).toBeHidden();
  await button(page, "Edit").click();
  expect(await place(widget(page, "VMs and containers"))).toBe("1 4 6 4");
  await drag(page, button(page, "Move VMs and containers"), 6, 0);
  expect(await place(widget(page, "VMs and containers"))).toBe("7 4 6 4");
  // The tasks were there. It went down and the rows that became free closed.
  expect(await place(widget(page, "Recent tasks"))).toBe("7 8 6 4");
  await drag(page, button(page, "Resize VMs and containers"), -2, 1);
  expect(await place(widget(page, "VMs and containers"))).toBe("7 4 4 5");
  await button(page, "Save").click();
  await expect(button(page, "Edit")).toBeFocused();
  await page.reload();
  await expect(widget(page, "VMs and containers")).toBeVisible();
  expect(await place(widget(page, "VMs and containers"))).toBe("7 4 4 5");
});

test("widgets move and resize with the keyboard", async ({ page }) => {
  await open(page);
  await button(page, "Edit").press("Enter");
  const move = button(page, "Move VMs and containers");
  await move.press("Enter");
  for (let i = 0; i < 6; i++) await move.press("ArrowRight");
  await expect(page.getByText("VMs and containers: column 7, row 4, 6 wide, 4 high")).toBeAttached();
  await move.press("Enter");
  await expect(move).toBeFocused();
  expect(await place(widget(page, "VMs and containers"))).toBe("7 4 6 4");

  const resize = button(page, "Resize VMs and containers");
  await resize.press("Enter");
  await resize.press("ArrowLeft");
  await resize.press("ArrowDown");
  expect(await place(widget(page, "VMs and containers"))).toBe("7 4 5 5");
  await resize.press("Escape");
  expect(await place(widget(page, "VMs and containers"))).toBe("7 4 6 4");
});

test("widgets are added, renamed and removed", async ({ page }) => {
  await open(page);
  await button(page, "Edit").click();
  await button(page, "Add widget").click();
  const dialog = page.getByRole("dialog");
  await expect(dialog.getByLabel("Drawing")).toBeVisible();
  await dialog.getByLabel("Content").selectOption("Log");
  await expect(dialog.getByLabel("Messages")).toBeVisible();
  await expect(dialog.getByLabel("Drawing")).toBeHidden();
  await expect(dialog.getByRole("switch")).toHaveCount(0);
  await dialog.getByLabel("Content").selectOption("Updates");
  await dialog.getByLabel("Node").selectOption("node-a");
  await dialog.getByRole("button", { name: "Add" }).click();
  await expect(widget(page, "Updates: node-a")).toBeVisible();

  await button(page, "Settings of Updates: node-a").click();
  await dialog.getByLabel("Title").fill("<b>Uplink</b>");
  await dialog.getByRole("button", { name: "Apply" }).click();
  await expect(widget(page, "<b>Uplink</b>")).toBeVisible();
  await button(page, "Remove Recent tasks").click();
  await expect(widget(page, "Recent tasks")).toHaveCount(0);
  await button(page, "Save").click();
  await expect(button(page, "Edit")).toBeVisible();
  await page.reload();
  await expect(widget(page, "<b>Uplink</b>")).toBeVisible();
  await expect(widget(page, "Recent tasks")).toHaveCount(0);
});

test("cancel and leaving give nothing up by surprise", async ({ page }) => {
  await open(page);
  await button(page, "Edit").click();
  await button(page, "Remove Recent tasks").click();
  await button(page, "Cancel").click();
  await expect(widget(page, "Recent tasks")).toBeVisible();

  await button(page, "Edit").click();
  await button(page, "Remove Recent tasks").click();
  await page.getByRole("link", { name: "Nodes", exact: true }).click();
  await button(page, "Stay here").click();
  await expect(button(page, "Save")).toBeVisible();
  await page.getByRole("link", { name: "Nodes", exact: true }).click();
  await button(page, "Leave").click();
  await expect(page.getByRole("heading", { name: "Nodes", exact: true })).toBeVisible();
});

test("two pages that edit do not lose work", async ({ page, context }) => {
  await open(page);
  const other = await context.newPage();
  await other.goto(info.url);
  for (const tab of [page, other]) await button(tab, "Edit").click();
  await button(page, "Remove Recent tasks").click();
  await button(page, "Save").click();
  await expect(other.getByRole("status").filter({ hasText: "changed on another device" })).toBeVisible();
  await expect(widget(other, "Recent tasks")).toBeVisible();

  await button(other, "Remove node-a").click();
  await button(other, "Save").click();
  await button(other, "Keep mine").click();
  await expect(button(other, "Edit")).toBeVisible();
  await expect(widget(page, "Recent tasks")).toBeVisible();
  await expect(widget(page, "node-a")).toHaveCount(0);

  for (const tab of [page, other]) await button(tab, "Edit").click();
  await button(page, "Remove VMs and containers").click();
  await button(page, "Save").click();
  await button(other, "Remove Recent tasks").click();
  await button(other, "Save").click();
  await button(other, "Load that one").click();
  await expect(widget(other, "VMs and containers")).toHaveCount(0);
  await expect(widget(other, "Recent tasks")).toBeVisible();
});

test("a new node brings its widget and a removed one takes it away", async ({ page }) => {
  await open(page);
  // Nobody has changed the dashboard, so the new server appears by itself.
  await page.getByRole("link", { name: "Nodes", exact: true }).click();
  await page.getByRole("button", { name: "Add node" }).first().click();
  await page.getByRole("dialog").getByLabel("Address").fill(`https://${info.nodes[1]!.host}/`);
  await page.getByRole("dialog").getByRole("button", { name: "Continue" }).click();
  await expect(page.getByRole("dialog").getByLabel("Name", { exact: true })).toBeVisible();
  await expect(page.getByLabel("Add its widget to the dashboard")).toHaveCount(0);
  await page.getByRole("dialog").getByRole("button", { name: "Cancel" }).click();

  await layout(page, [{ kind: "server", node: 1, w: 6 }, { kind: "guests", node: 1 }, { kind: "tasks" }]);
  await page.reload();
  await expect(page.getByRole("article", { name: "node-a" })).toBeVisible();
  await add(page, 1, "node-b");
  await page.getByRole("link", { name: "Dashboard" }).click();
  expect(await place(widget(page, "node-b"))).toBe("7 1 6 4");

  await page.getByRole("link", { name: "Nodes", exact: true }).click();
  await choose(page, card(page, "node-a"), "Remove");
  await page.getByRole("dialog").getByRole("button", { name: "Remove" }).click();
  await page.getByRole("link", { name: "Dashboard" }).click();
  await expect(widget(page, "node-b")).toBeVisible();
  await expect(page.locator(".widget-head h2")).toHaveText(["node-b", "Recent tasks"]);
});

test("a new node can stay out of the dashboard", async ({ page }) => {
  await open(page);
  await layout(page, [{ kind: "server", node: 1 }]);
  await page.getByRole("link", { name: "Nodes", exact: true }).click();
  await add(page, 1, "node-b", { widget: false });
  await page.getByRole("link", { name: "Dashboard" }).click();
  await expect(widget(page, "node-a")).toBeVisible();
  await expect(widget(page, "node-b")).toHaveCount(0);
});

test("a widget of a node that is no more can be removed", async ({ page }) => {
  await open(page);
  // As when another page saves a layout that it had open before the removal.
  await layout(page, [{ kind: "guests", node: 99 }, { kind: "tasks" }]);
  await expect(widget(page, "Recent tasks").getByRole("link", { name: "All tasks" })).toBeVisible();
  await expect(widget(page, "VMs and containers").getByText("This node was removed")).toBeVisible();
  await button(page, "Remove the widget").click();
  await expect(page.getByText("This node was removed")).toHaveCount(0);
});

test("nothing is powered from the dashboard", async ({ page }) => {
  await setUp(page);
  await add(page, 0, "node-a", { mac: "02:00:00:00:00:01" });
  await page.getByRole("link", { name: "Dashboard" }).click();
  const guests = widget(page, "VMs and containers");
  await guests.getByRole("button", { name: /^Actions of / }).first().click();
  await expect(page.getByRole("menuitem")).toHaveText(["Console", "Details"]);
  await page.keyboard.press("Escape");
  await expect(guests.getByText("stopped", { exact: true }).first()).toBeVisible();
  const power = page.getByRole("main").getByRole("button", { name: /^(Power on|Start|Shut down|Reboot|Stop)/ });
  await expect(power).toHaveCount(0);
  await command("stop 0");
  await expect(widget(page, "node-a").getByText("off", { exact: true })).toBeVisible();
  await expect(power).toHaveCount(0);
  // The name leads to where it is done.
  await widget(page, "node-a").getByRole("link", { name: "node-a" }).click();
  await expect(card(page, "node-a").getByRole("button", { name: "Power on" })).toBeVisible();
});

test("one column on a phone", async ({ page }) => {
  await page.setViewportSize({ width: 360, height: 740 });
  await open(page);
  expect(await overflow(page)).toBe(0);
  const names = () => page.locator(".widget-head h2").allTextContents();
  expect(await names()).toEqual(["node-a", "VMs and containers", "Recent tasks"]);
  await button(page, "Edit").click();
  expect(await overflow(page)).toBe(0);
  await expect(button(page, "Resize Recent tasks")).toBeHidden();
  await button(page, "Move Recent tasks up").click();
  expect(await names()).toEqual(["node-a", "Recent tasks", "VMs and containers"]);
  await expect(button(page, "Move Recent tasks up")).toBeFocused();
  await button(page, "Move node-a down").click();
  expect((await names()).slice(0, 2)).toEqual(["Recent tasks", "node-a"]);
});

test("leaving waits for a save on its way", async ({ page }) => {
  await open(page);
  await button(page, "Edit").click();
  await button(page, "Remove Recent tasks").click();
  let release = () => {};
  const held = new Promise<void>((resolve) => (release = resolve));
  await page.route("**/api/dashboard", async (route) => {
    await held;
    await route.continue();
  });
  await button(page, "Save").click();
  // What changes now would not be in the save.
  await expect(page.locator(".grid")).toHaveJSProperty("inert", true);
  await page.getByRole("link", { name: "Nodes", exact: true }).click();
  release();
  await expect(page.getByRole("heading", { name: "Nodes", exact: true })).toBeVisible();
  await expect(page.getByRole("dialog")).toHaveCount(0);
});

test("logging out asks before changes are lost", async ({ page }) => {
  await open(page);
  await button(page, "Edit").click();
  await button(page, "Remove Recent tasks").click();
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
