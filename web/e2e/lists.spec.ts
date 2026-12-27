import { expect, type Page, test } from "@playwright/test";

import { add, card, command, layout, overflow, setUp, useServer, widget } from "./support.ts";

useServer();

const NEW_VERSION = "version 0 9.2.4";
const HTML = "<img src=x onerror=alert(1)>";

const dashboard = (page: Page) => page.getByRole("link", { name: "Dashboard" }).click();

test("the icon counts servers and opens the list", async ({ page }) => {
  await setUp(page);
  await add(page, 0, "node-a");
  await page.getByRole("link", { name: "Updates: 1 server", exact: true }).click();
  const list = page.getByRole("region", { name: "node-a" });
  await expect(list.getByText("3 packages")).toBeVisible();
  await expect(list.getByText("pve-manager")).toBeVisible();
  await expect(list.getByText("9.1.4")).toBeVisible();
  await expect(page.getByText("does not say which updates are for security")).toBeVisible();

  await command("stop 0");
  await expect(list.getByText(/^off, values of/)).toBeVisible();
  await expect(list.getByText("pve-manager")).toBeVisible();
  await page.setViewportSize({ width: 360, height: 740 });
  expect(await overflow(page)).toBe(0);
});

test("a server that never looked for updates says so", async ({ page }) => {
  await setUp(page);
  await command("answer 0 /tasks []");
  await command("answer 0 /apt/update []");
  await add(page, 0, "node-a");
  await layout(page, [{ kind: "updates" }]);
  await dashboard(page);
  await expect(widget(page, "Updates").getByText("never checked")).toBeVisible();
  await expect(page.getByRole("link", { name: "Updates", exact: true })).toBeVisible();
});

test("tasks say how they ended", async ({ page }) => {
  await setUp(page);
  await add(page, 0, "node-a");
  await add(page, 1, "node-b");
  await layout(page, [{ kind: "tasks" }]);
  await dashboard(page);
  const tasks = widget(page, "Recent tasks");
  await expect(tasks.getByRole("listitem")).toHaveCount(8);
  const failed = tasks.getByRole("listitem").filter({ hasText: "failed" });
  await expect(failed.first()).toContainText("redacted");
  await expect(failed.first()).toContainText("Start container 102");
  await expect(tasks.getByText("node-b")).toHaveCount(4);
  await expect(tasks.getByText("running").first()).toBeVisible();
});

test("the log has a filter by level", async ({ page }) => {
  page.on("dialog", () => expect(true, "script ran").toBe(false));
  await setUp(page);
  await command(NEW_VERSION);
  const time = Math.floor(Date.now() / 1000) * 1_000_000;
  await command(`answer 0 /journal [{"t":${time},"id":"pvedaemon","p":3,"msg":"${HTML}"}]`);
  await add(page, 0, "node-a");
  await layout(page, [{ kind: "log" }]);
  await dashboard(page);
  const log = widget(page, "Log");
  await expect(log.getByText(HTML)).toBeVisible();
  await expect(log.locator("img")).toHaveCount(0);
  await expect(log.getByRole("listitem").getByText("error", { exact: true })).toBeVisible();
  const asked = page.waitForRequest((request) => request.url().includes("/log?level=error"));
  await log.getByLabel("Messages").selectOption("Errors");
  await asked;
  await page.reload();
  await expect(log.getByLabel("Messages")).toHaveValue("warning");
});

test("an old node has no levels", async ({ page }) => {
  await setUp(page);
  await add(page, 0, "node-a");
  await layout(page, [{ kind: "log" }]);
  await dashboard(page);
  await expect(widget(page, "Log").getByText("no log levels before Proxmox VE 9.2.4")).toBeVisible();
  await expect(widget(page, "Log").getByText("service[1]: message").first()).toBeVisible();
});

test("new messages do not move who is reading", async ({ page }) => {
  await page.clock.install();
  await setUp(page);
  await command(NEW_VERSION);
  const start = Math.floor(Date.now() / 1000) - 1000;
  const messages = (count: number) =>
    JSON.stringify(Array.from({ length: count }, (_, i) => ({ t: (start + i) * 1e6, id: "x", p: 3, msg: `line ${i}` })));
  await command(`answer 0 /journal ${messages(60)}`);
  await add(page, 0, "node-a");
  await layout(page, [{ kind: "log" }]);
  await dashboard(page);
  const line = widget(page, "Log").getByText("line 30", { exact: true });
  await line.scrollIntoViewIfNeeded();
  const before = await line.boundingBox();
  await command(`answer 0 /journal ${messages(70)}`);
  // The server keeps an answer for ten seconds.
  await new Promise((resolve) => setTimeout(resolve, 10_000));
  await page.clock.runFor(16_000);
  await expect(widget(page, "Log").getByText("line 69")).toBeAttached();
  expect((await line.boundingBox())!.y).toBeCloseTo(before!.y, 0);
});

test("a refused log names the privilege", async ({ page }) => {
  await setUp(page);
  await command("refuse 0 /journal");
  await add(page, 0, "node-a");
  await layout(page, [{ kind: "log" }]);
  await dashboard(page);
  await expect(widget(page, "Log").getByText("pveum role modify Rookery")).toBeVisible();
  await expect(widget(page, "Log").getByText("Sys.Syslog").first()).toBeVisible();
});

test("the server list names a missing privilege", async ({ page }) => {
  await setUp(page);
  await add(page, 0, "node-a");
  await command('answer 0 //access/permissions {"/":{"Sys.Audit":1,"Sys.PowerMgmt":1,"VM.Audit":1,"Datastore.Audit":1}}');
  await expect(card(page, "node-a").getByText("The token lacks Sys.Syslog")).toBeVisible();
});

test("a slow log is asked for once at a time", async ({ page }) => {
  await page.clock.install();
  await setUp(page);
  await add(page, 0, "node-a");
  await add(page, 1, "node-b");
  await command("hang 0 /journal");
  await layout(page, [{ kind: "log" }]);
  const asked = new Map<string, number>();
  page.on("request", (request) => {
    const node = /nodes\/(\d+)\/log/.exec(request.url())?.[1];
    if (node) asked.set(node, (asked.get(node) ?? 0) + 1);
  });
  await dashboard(page);
  await expect(widget(page, "Log").getByText("service[1]: message").first()).toBeVisible();
  await expect.poll(async () => {
    await page.clock.runFor(16_000);
    return Math.max(...asked.values());
  }).toBeGreaterThan(4);
  expect(Math.min(...asked.values())).toBe(1);
});

test("rows get their date after midnight", async ({ page }) => {
  await page.clock.install();
  await setUp(page);
  await add(page, 0, "node-a");
  await layout(page, [{ kind: "tasks" }]);
  await dashboard(page);
  const backup = widget(page, "Recent tasks").getByRole("listitem").filter({ hasText: "Backup" });
  await expect(backup).toBeVisible();
  const day = new Intl.DateTimeFormat("en-US", { day: "numeric", month: "short" }).format(new Date());
  await expect(backup).not.toContainText(day);
  await page.clock.fastForward("48:00:00");
  await expect(backup).toContainText(day);
});

test("a failed read keeps the rows", async ({ page }) => {
  await page.clock.install();
  await setUp(page);
  await add(page, 0, "node-a");
  await layout(page, [{ kind: "tasks" }]);
  await dashboard(page);
  const rows = page.getByRole("list", { name: "Recent tasks" }).getByRole("listitem");
  await expect(rows).toHaveCount(4);
  await page.route("**/tasks", (route) => route.abort());
  await page.clock.runFor(16_000);
  await expect(widget(page, "Recent tasks").getByText("Rookery does not answer")).toBeVisible();
  await expect(rows).toHaveCount(4);
});
