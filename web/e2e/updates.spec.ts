import { expect, type Page, test } from "@playwright/test";

import { add, card, command, info, layout, overflow, setUp, useServer, widget } from "./support.ts";

useServer();

const ROOT = "password-of-root";
const HTML = "<img src=x onerror=alert(1)>";
const LIST = [
  { Package: "bash", OldVersion: "5.2.37-1", Version: "5.2.37-2", Origin: "Debian" },
  { Package: "libexample1", OldVersion: "0.9-1", Version: "1.0-1", Origin: "Debian" },
  { Package: "example", OldVersion: "0.9-1", Version: "1.0-1", Origin: "Debian" },
];
const CHANGES = [{
  source: "example",
  packages: ["libexample1", "example"].map((name) => ({ package: name, action: "upgrade", "old-version": "0.9-1", "new-version": "1.0-1" })),
  entries: [{ package: "example", version: "1.0-1", distributions: "trixie", changes: `  * ${HTML}` }],
}];
const UPID = "UPID:node-a:0000000A:00000001:6B49D200:aptupdate::root@pam:";

const updates = (page: Page) => page.getByRole("region", { name: "node-a", exact: true });
const state = (page: Page) => page.getByRole("status").first();
const rows = (page: Page) => page.locator(".xterm-rows");

/** A node with everything that this version knows, and its page of the updates. */
async function ready(page: Page, version = "9.2.31", hostsPanel = false): Promise<void> {
  page.on("dialog", () => expect(true, "script ran").toBe(false));
  await setUp(page);
  await command(`version 0 ${version}`);
  await command(`root 0 ${ROOT}`);
  await command(`root_post 0 /apt/update ${UPID}`);
  await command(`as_root 0 /tasks/${UPID}/status {"status":"stopped","exitstatus":"OK"}`);
  await command(`as_root 0 /apt/update ${JSON.stringify(LIST)}`);
  await command(`as_root 0 /apt/update-changelogs ${JSON.stringify(CHANGES)}`);
  const now = Math.floor(Date.now() / 1000);
  const task = { upid: "x", type: "aptupdate", id: "", user: "root@pam", starttime: now - 60, endtime: now - 50, status: "OK" };
  await command(`answer 0 /tasks ${JSON.stringify([task])}`);
  await add(page, 0, "node-a", { hostsPanel });
  await page.getByRole("link", { name: /^Updates/ }).first().click();
  await expect(updates(page).getByText("3 packages")).toBeVisible();
}

/** Opens the dialog of the installation and gives the password. */
async function install(page: Page): Promise<void> {
  await updates(page).getByRole("button", { name: "Install…" }).click();
  await page.getByLabel("Password of root@pam").fill(ROOT);
  await page.getByRole("dialog").getByRole("button", { name: "Open the terminal" }).click();
  await expect(state(page)).toHaveText("Connected");
}

test("a check with the password of root brings what changes", async ({ page }) => {
  await ready(page);
  const node = updates(page);
  await expect(node.getByText("pve-manager")).toBeVisible();
  // It lasts a moment.
  await command(`as_root 0 /tasks/${UPID}/status {"status":"running"}`);
  await node.getByRole("button", { name: "Check for updates" }).click();
  const dialog = page.getByRole("dialog");
  await expect(dialog).toContainText("node-a");
  await dialog.getByLabel("Password of root@pam").fill("wrong");
  await dialog.getByRole("button", { name: "Check", exact: true }).click();
  await expect(dialog.getByRole("alert")).toContainText("wrong");
  await dialog.getByLabel("Password of root@pam").fill(ROOT);
  await dialog.getByRole("button", { name: "Check", exact: true }).click();
  await expect(dialog).toBeHidden();
  await expect(node.getByText("Checking for updates")).toBeVisible();
  await expect(node.getByRole("button", { name: "Check for updates" })).toBeDisabled();
  await command(`answer 0 /apt/update ${JSON.stringify(LIST)}`);
  await command(`as_root 0 /tasks/${UPID}/status {"status":"stopped","exitstatus":"OK"}`);
  await expect(node.getByText("libexample1")).toBeVisible();
  await expect(node.getByText("pve-manager")).toHaveCount(0);

  // One changelog for the two packages of the same source.
  const changes = node.getByText("Changes of example");
  await expect(changes).toHaveCount(1);
  await expect(node.getByText(HTML)).toBeHidden();
  await changes.click();
  await expect(node.getByText(HTML)).toBeVisible();
  await expect(node.locator("img")).toHaveCount(0);
  await page.setViewportSize({ width: 360, height: 740 });
  expect(await overflow(page)).toBe(0);
  if (process.env.SHOTS) await page.screenshot({ path: `${process.env.SHOTS}/updates-phone.png`, fullPage: true });
  await page.setViewportSize({ width: 1280, height: 800 });
  if (process.env.SHOTS) await page.screenshot({ path: `${process.env.SHOTS}/updates.png`, fullPage: true });
});

test("the keyboard stays in a changelog when something else changes", async ({ page }) => {
  await ready(page);
  const node = updates(page);
  const long = [{ ...CHANGES[0], entries: [{ ...CHANGES[0].entries[0], changes: "a line\n".repeat(200) }] }];
  await command(`as_root 0 /apt/update-changelogs ${JSON.stringify(long)}`);
  await command(`answer 0 /apt/update ${JSON.stringify(LIST)}`);
  const check = async () => {
    await node.getByRole("button", { name: "Check for updates" }).click();
    await page.getByLabel("Password of root@pam").fill(ROOT);
    await page.getByRole("dialog").getByRole("button", { name: "Check", exact: true }).click();
    await expect(page.getByRole("dialog")).toBeHidden();
  };
  await check();
  await node.getByText("Changes of example").click();
  const text = node.locator(".changelog pre");
  // The next check fails while someone reads.
  await command(`as_root 0 /tasks/${UPID}/status {"status":"running"}`);
  await check();
  await text.focus();
  await text.evaluate((element) => element.scrollTo(0, 500));
  await command(`as_root 0 /tasks/${UPID}/status {"status":"stopped","exitstatus":"no network"}`);
  await expect(node.getByRole("alert")).toContainText("no network");
  await expect(text).toBeFocused();
  expect(await text.evaluate((element) => element.scrollTop)).toBe(500);

  // Another list has another changelog, and the keyboard stays near.
  const shorter = [{ ...CHANGES[0], entries: [{ ...CHANGES[0].entries[0], changes: "another" }] }];
  await command(`as_root 0 /apt/update-changelogs ${JSON.stringify(shorter)}`);
  await command(`as_root 0 /tasks/${UPID}/status {"status":"running"}`);
  await check();
  await text.focus();
  await command(`as_root 0 /tasks/${UPID}/status {"status":"stopped","exitstatus":"OK"}`);
  await expect(text).toHaveText("another");
  await expect(node.locator("summary")).toBeFocused();
});

test("a check that fails says why", async ({ page }) => {
  await ready(page);
  await command(`as_root 0 /tasks/${UPID}/status {"status":"stopped","exitstatus":"no network ${HTML}"}`);
  await updates(page).getByRole("button", { name: "Check for updates" }).click();
  await page.getByLabel("Password of root@pam").fill(ROOT);
  await page.getByRole("dialog").getByRole("button", { name: "Check", exact: true }).click();
  await expect(updates(page).getByRole("alert")).toContainText("no network <img");
});

test("the terminal of an installation can be closed and opened again", async ({ page }) => {
  await ready(page, "9.2.31", true);
  await updates(page).getByRole("button", { name: "Install…" }).click();
  const dialog = page.getByRole("dialog");
  await expect(dialog).toContainText("3 packages");
  await expect(dialog).toContainText("a new kernel");
  await expect(dialog).toContainText("guest-102");
  await expect(dialog).toContainText("stay on");
  await expect(dialog).toContainText("asks you before it installs");
  // Rookery runs on this one.
  await expect(dialog).toContainText("tmux");
  if (process.env.SHOTS) await page.screenshot({ path: `${process.env.SHOTS}/install.png` });
  await dialog.getByRole("button", { name: "Cancel" }).click();
  await install(page);
  expect(new URL(page.url()).pathname + new URL(page.url()).search).toBe("/console.html?node=1&upgrade");
  await expect(page).toHaveTitle("Updates of node-a · Rookery");
  await expect(page.getByText("tmux is not on this node")).toBeVisible();
  await expect(page.getByText("answer no")).toBeVisible();
  await expect(rows(page)).toContainText("Starting system upgrade");
  await command('write 0 - "Do you want to continue? [Y/n] "');
  await expect(rows(page)).toContainText("continue?");
  if (process.env.SHOTS) await page.screenshot({ path: `${process.env.SHOTS}/upgrade.png` });
  await page.setViewportSize({ width: 360, height: 740 });
  expect(await overflow(page)).toBe(0);

  await page.getByRole("link", { name: "Updates", exact: true }).click();
  await expect(updates(page).getByText("Installing updates")).toBeVisible();
  await expect(updates(page).getByRole("button", { name: "Install…" })).toHaveCount(0);
  await updates(page).getByRole("link", { name: "Open the terminal" }).click();
  await expect(rows(page)).toContainText("Starting system upgrade");
  await expect(rows(page)).toContainText("continue?");

  await command("answer 0 /apt/update []");
  await command('write 0 - "\\r\\nYour System is up-to-date\\r\\n\\r\\nstarting shell\\r\\n"');
  await expect(state(page)).toHaveText("Ended");
  await expect(page.getByText("The node has no more updates")).toBeVisible();
  await expect(rows(page)).toContainText("up-to-date");
  await page.getByRole("link", { name: "Updates", exact: true }).click();
  await expect(updates(page).getByText("no updates")).toBeVisible();
  await expect(updates(page).getByText("The node has no more updates")).toBeVisible();
});

test("with tmux the node goes on without the terminal", async ({ page }) => {
  await ready(page);
  await command("tmux 0 empty");
  await install(page);
  await expect(page.getByText("The node keeps this installation")).toBeVisible();
  await command('write 0 - "Setting up bash"');
  await expect(rows(page)).toContainText("Setting up bash");
  await command("close_consoles 0");
  await expect(page.getByText("The node goes on")).toBeVisible();
  await expect(page.getByText("The node keeps this installation")).toBeHidden();
  await page.getByRole("link", { name: "Updates", exact: true }).click();
  await expect(updates(page).getByText("The node goes on")).toBeVisible();
  await updates(page).getByRole("button", { name: "Open it again" }).click();
  await page.getByLabel("Password of root@pam").fill(ROOT);
  await page.getByRole("dialog").getByRole("button", { name: "Open the terminal" }).click();
  await expect(state(page)).toHaveText("Connected");
  // Lost again. The same button is here too.
  await command("close_consoles 0");
  await page.getByRole("button", { name: "Open it again" }).click();
  await page.getByLabel("Password of root@pam").fill(ROOT);
  await page.getByRole("dialog").getByRole("button", { name: "Open the terminal" }).click();
  await expect(state(page)).toHaveText("Connected");
  await command("leave_tmux 0 end");
  await expect(page.getByText("Still to install: 3 packages")).toBeVisible();
});

test("the terminal comes back after a lost connection with Rookery", async ({ page }) => {
  await page.addInitScript(() => {
    const Real = window.WebSocket;
    (window as unknown as { sockets: WebSocket[] }).sockets = [];
    window.WebSocket = class extends Real {
      constructor(url: string | URL) {
        super(url);
        (window as unknown as { sockets: WebSocket[] }).sockets.push(this);
      }
    };
  });
  await ready(page);
  await install(page);
  await page.evaluate(() => (window as unknown as { sockets: WebSocket[] }).sockets[0]!.close());
  await expect(state(page)).toHaveText("Disconnected");
  await expect(page.getByRole("alert")).toContainText("goes on");
  await page.getByRole("button", { name: "Connect again" }).click();
  await expect(state(page)).toHaveText("Connected");
  await expect(rows(page)).toContainText("Starting system upgrade");
});

test("another login gives the password for the same terminal", async ({ page, browser }) => {
  await ready(page);
  await install(page);
  const url = page.url();
  const other = await (await browser.newContext({ ignoreHTTPSErrors: true })).newPage();
  await other.goto(url);
  await expect(other.getByRole("alert")).toContainText(/log in/i);
  await other.getByRole("link", { name: "Rookery" }).click();
  await other.getByLabel("Password").fill("correct horse battery");
  await other.getByRole("button", { name: "Log in" }).click();
  await expect(other.getByRole("heading", { name: "Dashboard" })).toBeVisible();
  await other.goto(url);
  await other.getByRole("button", { name: "Give the password" }).click();
  await other.getByLabel("Password of root@pam").fill(ROOT);
  await other.getByRole("dialog").getByRole("button", { name: "Open the terminal" }).click();
  await expect(rows(other)).toContainText("Starting system upgrade");
  await command('write 0 - "\\r\\nYour System is up-to-date\\r\\n\\r\\nstarting shell\\r\\n"');
  await expect(other.getByText("The node has no more updates")).toBeVisible();

  // Who comes after the end sees how it ended, and starts nothing.
  await other.context().clearCookies();
  await other.goto(info.url);
  await other.getByLabel("Password").fill("correct horse battery");
  await other.getByRole("button", { name: "Log in" }).click();
  await expect(other.getByRole("heading", { name: "Dashboard" })).toBeVisible();
  await other.goto(url);
  await other.getByRole("button", { name: "Give the password" }).click();
  await other.getByLabel("Password of root@pam").fill(ROOT);
  await other.getByRole("dialog").getByRole("button", { name: "Open the terminal" }).click();
  await expect(state(other)).toHaveText("Ended");
  await expect(rows(other)).toContainText("Starting system upgrade");
  await other.context().close();
});

test("a new kernel offers the reboot", async ({ page }) => {
  await ready(page);
  await expect(updates(page).getByRole("button", { name: "Reboot…" })).toHaveCount(0);
  await command('answer 0 /apt/versions [{"Package":"proxmox-ve","RunningKernel":"6.17.2-1-pve"},{"Package":"proxmox-kernel-6.17.9-1-pve-signed","CurrentState":"Installed"}]');
  // The list is read again after a check.
  await updates(page).getByRole("button", { name: "Check for updates" }).click();
  await page.getByLabel("Password of root@pam").fill(ROOT);
  await page.getByRole("dialog").getByRole("button", { name: "Check", exact: true }).click();
  await expect(updates(page).getByText("6.17.9-1-pve")).toBeVisible();
  await updates(page).getByRole("button", { name: "Reboot…" }).click();
  await expect(page.getByRole("dialog")).toContainText("Reboot node-a?");
  await expect(page.getByRole("dialog")).toContainText("guest-102");
});

test("the history tells what was installed, and what was interrupted", async ({ page }) => {
  await ready(page);
  const packages = [{ package: "bash", action: "upgrade", "old-version": "5.2.37-1", "new-version": "5.2.37-2" }];
  const history = [
    { "start-time": 1_799_990_000, "start-index": 1, "command-line": `apt-get ${HTML}`, packages },
    { "start-time": 1_799_900_000, "end-time": 1_799_900_060, "command-line": "apt-get dist-upgrade", packages },
    { "start-time": 1_799_800_000, "end-time": 1_799_800_060, error: "dpkg returned an error code (1)", packages },
  ];
  await command(`answer 0 /apt/history ${JSON.stringify(history)}`);
  await command(`answer 0 /apt/transaction-changelogs ${JSON.stringify(CHANGES)}`);
  await command(`answer 0 /apt/termlog "Setting up bash ${HTML}\\r\\n"`);
  await updates(page).getByRole("button", { name: "History" }).click();
  const runs = page.getByRole("dialog").getByRole("listitem").filter({ has: page.locator("summary") });
  await expect(runs).toHaveCount(3);
  await expect(runs.nth(0)).toContainText("interrupted");
  await expect(runs.nth(0)).not.toContainText("done");
  await expect(runs.nth(1)).toContainText("done");
  await expect(runs.nth(2)).toContainText("failed");
  await runs.nth(2).locator("summary").first().click();
  await expect(runs.nth(2)).toContainText("dpkg returned an error code");
  await runs.nth(1).locator("summary").first().click();
  await expect(runs.nth(1).getByText("5.2.37-1 → 5.2.37-2")).toBeVisible();
  await runs.nth(1).getByRole("button", { name: "Changes" }).click();
  await expect(runs.nth(1)).toContainText(`* ${HTML}`);
  await runs.nth(1).getByRole("button", { name: "Output" }).click();
  await expect(runs.nth(1)).toContainText(`Setting up bash ${HTML}`);
  await expect(page.locator("dialog img")).toHaveCount(0);
  await page.setViewportSize({ width: 360, height: 740 });
  expect(await overflow(page)).toBe(0);
  if (process.env.SHOTS) await page.screenshot({ path: `${process.env.SHOTS}/history.png` });
});

test("an older node says what is missing, and one that is off has no buttons", async ({ page }) => {
  await ready(page, "9.2.4");
  const node = updates(page);
  await expect(node.getByText("9.2.31")).toBeVisible();
  await expect(node.getByRole("button", { name: "History" })).toHaveCount(0);
  await expect(node.getByRole("button", { name: "Check for updates" })).toBeVisible();
  await command("stop 0");
  await expect(node.getByText(/^off, values of/)).toBeVisible();
  await expect(node.getByText("pve-manager")).toBeVisible();
  await expect(node.getByRole("button")).toHaveCount(0);
});

test("a node that shows its updates only to root is not up to date", async ({ page }) => {
  await setUp(page);
  await command("version 0 9.1.2");
  await command("refuse 0 /apt/update");
  await add(page, 0, "node-a");
  await layout(page, [{ kind: "updates" }, { kind: "server", node: 1 }]);
  await expect(card(page, "node-a").getByText("updates unknown")).toBeVisible();
  await page.getByRole("link", { name: "Dashboard" }).click();
  await expect(widget(page, "Updates").getByText("updates unknown")).toBeVisible();
  await page.getByRole("link", { name: "Updates", exact: true }).click();
  await expect(updates(page).getByText("only to root")).toBeVisible();
  await expect(updates(page).getByText("no updates")).toHaveCount(0);
});

test("the dashboard says that a node is updating", async ({ page }) => {
  await ready(page);
  await install(page);
  await page.getByRole("link", { name: "Updates", exact: true }).click();
  await layout(page, [{ kind: "updates" }, { kind: "server", node: 1 }]);
  await page.getByRole("link", { name: "Dashboard" }).click();
  await expect(widget(page, "Updates").getByText("installing updates")).toBeVisible();
  await expect(widget(page, "node-a").getByText("installing updates")).toBeVisible();
  await page.getByRole("link", { name: "Nodes", exact: true }).click();
  await expect(card(page, "node-a").getByText("installing updates")).toBeVisible();
});

test("the keyboard is enough", async ({ page }) => {
  await ready(page);
  await command(`answer 0 /apt/update ${JSON.stringify(LIST)}`);
  const check = updates(page).getByRole("button", { name: "Check for updates" });
  await check.focus();
  await page.keyboard.press("Enter");
  await page.keyboard.type(ROOT);
  await page.keyboard.press("Enter");
  await expect(updates(page).getByText("libexample1")).toBeVisible();
  await expect(check).toBeFocused();
  await page.keyboard.press("Tab");
  await expect(updates(page).getByRole("button", { name: "Install…" })).toBeFocused();
  await page.keyboard.press("Enter");
  await page.keyboard.type(ROOT);
  await page.keyboard.press("Enter");
  await expect(state(page)).toHaveText("Connected");
  await expect(rows(page)).toContainText("Starting system upgrade");
  await page.keyboard.type("y");
});
