import { expect, type Page, test } from "@playwright/test";

import { add, command, overflow, setUp, tab, useServer } from "./support.ts";

useServer();

const PATH = "/lxc/102/config";
const config = (changes: object = {}) => ({
  hostname: "guest-102", cores: 2, memory: 512, swap: 512, description: "<b>note</b>\nsecond", tags: "web",
  rootfs: "local-lvm:vm-102-disk-0,size=8G", digest: "a".repeat(40), ...changes,
});

async function open(page: Page): Promise<void> {
  await setUp(page);
  await command(`answer 0 ${PATH} ${JSON.stringify(config())}`);
  await command("answer 0 /lxc/102/pending []");
  await add(page, 0, "node-a");
  await page.getByRole("link", { name: /^VMs and containers/ }).first().click();
  await page.getByRole("link", { name: "guest-102" }).click();
  await tab(page, "Configuration");
}

const card = (page: Page) => page.getByRole("region", { name: "Configuration" });

test("the RAM changes after a restart", async ({ page }) => {
  await open(page);
  await expect(card(page).getByLabel("Notes")).toHaveValue("<b>note</b>\nsecond");
  await expect(card(page)).toContainText("local-lvm:vm-102-disk-0,size=8G");
  await card(page).getByLabel("RAM in MiB").fill("1024");
  await command(`accept_put 0 ${PATH} null`);
  await command(`answer 0 ${PATH} ${JSON.stringify(config({ memory: 1024, digest: "b".repeat(40) }))}`);
  // The page showed the old one.
  await card(page).getByRole("button", { name: "Save" }).click();
  await expect(card(page).getByRole("alert")).toContainText("was changed elsewhere");
  await expect(card(page).getByLabel("RAM in MiB")).toHaveValue("1024");
  await card(page).getByRole("button", { name: "Load it again" }).click();
  await expect(card(page).getByRole("alert")).toBeHidden();
  await card(page).getByLabel("Cores").fill("");
  await command('answer 0 /lxc/102/pending [{"key":"cores","value":2,"delete":1}]');
  await card(page).getByRole("button", { name: "Save" }).click();
  await expect(card(page).getByText("after a restart")).toBeVisible();
  await page.setViewportSize({ width: 360, height: 800 });
  expect(await overflow(page)).toBeLessThanOrEqual(0);
  if (process.env.SHOTS) {
    await page.setViewportSize({ width: 1280, height: 800 });
    await card(page).screenshot({ path: `${process.env.SHOTS}/config.png` });
  }
});

test("Proxmox says why it refuses, and the text stays", async ({ page }) => {
  await open(page);
  await card(page).getByLabel("RAM in MiB").fill("99999999");
  await command(`refuse_put 0 ${PATH} "too much <i>RAM</i>"`);
  await card(page).getByRole("button", { name: "Save" }).click();
  await expect(card(page).getByRole("alert")).toContainText("too much <i>RAM</i>");
  // News about the guest do not touch what someone types.
  await command('answer 0 /lxc [{"vmid":102,"name":"guest-102","status":"stopped"}]');
  await expect(page.getByText("stopped", { exact: true })).toBeVisible();
  await expect(card(page).getByLabel("RAM in MiB")).toHaveValue("99999999");
});

test("a field without its privilege is closed", async ({ page }) => {
  await open(page);
  await command('answer 0 //access/permissions {"/":{"Sys.Audit":1,"VM.Audit":1,"VM.Config.Memory":1}}');
  await expect(card(page).getByLabel("Cores")).toBeDisabled();
  await expect(card(page).getByLabel("RAM in MiB")).toBeEnabled();
  await expect(card(page)).toContainText("The token lacks VM.Config.Network");
});

test("a change that waits for a restart can be cancelled", async ({ page }) => {
  await open(page);
  await card(page).getByLabel("RAM in MiB").fill("1024");
  await command(`accept_put 0 ${PATH} null`);
  await command(`answer 0 ${PATH} ${JSON.stringify(config())}`);
  await command('answer 0 /lxc/102/pending [{"key":"memory","value":512,"pending":1024}]');
  await card(page).getByRole("button", { name: "Save" }).click();
  await expect(card(page).getByText("after a restart")).toBeVisible();
  const cancel = card(page).getByRole("button", { name: "Cancel the change: RAM in MiB" });
  // It would lose what someone types.
  await card(page).getByLabel("Tags").fill("other");
  await expect(cancel).toBeDisabled();
  await card(page).getByLabel("Tags").fill("web");
  await expect(cancel).toBeEnabled();
  await page.setViewportSize({ width: 360, height: 800 });
  expect(await overflow(page)).toBeLessThanOrEqual(0);
  if (process.env.SHOTS) await card(page).screenshot({ path: `${process.env.SHOTS}/cancel.png` });
  await command("answer 0 /lxc/102/pending []");
  await cancel.click();
  await expect(card(page).getByText("after a restart")).toHaveCount(0);
  await expect(cancel).toHaveCount(0);
  await expect(card(page).getByRole("button", { name: "Save" })).toBeEnabled();
});
