import { expect, type Page, test } from "@playwright/test";

import { add, command, overflow, setUp, tab, useServer } from "./support.ts";

useServer();

const UPID = "UPID:node-a:0000000A:00000001:6B49D200:vzstart:102:user@pve:";
const task = (n: number, status?: string) => ({
  upid: UPID.replace("0000000A", String(n).padStart(8, "0")), type: "vzstart", id: "102", user: "user@pve",
  starttime: 1799990000 - n * 60, ...(status && { endtime: 1799990001 - n * 60, status }),
});
const record = (n: number, p = 3) => ({ t: (1799990000 - n) * 1_000_000, id: "service", p, msg: `message <i>${n}</i>` });
const journal = (cursor: string, ...records: object[]) =>
  command(`answer 0 /journal ${JSON.stringify([{ ty: "cursor", c: cursor }, ...records, { ty: "cursor", c: "end" }])}`);

const logs = (page: Page) => page.getByRole("link", { name: "Logs" }).click();
const list = (page: Page) => page.locator("main .feed");

test("the text of a running task grows", async ({ page }) => {
  await setUp(page);
  await command(`answer 0 /tasks ${JSON.stringify([task(0), ...Array.from({ length: 49 }, (_, i) => task(i + 1, "OK")), task(50, "failure")])}`);
  const path = `/tasks/${task(0).upid}`;
  await command(`answer 0 ${path}/status {"status":"running"}`);
  await command(`answer 0 ${path}/log [{"n":1,"t":"first <b>line</b>"}]`);
  await add(page, 0, "node-a");
  await logs(page);
  await expect(list(page).getByRole("listitem")).toHaveCount(50);
  await page.getByRole("button", { name: "Older" }).click();
  await expect(list(page).getByRole("listitem")).toHaveCount(51);
  await expect(page.getByRole("button", { name: "Older" })).toBeHidden();
  await list(page).getByRole("button", { name: "Text of Start container 102" }).first().click();
  const dialog = page.getByRole("dialog");
  await expect(dialog).toContainText("first <b>line</b>");
  await expect(dialog).toContainText("still running");
  await command(`answer 0 ${path}/log [{"n":2,"t":"second"}]`);
  await expect(dialog).toContainText("second");
  await command(`answer 0 ${path}/log []`);
  await command(`answer 0 ${path}/status {"status":"stopped","exitstatus":"OK"}`);
  await expect(dialog.getByText("still running")).toHaveCount(0);
});

test("the page of a guest leads to its tasks", async ({ page }) => {
  await setUp(page);
  await command(`answer 0 /tasks ${JSON.stringify([task(1, "OK")])}`);
  await add(page, 0, "node-a");
  await page.getByRole("link", { name: /^VMs and containers/ }).first().click();
  await page.getByRole("link", { name: "guest-102" }).click();
  await tab(page, "Tasks");
  const card = page.getByRole("region", { name: "Latest tasks" });
  await expect(card).toContainText("Start container 102");
  await card.getByRole("link", { name: "All tasks" }).click();
  await expect(page.getByLabel("ID of a VM or container")).toHaveValue("102");
  await expect(list(page)).toContainText("Start container 102");
});

test("the tasks of all the nodes are one list", async ({ page }) => {
  await setUp(page);
  await command(`answer 0 /tasks ${JSON.stringify([task(1, "OK")])}`);
  const other = (n: number, status?: string) => ({ ...task(n, status), upid: task(n).upid.replace("node-a", "node-b"), id: "103" });
  await command(`answer 1 /tasks ${JSON.stringify([other(0), other(2, "failure")])}`);
  const errors = "/tasks?source=all&limit=5000&statusfilter=warning,error,unknown";
  await command(`answer 0 ${errors} []`);
  await command(`answer 1 ${errors} ${JSON.stringify([other(2, "failure")])}`);
  await add(page, 0, "node-a");
  await add(page, 1, "node-b");
  await logs(page);
  const place = page.getByLabel("Node", { exact: true });
  await expect(place).toHaveValue("");
  const rows = list(page).getByRole("listitem");
  await expect(rows).toHaveCount(3);
  await expect(rows.nth(0)).toContainText("node-b");
  await expect(rows.nth(1)).toContainText("node-a");
  await page.getByLabel("State").selectOption("Only errors");
  await expect(rows).toHaveCount(1);
  await expect(rows).toContainText("failure");
  await page.getByLabel("State").selectOption("Running");
  await expect(rows).toHaveCount(1);
  await page.reload();
  await expect(page.getByLabel("State")).toHaveValue("running");
  await expect(rows).toHaveCount(1);
  await page.getByLabel("State").selectOption("");
  await expect(rows).toHaveCount(3);
  await command("stop 1");
  await page.getByRole("button", { name: "Read again" }).click();
  await expect(rows).toHaveCount(1);
  await expect(page.locator(".notes")).toContainText("did not answer");
  await expect(page.locator(".notes")).toContainText("node-b");
  await command("resume 1");
  await page.getByRole("link", { name: "System" }).click();
  await expect(place).not.toHaveValue("");
  await expect(place.getByRole("option")).toHaveCount(2);
});

test("a late answer to an old question changes nothing", async ({ page }) => {
  await setUp(page);
  await command(`answer 0 /tasks ${JSON.stringify(Array.from({ length: 51 }, (_, i) => task(i, "OK")))}`);
  await command(`answer 1 /tasks ${JSON.stringify([{ ...task(1, "OK"), upid: task(1).upid.replace("node-a", "node-b") }])}`);
  await add(page, 0, "node-a");
  await add(page, 1, "node-b");
  let release = () => {};
  const held = new Promise<void>((done) => (release = done));
  await page.route(/\/api\/tasks\?start=0$/, async (route) => {
    const response = await route.fetch();
    const body = await response.json();
    await held;
    await route.fulfill({ response, json: { ...body, missing: [1], more: true } });
  });
  const late = page.waitForResponse(/\/api\/tasks\?start=0$/);
  await logs(page);
  await page.getByLabel("Node", { exact: true }).selectOption("node-b");
  await expect(list(page).getByRole("listitem")).toHaveCount(1);
  release();
  await (await late).finished();
  await page.waitForTimeout(200);
  await expect(page.locator(".notes")).toHaveText("");
  await expect(list(page).getByRole("listitem")).toHaveCount(1);
});

test("the system log has filters and older messages", async ({ page }) => {
  await setUp(page);
  await command("version 0 9.2.4");
  await journal("s=1", record(1), record(0, 4));
  await add(page, 0, "node-a");
  await logs(page);
  await page.getByRole("link", { name: "System" }).click();
  await expect(list(page).getByRole("listitem")).toHaveCount(2);
  // The newest is the first.
  await expect(list(page).getByRole("listitem").first()).toContainText("message <i>0</i>");
  await journal("s=0", record(2));
  await page.getByRole("button", { name: "Older" }).click();
  await expect(list(page).getByRole("listitem").last()).toContainText("message <i>2</i>");
  await page.getByLabel("Messages").selectOption("error");
  await expect(list(page).getByRole("listitem")).toHaveCount(1);
  await page.getByLabel("Service").fill("a b");
  await page.keyboard.press("Enter");
  await expect(page.getByText("A service name can have")).toBeVisible();
  await page.getByLabel("Service").fill("");
  await page.getByLabel("From").fill("2026-01-01T10:00");
  await page.getByLabel("To", { exact: true }).fill("2026-01-20T10:00");
  await page.keyboard.press("Enter");
  await expect(page.getByText("up to 7 days")).toBeVisible();
  await page.getByLabel("To", { exact: true }).fill("2026-01-02T10:00");
  await page.keyboard.press("Enter");
  await expect(list(page).getByRole("listitem")).toHaveCount(1);
  await expect(page.getByRole("button", { name: "Older" })).toBeHidden();
  await page.setViewportSize({ width: 360, height: 800 });
  if (process.env.SHOTS) await page.screenshot({ path: `${process.env.SHOTS}/logs-phone.png` });
  expect(await overflow(page)).toBeLessThanOrEqual(0);
  if (process.env.SHOTS) {
    await page.setViewportSize({ width: 1280, height: 800 });
    await page.screenshot({ path: `${process.env.SHOTS}/logs.png` });
  }
  await page.reload();
  await expect(page.getByLabel("Messages")).toHaveValue("error");
  await command("stop 0");
  await expect(page.getByText("cannot be read while the node is off")).toBeVisible();
});

test("a cut log says how many messages it shows", async ({ page }) => {
  await setUp(page);
  await add(page, 0, "node-a");
  const entries = Array.from({ length: 1234 }, (_, n) => ({ time: 1799990000 + n, source: "x", level: "info", message: `m${n}` }));
  await page.route(/\/journal/, (route) => route.fulfill({ json: { entries, before: null, cut: true, levels: true } }));
  await logs(page);
  await page.getByRole("link", { name: "System" }).click();
  await expect(page.getByText("Only the oldest 1,234 of this range")).toBeVisible();
});
