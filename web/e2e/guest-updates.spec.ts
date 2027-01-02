import { expect, type Page, test } from "@playwright/test";

import { add, choose, command, info, layout, overflow, setUp, tab, useServer, widget } from "./support.ts";

useServer();

const HTML = "<img src=x onerror=alert(1)>";
const REPORT = [
  "agent\t1", "system\tdebian 13", "updates\tyes",
  "source\tapt\tPackages\tyes",
  "item\tapt\tbash\t5.2.37-1\t5.2.37-2\t", "item\tapt\topenssl\t3.5.1\t3.5.2\tsecurity",
  `item\tapt\t${HTML}\t1\t2\t`, "item\tapt\tbig-thing\t1.0\t2.0\thand",
  "source\tpihole\tPi-hole\tyes", "item\tpihole\tCore\tv6.1.4\tv6.2\t",
].join("\n");

const HEADERS = { "x-rookery-cards": "02:00:00:00:01:02" };

/** What the agent in the guest sends. */
async function send(page: Page, what: string, data: string, key = ""): Promise<string> {
  const headers = key ? { ...HEADERS, authorization: `Bearer ${key}` } : HEADERS;
  const answer = await page.request.post(`${info.url}/agent/v1/${what}`, { headers, data });
  expect(answer.ok(), await answer.text()).toBe(true);
  return answer.text();
}

const updates = (page: Page) => page.getByRole("region", { name: "Updates", exact: true });

async function openGuest(page: Page): Promise<void> {
  page.on("dialog", () => expect(true, "script ran").toBe(false));
  await setUp(page);
  await add(page, 0, "node-a");
  await page.getByRole("link", { name: "VMs and containers" }).first().click();
  await page.getByRole("link", { name: "guest-102" }).click();
  await tab(page, "Updates");
}

/** Installs the agent from the page and gives back its key. */
async function install(page: Page, report = REPORT): Promise<string> {
  await updates(page).getByRole("button", { name: "Install the agent…" }).click();
  const dialog = page.getByRole("dialog");
  await dialog.getByLabel("Address of Rookery").fill("192.0.2.5");
  const shown = await dialog.locator("pre").textContent();
  const key = (await send(page, "join", `code\t${/ ([0-9a-f]{32}) /.exec(shown!)![1]}`)).trim().split("\t")[1]!;
  await send(page, "report", report, key);
  await expect(dialog.getByRole("status").first()).toContainText("The agent works");
  await dialog.getByRole("button", { name: "Close" }).click();
  return key;
}

test("the agent is installed with a command", async ({ page }) => {
  await openGuest(page);
  await expect(updates(page)).toContainText("An agent in the guest");
  await updates(page).getByRole("button", { name: "Install the agent…" }).click();
  const dialog = page.getByRole("dialog");
  const shown = dialog.locator("pre");
  // The test server listens only on this computer, so it has no address to propose.
  await expect(dialog).toContainText("Write the address");
  await expect(shown).toBeHidden();
  await dialog.getByLabel("Address of Rookery").fill("192.0.2.5");
  await expect(shown).toContainText("https://192.0.2.5:");
  await expect(shown).toContainText(/ no; /);
  await dialog.getByLabel("Let Rookery install updates").check();
  await expect(shown).toContainText(/ yes; /);
  await page.screenshot({ path: `${process.env.SHOTS ?? "test-results"}/agent-dialog.png` });
  expect(await overflow(page)).toBeLessThanOrEqual(0);
  await dialog.getByRole("button", { name: "Cancel" }).click();
  await install(page);
  await expect(updates(page).getByText("5 packages")).toBeVisible();
});

test("the page of a guest lists what waits in each source", async ({ page }) => {
  await openGuest(page);
  const key = await install(page);
  const part = updates(page);
  const rows = part.getByRole("listitem");
  await expect(rows).toHaveCount(5);
  // Security is first.
  await expect(rows.first()).toContainText("openssl");
  await expect(rows.first()).toContainText("security");
  await expect(rows.filter({ hasText: "big-thing" })).toContainText("by hand");
  await expect(part.getByText(HTML)).toBeVisible();
  await expect(part.getByRole("heading", { name: "Pi-hole" })).toBeVisible();
  await page.screenshot({ path: `${process.env.SHOTS ?? "test-results"}/guest-updates.png`, fullPage: true });
  expect(await overflow(page)).toBeLessThanOrEqual(0);

  await part.getByRole("button", { name: "Check for updates" }).click();
  await expect(part.getByText("checking for updates")).toBeVisible();
  expect(await send(page, "ask", "", key)).toBe("check\n");
  await send(page, "report", "agent\t1\nsystem\tdebian 13\nsource\tapt\tPackages\tyes\nerror\tapt\tE: no mirror", key);
  await expect(part.getByRole("alert")).toContainText("E: no mirror");
  await expect(part.getByText("no updates")).toHaveCount(0);

  await choose(page, part, "Remove the agent…");
  await page.getByRole("dialog").getByRole("button", { name: "Remove", exact: true }).click();
  await expect(part.getByRole("button", { name: "Install the agent…" })).toBeVisible();
});

test("guests are next to their node in the page of the updates", async ({ page }) => {
  await openGuest(page);
  await install(page);
  await page.getByRole("link", { name: /^Updates/ }).first().click();
  const node = page.getByRole("region", { name: "node-a", exact: true });
  const own = node.getByRole("list", { name: "VMs and containers" });
  await expect(own.getByRole("listitem")).toHaveCount(1);
  await expect(own).toContainText("5 packages, 1 for security");
  await expect(node).toContainText("without an agent");
  await page.screenshot({ path: `${process.env.SHOTS ?? "test-results"}/updates-guests.png`, fullPage: true });
  await own.getByRole("link", { name: "guest-102" }).click();
  await expect(updates(page)).toBeVisible();
  // The node and its guest both wait.
  await expect(page.getByRole("link", { name: "Updates: 2" }).first()).toBeAttached();
});

test("the agent and its updates fit on a phone", async ({ page }) => {
  await openGuest(page);
  await page.setViewportSize({ width: 390, height: 800 });
  await install(page);
  await expect(updates(page).getByText("openssl")).toBeVisible();
  expect(await overflow(page)).toBeLessThanOrEqual(0);
  await page.screenshot({ path: `${process.env.SHOTS ?? "test-results"}/guest-updates-phone.png`, fullPage: true });
  await page.goto(`${info.url}/#/updates`);
  await expect(page.getByRole("list", { name: "VMs and containers" })).toBeVisible();
  expect(await overflow(page)).toBeLessThanOrEqual(0);
  await page.goto(`${info.url}/#/guests`);
});

test("the agent finds the DNS, and the choice of the user wins", async ({ page }) => {
  await openGuest(page);
  const key = await install(page, `${REPORT}\nservice\tdns`);
  await tab(page, "Options");
  const dns = page.getByRole("switch", { name: /DNS/ });
  const follow = page.getByRole("button", { name: /^Follow the agent: .*DNS/ });
  await expect(dns).toBeChecked();
  await expect(page.getByText("The agent found this service.")).toBeVisible();
  await dns.uncheck();
  await expect(follow).toBeVisible();
  await send(page, "report", `${REPORT}\nservice\tdns`, key);
  await page.reload();
  await expect(dns).not.toBeChecked();
  await follow.click();
  await expect(dns).toBeChecked();
  await expect(follow).toHaveCount(0);
  await page.getByRole("button", { name: "Shut down" }).first().click();
  await expect(page.getByRole("dialog")).toContainText("It provides DNS to the network");
});

test("a guest with an unknown system cannot have an agent", async ({ page }) => {
  const net = "name=eth0,bridge=vmbr0,hwaddr=02:00:00:00:01:02,ip=dhcp";
  await command(`answer 0 /lxc/102/config ${JSON.stringify({ digest: "x", hostname: "guest-102", ostype: "alpine", net0: net })}`);
  await openGuest(page);
  await expect(updates(page)).toContainText("not supported");
  await expect(updates(page).getByRole("button")).toHaveCount(0);
});

test("the widget counts the updates of guests", async ({ page }) => {
  await openGuest(page);
  await install(page);
  await layout(page, [{ kind: "updates" }]);
  await page.getByRole("link", { name: "Dashboard" }).first().click();
  await expect(widget(page, "Updates").getByRole("link", { name: "1 guest to update" })).toBeVisible();
});
