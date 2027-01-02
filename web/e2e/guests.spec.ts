import { expect, type Page, test } from "@playwright/test";

import { add, command, info, overflow, setUp, useServer } from "./support.ts";

useServer();

const HTML = "<img src=x onerror=alert(1)>";

async function open(page: Page): Promise<void> {
  await page.getByRole("link", { name: /^VMs and containers/ }).click();
  await expect(page.getByRole("heading", { name: "VMs and containers", level: 1 })).toBeVisible();
}

const row = (page: Page, name: string) => page.getByRole("listitem", { name, exact: true });

/** What the page of a guest will do in the next task. */
async function always(page: Page, vmid: number): Promise<void> {
  const status = await page.evaluate(async (vmid) => {
    const { csrf } = await (await fetch("/api/session")).json();
    const response = await fetch(`/api/nodes/1/guests/${vmid}`, {
      method: "PUT",
      headers: { "content-type": "application/json", "x-csrf-token": csrf },
      body: JSON.stringify({ mode: "always", chosen: {} }),
    });
    return response.status;
  }, vmid);
  expect(status).toBe(200);
}

test("the list shows MAC and IP and is filtered", async ({ page }) => {
  await setUp(page);
  await add(page, 0, "node-a");
  await add(page, 1, "node-b");
  await open(page);
  await expect(row(page, "guest-102")).toHaveCount(2);
  const first = row(page, "guest-102").first();
  await expect(first).toContainText("02:00:00:00:01:02");
  await expect(first).toContainText("192.0.2.20");
  await expect(first).toContainText("fixed");
  await expect(page.getByRole("region", { name: "node-a" }).getByRole("listitem", { name: "guest-102", exact: true })).toHaveCount(1);
  await page.getByRole("button", { name: "Filters" }).click();
  await page.getByLabel("Node", { exact: true }).selectOption("node-b");
  await expect(row(page, "guest-102")).toHaveCount(1);
  await page.getByLabel("State", { exact: true }).selectOption("stopped");
  await expect(page.getByRole("listitem")).toHaveCount(2);
  await page.getByLabel("State", { exact: true }).selectOption("All");
  await page.getByLabel("Tag", { exact: true }).selectOption("tag-1");
  await expect(page.getByRole("listitem").filter({ hasText: "guest-" })).toHaveCount(1);
  // Going away and back keeps the filter.
  await page.getByRole("link", { name: "Nodes", exact: true }).click();
  await page.goBack();
  await expect(page.getByLabel("Tag", { exact: true })).toHaveValue("tag-1");
  await expect(row(page, "guest-102")).toHaveCount(1);
  await page.getByLabel("Search", { exact: true }).fill("nothing like this");
  await page.getByRole("button", { name: "Clear the filter" }).click();
  await expect(row(page, "guest-102")).toHaveCount(2);
});

test("cards inside a guest are behind a count", async ({ page }) => {
  await setUp(page);
  await add(page, 0, "node-a");
  await open(page);
  const vm = row(page, "guest-101");
  await expect(vm).toContainText("192.0.2.21");
  await expect(vm.getByText("198.51.100.1")).toBeHidden();
  await vm.getByText("1 more").click();
  await expect(vm.getByText("198.51.100.1")).toBeVisible();
  // It stays open while the list goes on changing.
  await command('answer 0 /lxc [{"vmid":102,"name":"guest-102","status":"stopped"}]');
  await expect(row(page, "guest-102")).toContainText("stopped");
  await expect(vm.getByText("198.51.100.1")).toBeVisible();
});

test("a guest of a node that is off keeps its last address", async ({ page }) => {
  await setUp(page);
  await add(page, 0, "node-a");
  await open(page);
  await expect(row(page, "guest-101")).toContainText("192.0.2.21");
  await command("stop 0");
  await expect(row(page, "guest-101")).toContainText("was running");
  await expect(row(page, "guest-101")).toContainText("192.0.2.21");
  await expect(row(page, "guest-101")).toContainText("last seen");
  await expect(row(page, "guest-101")).toHaveClass(/off/);
});

test("an alarm is first in the list and in the top bar", async ({ page }) => {
  await setUp(page);
  await add(page, 0, "node-a");
  await open(page);
  await expect(row(page, "guest-104")).toBeVisible();
  await always(page, 104);
  await expect(page.getByRole("link", { name: "VMs and containers: 1 alarm" })).toBeVisible();
  await expect(page.getByRole("listitem").filter({ hasText: "guest-" }).first()).toContainText("guest-104");
  await expect(row(page, "guest-104")).toContainText("stopped, should be on");
});

test("names and tags are text", async ({ page }) => {
  page.on("dialog", () => expect(true, "script ran").toBe(false));
  await setUp(page);
  const guest = { vmid: 102, name: HTML, status: "running", tags: `${HTML.replaceAll(" ", "/")};b` };
  await command(`answer 0 /lxc ${JSON.stringify([guest])}`);
  await add(page, 0, "node-a");
  await open(page);
  await expect(page.getByText(HTML)).toBeVisible();
  await expect(page.locator("main img")).toHaveCount(0);
});

test("a missing address has a reason", async ({ page }) => {
  await setUp(page);
  await command("refuse 0 /qemu/101/agent/network-get-interfaces");
  await add(page, 0, "node-a");
  await command('answer 0 //access/permissions {"/":{"Sys.Audit":1,"VM.Audit":1}}');
  await open(page);
  await expect(row(page, "guest-101")).toContainText("the token cannot read it");
  await expect(page.getByText(/--privs "(VM.PowerMgmt )?VM.GuestAgent.Audit( VM.PowerMgmt)?"/)).toBeVisible();
});

test("addresses are copied from the keyboard", async ({ page, context }) => {
  await context.grantPermissions(["clipboard-read", "clipboard-write"], { origin: info.url });
  await setUp(page);
  await add(page, 0, "node-a");
  await open(page);
  await page.getByRole("button", { name: "Copy 192.0.2.20" }).focus();
  await page.keyboard.press("Enter");
  await expect(page.getByRole("status").getByText("Copied: 192.0.2.20")).toBeAttached();
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe("192.0.2.20");
});

test("the list fits a phone", async ({ page }) => {
  await page.setViewportSize({ width: 360, height: 740 });
  await setUp(page);
  await add(page, 0, "node-a");
  await open(page);
  await expect(row(page, "guest-101")).toContainText("192.0.2.21");
  expect(await overflow(page)).toBeLessThanOrEqual(0);
  if (process.env.SHOTS) await page.screenshot({ path: `${process.env.SHOTS}/guests-phone.png` });
  await page.setViewportSize({ width: 1280, height: 720 });
  if (process.env.SHOTS) await page.screenshot({ path: `${process.env.SHOTS}/guests.png` });
});
