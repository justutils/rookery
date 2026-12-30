import { expect, type Page, test } from "@playwright/test";

import { add, command, overflow, setUp, tab, useServer } from "./support.ts";

useServer();

const UPID = "UPID:node-a:0000000A:00000001:6B49D200:vzcreate:105:root@pam:";
const PATH = "/lxc/102/config";
const config = (changes: object = {}) => ({
  hostname: "guest-102", unprivileged: 1, features: "nesting=1", digest: "a".repeat(40),
  rootfs: "local-lvm:vm-102-disk-0,size=8G", ...changes,
});
const answer = (changes: object = {}) => command(`answer 0 ${PATH} ${JSON.stringify(config(changes))}`);
const dialog = (page: Page) => page.getByRole("dialog");
const password = (page: Page) => dialog(page).getByLabel("Password of root@pam on node-a");
const code = (page: Page) => dialog(page).getByLabel("One-time code");

async function newContainer(page: Page): Promise<void> {
  await setUp(page);
  await add(page, 0, "node-a");
  await command(`accept 0 /lxc ${UPID}`);
  await command(`answer 0 /tasks/${UPID}/status {"status":"running"}`);
  await page.getByRole("link", { name: /^VMs and containers/ }).first().click();
  await page.getByRole("link", { name: "New" }).click();
  await page.getByLabel("ID", { exact: true }).fill("105");
  await page.getByLabel("Name").fill("web");
  await page.getByLabel("Password of root", { exact: true }).fill("12345");
  await page.getByLabel("Repeat the password").fill("12345");
  await page.getByText("Advanced").click();
  await page.getByLabel(/^Privileged/).check();
  await page.getByLabel("Devices of the node").fill("/dev/ttyUSB0\n");
}

test("a privileged container asks for the password and the code", async ({ page }) => {
  await newContainer(page);
  await command('root 0 secret-root {"totp":true} 314159');
  await page.getByRole("button", { name: "Create" }).click();
  await expect(dialog(page)).toContainText("Device /dev/ttyUSB0");
  await expect(code(page)).toBeHidden();
  await password(page).fill("wrong");
  await dialog(page).getByRole("button", { name: "Create" }).click();
  await expect(dialog(page).getByRole("alert")).toContainText("The password of root@pam is wrong.");
  await password(page).fill("secret-root");
  await dialog(page).getByRole("button", { name: "Create" }).click();
  await expect(code(page)).toBeFocused();
  await expect(password(page)).toHaveValue("secret-root");
  await expect(dialog(page).getByRole("alert")).toBeHidden();
  if (process.env.SHOTS) await page.screenshot({ path: `${process.env.SHOTS}/root.png` });
  await code(page).fill("000000");
  await dialog(page).getByRole("button", { name: "Create" }).click();
  await expect(dialog(page).getByRole("alert")).toContainText("The code is wrong or already used.");
  await dialog(page).getByRole("button", { name: "Cancel" }).click();
  // It opens again with nothing in it.
  await page.getByRole("button", { name: "Create" }).click();
  await expect(password(page)).toHaveValue("");
  await expect(code(page)).toBeHidden();
  await password(page).fill("secret-root");
  await dialog(page).getByRole("button", { name: "Create" }).click();
  await code(page).fill("314159");
  await dialog(page).getByRole("button", { name: "Create" }).click();
  await expect(page).toHaveURL(/guests\/1\/105/);
  await expect(page.getByText("Creating").first()).toBeVisible();
});

test("devices of a container change after a restart", async ({ page }) => {
  await setUp(page);
  await answer();
  await command("answer 0 /lxc/102/pending []");
  await add(page, 0, "node-a");
  await command("root 0 secret-root");
  await page.getByRole("link", { name: /^VMs and containers/ }).first().click();
  await page.getByRole("link", { name: "guest-102" }).click();
  await tab(page, "Configuration");
  const card = page.getByRole("region", { name: "Configuration" });
  await expect(card).toContainText("Unprivileged");
  await card.locator('[data-focus="devices"]').click();
  await dialog(page).getByLabel("Devices of the node").fill("/dev/net/tun");
  await password(page).fill("secret-root");
  await page.setViewportSize({ width: 360, height: 800 });
  expect(await overflow(page)).toBeLessThanOrEqual(0);
  await command(`accept_put 0 ${PATH} null`);
  await command('answer 0 /lxc/102/pending [{"key":"dev0","pending":"/dev/net/tun"}]');
  await dialog(page).getByRole("button", { name: "Save" }).click();
  await expect(dialog(page)).toBeHidden();
  await answer({ dev0: "/dev/net/tun" });
  await expect(card.getByText("after a restart")).toBeVisible();
});

test("too many wrong codes need a login on Proxmox first", async ({ page }) => {
  await newContainer(page);
  await command('root 0 secret-root {"totp":true} 314159');
  // The waits between the attempts are too long for a test: the server's own tests cover them.
  await page.route("**/api/nodes/*/guests", async (route) => {
    const { proof } = route.request().postDataJSON();
    if (!proof || proof.codes_work) return route.continue();
    const error = proof.code === null ? { code: "root_code_needed", message: "" } : { code: "root_codes_stopped", message: "" };
    return route.fulfill({ status: 409, json: { error } });
  });
  await page.getByRole("button", { name: "Create" }).click();
  const send = dialog(page).getByRole("button", { name: "Create" });
  await password(page).fill("secret-root");
  await send.click();
  const box = dialog(page).getByLabel("I have just logged in to Proxmox with a code");
  await expect(box).toBeHidden();
  await code(page).fill("314159");
  await send.click();
  await expect(dialog(page).getByRole("alert")).toContainText("Five wrong codes");
  await box.check();
  await code(page).fill("314159");
  await send.click();
  await expect(page).toHaveURL(/guests\/1\/105/);
});

test("a wrong field is said before the password", async ({ page }) => {
  await newContainer(page);
  await page.getByLabel("ID", { exact: true }).fill("102");
  await page.getByRole("button", { name: "Create" }).click();
  await expect(page.getByRole("alert")).toContainText("Another guest of this node has this ID.");
  await expect(page.getByLabel("ID", { exact: true })).toBeFocused();
  await expect(dialog(page)).toBeHidden();
  await page.getByLabel("ID", { exact: true }).fill("105");
  await page.getByLabel("IPv6 address", { exact: true }).selectOption({ label: "Fixed" });
  await page.getByLabel("IPv6: address").fill("x");
  await page.getByRole("button", { name: "Create" }).click();
  await expect(page.getByLabel("IPv6: address")).toBeFocused();
  await expect(page.getByRole("alert")).toContainText("2001:db8::21/64");
});
