import { expect, type Page, test } from "@playwright/test";

import { add, command, overflow, setUp, tab, useServer } from "./support.ts";

useServer();

const PATH = "/lxc/102/config";
const CARD = "name=eth0,bridge=vmbr0,firewall=1,hwaddr=02:00:00:00:01:02,ip=192.0.2.20/24,gw=192.0.2.1,mtu=1400,type=veth";
const config = (changes: object = {}) => ({
  hostname: "guest-102", cores: 2, memory: 512, swap: 512, digest: "a".repeat(40),
  rootfs: "local-lvm:vm-102-disk-0,size=8G", net0: CARD, ...changes,
});
const answer = (changes: object = {}) => command(`answer 0 ${PATH} ${JSON.stringify(config(changes))}`);

async function open(page: Page): Promise<void> {
  await setUp(page);
  await answer();
  await command("answer 0 /lxc/102/pending []");
  await add(page, 0, "node-a");
  await page.getByRole("link", { name: /^VMs and containers/ }).first().click();
  await page.getByRole("link", { name: "guest-102" }).click();
  await tab(page, "Configuration");
}

const card = (page: Page) => page.getByRole("region", { name: "Configuration" });
const dialog = (page: Page) => page.getByRole("dialog");
const UPID = "UPID:node-a:0000000A:00000001:6B49D200:resize:102:user@pve!panel:";

test("a disk grows while someone types", async ({ page }) => {
  await open(page);
  await card(page).getByLabel("Notes").fill("half a note");
  await card(page).getByRole("button", { name: "Grow rootfs" }).click();
  await expect(dialog(page)).toContainText("It has 8 GiB now.");
  await dialog(page).getByLabel("GiB to add to the disk").fill("4");
  await command(`accept_put 0 /lxc/102/resize ${UPID}`);
  await command(`answer 0 /tasks/${UPID}/status {"status":"running"}`);
  await dialog(page).getByRole("button", { name: "Grow" }).click();
  await expect(dialog(page)).toBeHidden();
  await expect(page.getByText("Growing rootfs", { exact: true })).toBeVisible();
  await expect(card(page).getByRole("button", { name: "Grow rootfs" })).toBeDisabled();
  await answer({ rootfs: "local-lvm:vm-102-disk-0,size=12G", digest: "b".repeat(40) });
  await command(`answer 0 /tasks/${UPID}/status {"status":"stopped","exitstatus":"OK"}`);
  await expect(card(page)).toContainText("rootfs 12 GiB");
  await expect(card(page).getByLabel("Notes")).toHaveValue("half a note");
});

test("a container gets a disk in a folder", async ({ page }) => {
  await open(page);
  await card(page).getByRole("button", { name: "Add a disk" }).click();
  await dialog(page).getByLabel("Disk in GiB").fill("5");
  await expect(dialog(page).getByLabel("Include it in the backups")).not.toBeChecked();
  await dialog(page).getByLabel("Folder in the container").fill("data");
  await dialog(page).getByRole("button", { name: "Add a disk" }).click();
  await expect(dialog(page).getByRole("alert")).toContainText("Enter a folder inside the container");
  if (process.env.SHOTS) await page.screenshot({ path: `${process.env.SHOTS}/disk-add.png` });
  await dialog(page).getByLabel("Folder in the container").fill("/data");
  await command(`accept_put 0 ${PATH} null`);
  await answer({ mp0: "local-lvm:vm-102-disk-1,mp=/data,size=5G", digest: "b".repeat(40) });
  // The page showed the old one, so this says it.
  await dialog(page).getByRole("button", { name: "Add a disk" }).click();
  await expect(dialog(page).getByRole("alert")).toContainText("was changed elsewhere");
  await answer();
  await dialog(page).getByRole("button", { name: "Add a disk" }).click();
  await expect(dialog(page)).toBeHidden();
  await answer({ mp0: "local-lvm:vm-102-disk-1,mp=/data,size=5G", digest: "b".repeat(40) });
  await expect(page.getByText(/^Adding a disk/).first()).toBeVisible();
});

test("a card changes its VLAN after a restart", async ({ page }) => {
  await open(page);
  await expect(card(page)).toContainText("192.0.2.20/24");
  await card(page).getByRole("button", { name: "Change net0" }).click();
  await expect(dialog(page).getByLabel("IPv4: address")).toHaveValue("192.0.2.20/24");
  await dialog(page).getByLabel("VLAN").fill("20");
  if (process.env.SHOTS) await page.screenshot({ path: `${process.env.SHOTS}/card.png` });
  await command(`accept_put 0 ${PATH} null`);
  await command('answer 0 /lxc/102/pending [{"key":"net0","value":"x","pending":"y"}]');
  await dialog(page).getByRole("button", { name: "Save" }).click();
  await expect(dialog(page)).toBeHidden();
  await expect(card(page).getByText("after a restart")).toBeVisible();
  await page.setViewportSize({ width: 360, height: 800 });
  expect(await overflow(page)).toBeLessThanOrEqual(0);
  if (process.env.SHOTS) {
    await page.setViewportSize({ width: 1280, height: 800 });
    await card(page).screenshot({ path: `${process.env.SHOTS}/hardware.png` });
  }
});

test("a missing privilege is named", async ({ page }) => {
  await open(page);
  await command('answer 0 //access/permissions {"/":{"VM.Audit":1,"Sys.Audit":1,"Datastore.Audit":1,"VM.Config.Disk":1}}');
  await expect(card(page).getByRole("button", { name: "Grow rootfs" })).toBeDisabled({ timeout: 10_000 });
  await expect(card(page).getByRole("button", { name: "Change net0" })).toBeDisabled();
  await expect(card(page)).toContainText("Datastore.AllocateSpace");
  await expect(card(page)).toContainText("SDN.Use");
});
