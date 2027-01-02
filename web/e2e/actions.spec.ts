import { expect, type Page, test } from "@playwright/test";

import { add, card, choose, command, layout, overflow, setUp, tab, useServer, widget } from "./support.ts";

useServer();

const UPID = "UPID:node-a:0000000A:00000001:6B49D200:vzstart:102:user@pve!panel:";
const MAC = "02:00:00:00:00:01";

const list = async (status: string) => {
  await command('answer 0 /lxc/102/config {"hostname":"proxy","net0":"name=eth0,bridge=vmbr0,hwaddr=02:00:00:00:01:02,ip=192.0.2.20/24"}');
  await command(`answer 0 /lxc [{"vmid":102,"name":"proxy","status":"${status}","uptime":90,"cpus":2,"maxmem":536870912}]`);
};
const task = (status: object) => command(`answer 0 /tasks/${UPID}/status ${JSON.stringify(status)}`);
const accept = async () => {
  for (const action of ["start", "shutdown", "stop", "reboot"]) await command(`accept 0 /lxc/102/status/${action} ${UPID}`);
};
const row = (page: Page, name: string) => page.getByRole("listitem", { name, exact: true });

async function open(page: Page): Promise<void> {
  await page.getByRole("link", { name: /^VMs and containers/ }).first().click();
}

async function openGuest(page: Page): Promise<void> {
  await open(page);
  await page.getByRole("link", { name: "proxy" }).click();
  await expect(page.getByRole("heading", { name: "proxy", level: 1 })).toBeVisible();
}

test("a guest starts and stops from the list", async ({ page }) => {
  await setUp(page);
  await accept();
  await list("stopped");
  await task({ status: "running" });
  await add(page, 0, "node-a");
  await open(page);
  const item = row(page, "proxy");
  await choose(page, item, "Start");
  await expect(item.getByText("Starting")).toBeVisible();
  const more = item.getByRole("button", { name: "Actions of proxy" });
  await more.click();
  await expect(page.getByRole("menuitem")).toHaveText(["Details"]);
  await page.keyboard.press("Escape");
  await list("running");
  await task({ status: "stopped", exitstatus: "OK" });
  await expect(item.getByText("running")).toBeVisible();
  await choose(page, item, "Shut down");
  const dialog = page.getByRole("dialog");
  await expect(dialog).toContainText("Shut down proxy?");
  await page.keyboard.press("Escape");
  await expect(dialog).toBeHidden();
  await expect(item.getByText("running")).toBeVisible();
  // The keyboard is where it was.
  await expect(more).toBeFocused();
  await page.keyboard.press("Enter");
  await page.keyboard.press("ArrowDown");
  await expect(page.getByRole("menuitem", { name: "Shut down" })).toBeFocused();
  await page.keyboard.press("Enter");
  await task({ status: "running" });
  await dialog.getByRole("button", { name: "Shut down" }).click();
  await expect(item.getByText("Shutting down")).toBeVisible();
  await list("stopped");
  await task({ status: "stopped", exitstatus: "OK" });
  await expect(item.getByText("stopped by you")).toBeVisible();
});

test("a guest that serves the network has a warning", async ({ page }) => {
  await setUp(page);
  await list("running");
  await add(page, 0, "node-a");
  await openGuest(page);
  await tab(page, "Options");
  // The answer to the first choice is slow, and the second must not undo it.
  await page.route("**/api/nodes/*/guests/102", async (route) => {
    if (route.request().method() === "PUT") await new Promise((done) => setTimeout(done, 300));
    await route.continue();
  });
  await page.getByLabel("DNS").check();
  const both = page.waitForResponse((response) => response.request().postData()?.includes('"chosen":{"dns":true,"dhcp":true}') ?? false);
  await page.getByLabel("DHCP").check();
  await both;
  const one = page.waitForResponse((response) => response.request().postData()?.includes('"dhcp":false') ?? false);
  await page.getByLabel("DHCP").uncheck();
  await one;
  await page.getByRole("button", { name: "Reboot" }).click();
  await expect(page.getByRole("dialog")).toContainText("It provides DNS to the network");
  await page.keyboard.press("Escape");
  await page.reload();
  await expect(page.getByLabel("DNS")).toBeChecked();
  // So does its server.
  await page.getByRole("link", { name: "Nodes", exact: true }).click();
  await card(page, "node-a").getByRole("button", { name: "Shut down" }).click();
  await expect(page.getByRole("dialog")).toContainText("It provides DNS to the network");
});

test("a node that is off is turned on after a yes", async ({ page }) => {
  await setUp(page);
  await accept();
  await list("stopped");
  await task({ status: "running" });
  await add(page, 0, "node-a", { mac: MAC });
  await openGuest(page);
  await command("stop 0");
  await expect(page.getByText("was stopped")).toBeVisible();
  await page.getByRole("button", { name: "Start", exact: true }).click();
  await expect(page.getByRole("dialog")).toContainText("node-a is off. Turn it on and start proxy?");
  await page.getByRole("button", { name: "Turn on node-a and start" }).click();
  await expect(page.getByText("Turning on node-a")).toBeVisible();
  await command("resume 0");
  await expect(page.getByText("Starting")).toBeVisible();
  await list("running");
  await task({ status: "stopped", exitstatus: "OK" });
  await expect(page.getByRole("main").getByText("running", { exact: true }).first()).toBeVisible();
});

test("a setting decides about the node that is off", async ({ page }) => {
  await setUp(page);
  await list("stopped");
  await add(page, 0, "node-a", { mac: MAC });
  await openGuest(page);
  await command("stop 0");
  await expect(page.getByText("was stopped")).toBeVisible();
  const settings = page.getByRole("link", { name: "Settings" });
  await settings.click();
  await expect(page.getByLabel(/^Ask me/)).toBeChecked();
  await page.getByLabel(/^Do nothing/).check();
  await expect(page.getByText("Saved.")).toBeVisible();
  await open(page);
  await row(page, "proxy").getByRole("button", { name: "Actions of proxy" }).click();
  const start = page.getByRole("menuitem", { name: /^Start/ });
  await expect(start).toHaveAttribute("aria-disabled", "true");
  await expect(start).toContainText("node-a cannot be reached. Turn it on first.");
  await page.keyboard.press("Escape");
  await settings.click();
  await page.getByLabel(/^Turn on the node too/).check();
  await expect(page.getByText("Saved.")).toBeVisible();
  await open(page);
  await choose(page, row(page, "proxy"), "Turn on node-a and start");
  await expect(row(page, "proxy")).toContainText("Turning on node-a");
});

test("a node without a MAC address cannot be turned on", async ({ page }) => {
  await setUp(page);
  await list("stopped");
  await add(page, 0, "node-a");
  await openGuest(page);
  await command("stop 0");
  await expect(page.getByText("Rookery needs its MAC address")).toBeVisible();
  await expect(page.getByRole("button", { name: "Start", exact: true })).toBeDisabled();
});

test("a failure stays until it is put away", async ({ page }) => {
  page.on("dialog", () => expect(true, "script ran").toBe(false));
  await setUp(page);
  await accept();
  await list("stopped");
  await task({ status: "stopped", exitstatus: "no space <img src=x onerror=alert(1)>" });
  await command(`answer 0 /tasks/${UPID}/log [{"n":1,"t":"first line"},{"n":2,"t":"second line"}]`);
  await add(page, 0, "node-a");
  await openGuest(page);
  await page.getByRole("button", { name: "Start", exact: true }).click();
  await expect(page.getByText("Start: failed. no space <img")).toBeVisible();
  await page.reload();
  await expect(page.getByText("Start: failed. no space <img")).toBeVisible();
  await page.getByRole("button", { name: "Show the full text" }).click();
  await expect(page.getByRole("dialog")).toContainText("second line");
  await page.getByRole("button", { name: "Close" }).click();
  await page.getByRole("button", { name: "Dismiss" }).click();
  await expect(page.getByText("Start: failed")).toHaveCount(0);
});

test("a guest that should be on is an alarm, unless you stopped it", async ({ page }) => {
  await setUp(page);
  await accept();
  await list("running");
  await task({ status: "running" });
  await add(page, 0, "node-a");
  await openGuest(page);
  await tab(page, "Options");
  await page.getByLabel("It is an alarm").check();
  await expect(page.getByLabel("It is an alarm")).toBeChecked();
  await list("stopped");
  await expect(page.getByText("stopped, should be on")).toBeVisible();
  await list("running");
  await expect(page.getByRole("button", { name: "Shut down" })).toBeVisible();
  await choose(page, page, "Force stop");
  await expect(page.getByRole("dialog")).toContainText("Data that is not saved is lost");
  await page.getByRole("dialog").getByRole("button", { name: "Force stop" }).click();
  await expect(page.getByText("Stopping")).toBeVisible();
  await list("stopped");
  await task({ status: "stopped", exitstatus: "OK" });
  await expect(page.getByText("stopped by you")).toBeVisible();
});

test("a shutdown that waits can be forced", async ({ page }) => {
  await setUp(page);
  await accept();
  await list("running");
  await task({ status: "running" });
  await add(page, 0, "node-a");
  await openGuest(page);
  await page.getByRole("button", { name: "Shut down" }).click();
  await page.getByRole("dialog").getByRole("button", { name: "Shut down" }).click();
  await expect(page.getByText("Shutting down")).toBeVisible();
  await page.getByRole("button", { name: "Force stop" }).click();
  await page.getByRole("dialog").getByRole("button", { name: "Force stop" }).click();
  await expect(page.getByText("Stopping")).toBeVisible();
});

test("an old token disables the buttons and says why", async ({ page }) => {
  await setUp(page);
  await list("running");
  await add(page, 0, "node-a");
  await command('answer 0 //access/permissions {"/":{"Sys.Audit":1,"Sys.PowerMgmt":1,"Sys.Syslog":1,"VM.Audit":1,"Datastore.Audit":1}}');
  await command(`answer 0 /lxc/102/snapshot [{"name":"old","snaptime":1799990000}]`);
  await page.getByRole("link", { name: /^VMs and containers/ }).first().click();
  await expect(row(page, "proxy").getByRole("link", { name: "Console" })).toHaveAttribute("aria-disabled", "true");
  await row(page, "proxy").getByRole("button", { name: "Actions of proxy" }).click();
  await expect(page.getByRole("menuitem", { name: /^Shut down/ })).toContainText("The token lacks VM.PowerMgmt");
  await expect(page.getByRole("menuitem", { name: /^Console/ })).toContainText("The token lacks VM.Console");
  await page.keyboard.press("Escape");
  await page.getByRole("link", { name: "proxy" }).click();
  await tab(page, "Snapshots");
  await expect(page.getByRole("button", { name: "Roll back" })).toBeDisabled();
  await expect(page.getByRole("button", { name: "Shut down" })).toBeDisabled();
  await expect(page.getByText('--privs "VM.PowerMgmt VM.Console"')).toBeVisible();
});

test("a guest that is gone says so", async ({ page }) => {
  await setUp(page);
  await list("running");
  await add(page, 0, "node-a");
  await openGuest(page);
  await command("answer 0 /lxc []");
  await expect(page.getByText("does not exist any more")).toBeVisible();
  await page.getByRole("link", { name: "VMs and containers" }).last().click();
  await expect(row(page, "guest-101")).toBeVisible();
});

test("the guest page fits a phone", async ({ page }) => {
  await page.setViewportSize({ width: 360, height: 900 });
  await setUp(page);
  await list("running");
  await add(page, 0, "node-a");
  await openGuest(page);
  await expect(page.getByText("192.0.2.20", { exact: true })).toBeVisible();
  expect(await overflow(page)).toBeLessThanOrEqual(0);
  if (process.env.SHOTS) {
    await page.screenshot({ path: `${process.env.SHOTS}/guest-phone.png`, fullPage: true });
    await page.setViewportSize({ width: 1280, height: 800 });
    await page.screenshot({ path: `${process.env.SHOTS}/guest.png` });
    await open(page);
    await page.screenshot({ path: `${process.env.SHOTS}/guests.png` });
    await page.getByRole("link", { name: "Settings" }).click();
    await page.screenshot({ path: `${process.env.SHOTS}/settings.png` });
    await layout(page, [{ kind: "guests", w: 5 }]);
    await page.getByRole("link", { name: "Dashboard" }).click();
    await expect(widget(page, "VMs and containers")).toBeVisible();
    await page.screenshot({ path: `${process.env.SHOTS}/dash.png`, fullPage: true });
  }
});

test("snapshots are made, used and deleted", async ({ page }) => {
  await setUp(page);
  const LIST = "/lxc/102/snapshot";
  const kept = { name: "before-update", description: "<b>good</b>", snaptime: 1799990000 };
  await list("running");
  await command(`answer 0 ${LIST} []`);
  await command(`accept 0 ${LIST} ${UPID}`);
  await command(`accept 0 ${LIST}/before-update/rollback ${UPID}`);
  await command(`accept_delete 0 ${LIST}/before-update ${UPID}`);
  await task({ status: "running" });
  await add(page, 0, "node-a");
  await openGuest(page);
  await tab(page, "Snapshots");
  const card = page.getByRole("region", { name: "Snapshots" });
  const dialog = page.getByRole("dialog");
  await expect(card).toContainText("There are no snapshots");
  await card.getByRole("button", { name: "New snapshot" }).click();
  await expect(dialog.getByLabel("Name")).toHaveValue(/^before-\d{8}-\d{4}$/);
  await expect(dialog.getByLabel("Keep the RAM")).toHaveCount(0);
  await dialog.getByLabel("Name").fill("1");
  await dialog.getByRole("button", { name: "Create" }).click();
  await expect(dialog).toContainText("must start with a letter");
  await dialog.getByLabel("Name").fill("before-update");
  await dialog.getByRole("button", { name: "Create" }).click();
  await expect(page.getByText("Creating snapshot before-update")).toBeVisible();
  await expect(card.getByRole("button", { name: "New snapshot" })).toBeDisabled();
  await command(`answer 0 ${LIST} ${JSON.stringify([kept])}`);
  await task({ status: "stopped", exitstatus: "OK" });
  // The text is a text.
  await expect(card).toContainText("<b>good</b>");
  await card.getByRole("button", { name: "Roll back" }).click();
  await expect(dialog).toContainText("Everything written after that is lost");
  await expect(dialog).toContainText("It is stopped at once");
  if (process.env.SHOTS) await page.screenshot({ path: `${process.env.SHOTS}/snapshots.png` });
  await task({ status: "running" });
  await dialog.getByRole("button", { name: "Roll back" }).click();
  await expect(page.getByText("Going back to before-update")).toBeVisible();
  await task({ status: "stopped", exitstatus: "OK" });
  await card.getByRole("button", { name: "Delete" }).click();
  await command(`answer 0 ${LIST} []`);
  await dialog.getByRole("button", { name: "Delete" }).click();
  await expect(card).toContainText("There are no snapshots");
});

test("a storage without snapshots says so", async ({ page }) => {
  await setUp(page);
  await list("running");
  await command('answer 0 /lxc/102/feature {"hasFeature":0}');
  await command("answer 0 /lxc/102/snapshot []");
  await add(page, 0, "node-a");
  await openGuest(page);
  await tab(page, "Snapshots");
  const card = page.getByRole("region", { name: "Snapshots" });
  await expect(card).toContainText("does not support snapshots");
  await expect(card.getByRole("button", { name: "New snapshot" })).toHaveCount(0);
});

const VM_UPID = "UPID:node-a:0000000A:00000001:6B49D200:qmsuspend:101:user@pve!panel:";
const vm = (status: string, qmpstatus: string, lock = "") =>
  command(`answer 0 /qemu?full=1 ${JSON.stringify([{ vmid: 101, name: "files", status, qmpstatus, lock, uptime: 90, cpus: 2, maxmem: 536870912 }])}`);

test("a VM is paused, resumed and hibernated", async ({ page }) => {
  await setUp(page);
  for (const action of ["suspend", "resume", "reset", "start"]) await command(`accept 0 /qemu/101/status/${action} ${VM_UPID}`);
  await command(`answer 0 /tasks/${VM_UPID}/status {"status":"stopped","exitstatus":"OK"}`);
  await vm("running", "running");
  await add(page, 0, "node-a");
  await open(page);
  // A container has none of them.
  await row(page, "guest-102").getByRole("button", { name: "Actions of guest-102" }).click();
  await expect(page.getByRole("menuitem")).toHaveText(["Console", "Shut down", "Reboot", "Force stop", "Details"]);
  await page.keyboard.press("Escape");
  const item = row(page, "files");
  await item.getByRole("button", { name: "Actions of files" }).click();
  await expect(page.getByRole("menuitem")).toHaveText(["Console", "Shut down", "Reboot", "Pause", "Hibernate", "Reset", "Force stop", "Details"]);
  await page.keyboard.press("Escape");
  await page.getByRole("link", { name: "files" }).click();
  await tab(page, "Options");
  await page.getByLabel("DNS").check();
  const dialog = page.getByRole("dialog");
  await choose(page, page, "Pause");
  await expect(dialog).toContainText("answers nobody until you resume it");
  await expect(dialog).toContainText("It provides DNS to the network");
  await dialog.getByRole("button", { name: "Pause" }).click();
  await expect(dialog).toBeHidden();
  await vm("running", "paused");
  const main = page.getByRole("main");
  await expect(main.getByText("paused", { exact: true })).toBeVisible();
  const resume = page.getByRole("button", { name: "Resume", exact: true });
  await expect(resume).toHaveClass(/primary/);
  await expect(page.getByRole("button", { name: "Shut down" })).toHaveCount(0);
  const asked = page.waitForResponse(/\/resume$/);
  await resume.click();
  expect((await asked).status()).toBe(202);
  await vm("running", "running");
  await expect(page.getByRole("button", { name: "Shut down" })).toBeVisible();
  await choose(page, page, "Hibernate");
  await expect(dialog).toContainText("as much free space as its RAM");
  await expect(dialog).toContainText("It provides DNS to the network");
  await dialog.getByRole("button", { name: "Hibernate" }).click();
  await expect(dialog).toBeHidden();
  await vm("stopped", "stopped", "suspended");
  await expect(main.getByText("hibernated", { exact: true })).toBeVisible();
  await expect(page.getByRole("button", { name: "Start", exact: true })).toBeVisible();
});

test("a VM is reset after a yes", async ({ page }) => {
  await setUp(page);
  await vm("running", "running");
  await add(page, 0, "node-a", { hostsPanel: true });
  await open(page);
  await command("accept 0 /qemu/101/status/reset not-a-task");
  await choose(page, row(page, "files"), "Reset");
  const dialog = page.getByRole("dialog");
  await expect(dialog).toContainText("Data that is not saved is lost");
  await expect(dialog).toContainText("If Rookery runs in it");
  await dialog.getByRole("button", { name: "Reset" }).click();
  await expect(dialog).toBeHidden();
  await expect(row(page, "files").locator(".outcome, .busy").first()).toBeVisible();
});

test("hibernate says what the token lacks", async ({ page }) => {
  await setUp(page);
  await vm("running", "running");
  await add(page, 0, "node-a");
  await open(page);
  await command('answer 0 //access/permissions {"/":{"Sys.Audit":1,"VM.Audit":1,"VM.PowerMgmt":1,"VM.Console":1}}');
  const hibernate = page.getByRole("menuitem", { name: /^Hibernate/ });
  // The menu is as it was when it opened.
  await expect(async () => {
    await row(page, "files").getByRole("button", { name: "Actions of files" }).click();
    const text = await hibernate.textContent();
    if (!text!.includes("lacks")) await page.keyboard.press("Escape");
    expect(text).toContain("The token lacks VM.Config.Disk, Datastore.AllocateSpace.");
  }).toPass({ timeout: 15_000 });
  await expect(hibernate).toBeDisabled();
  await expect(page.getByRole("menuitem", { name: "Pause", exact: true })).toBeEnabled();
});
