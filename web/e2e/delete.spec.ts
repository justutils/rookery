import { expect, type Page, test } from "@playwright/test";

import { add, command, setUp, tab, useServer } from "./support.ts";

useServer();

const UPID = "UPID:node-a:0000000A:00000001:6B49D200:vzdestroy:102:user@pve!panel:";
const list = (status: string) => command(`answer 0 /lxc [{"vmid":102,"name":"guest-102","status":"${status}"}]`);

async function open(page: Page, status: string): Promise<void> {
  await setUp(page);
  await list(status);
  await command(`answer 0 /lxc/102/config ${JSON.stringify({ hostname: "guest-102", rootfs: "local-lvm:vm-102-disk-0,size=8G", digest: "a" })}`);
  await command('answer 0 /lxc/102/snapshot [{"name":"before","snaptime":1800000000},{"name":"current"}]');
  await command(`accept_delete 0 /lxc/102 ${UPID}`);
  await command(`answer 0 /tasks/${UPID}/status {"status":"running"}`);
  await add(page, 0, "node-a");
  await page.getByRole("link", { name: /^VMs and containers/ }).first().click();
  await page.getByRole("link", { name: "guest-102" }).click();
  await tab(page, "Options");
}

const button = (page: Page) => page.getByRole("button", { name: "Delete it" });

test("a guest that runs cannot be deleted", async ({ page }) => {
  await open(page, "running");
  await expect(button(page)).toBeDisabled();
  await expect(page.getByRole("region", { name: "Delete" })).toContainText("Turn it off first");
  await list("stopped");
  await expect(button(page)).toBeEnabled();
});

test("a guest is deleted after its name is typed", async ({ page }) => {
  await open(page, "stopped");
  await button(page).click();
  const dialog = page.getByRole("dialog");
  await expect(dialog).toContainText("vm-102-disk-0");
  await expect(dialog).toContainText("before");
  const submit = dialog.getByRole("button", { name: "Delete" });
  await expect(submit).toBeDisabled();
  await dialog.getByLabel("Type its name, guest-102").fill("guest-10");
  await expect(submit).toBeDisabled();
  await dialog.getByLabel("Type its name, guest-102").fill("guest-102");
  if (process.env.SHOTS) await page.screenshot({ path: `${process.env.SHOTS}/delete.png` });
  await submit.click();
  await expect(dialog).toBeHidden();
  await expect(page.getByText("Deleting", { exact: true })).toBeVisible();
  await expect(button(page)).toBeDisabled();
  await command("answer 0 /lxc []");
  await command(`answer 0 /tasks/${UPID}/status {"status":"stopped","exitstatus":"OK"}`);
  await expect(page.getByText("guest-102 was deleted.")).toBeVisible();
  await expect(page.getByRole("heading", { name: "VMs and containers" })).toBeVisible();
  await expect(page.getByRole("link", { name: "guest-102" })).toBeHidden();
});

test("an old deletion does not speak for a new guest", async ({ page }) => {
  await open(page, "stopped");
  await button(page).click();
  await page.getByRole("dialog").getByLabel("Type its name, guest-102").fill("guest-102");
  await page.getByRole("dialog").getByRole("button", { name: "Delete" }).click();
  await expect(page.getByText("Deleting", { exact: true })).toBeVisible();
  await command("answer 0 /lxc []");
  await command(`answer 0 /tasks/${UPID}/status {"status":"stopped","exitstatus":"OK"}`);
  await expect(page.getByText("guest-102 was deleted.")).toBeVisible();
  await list("stopped");
  await page.getByRole("link", { name: "guest-102" }).click();
  await tab(page, "Options");
  await expect(button(page)).toBeEnabled();
  await command("answer 0 /lxc []");
  await expect(page.getByText("does not exist any more")).toBeVisible();
  await expect(page.getByText("guest-102 was deleted.")).toBeHidden();
});
