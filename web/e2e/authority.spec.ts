import { expect, type Page, test } from "@playwright/test";

import { add, command, overflow, setUp, useServer } from "./support.ts";

useServer();

// Made for this test. Nobody has its key.
const CERTIFICATE = `-----BEGIN CERTIFICATE-----
MIIBjjCCATWgAwIBAgIUVYvrwS+9qE5GilFJOYD4FmBcoQswCgYIKoZIzj0EAwIw
HDEaMBgGA1UEAwwRRXhhbXBsZSBhdXRob3JpdHkwIBcNMjYxMjI4MTMzNzIwWhgP
MjEyNjEyMDQxMzM3MjBaMBwxGjAYBgNVBAMMEUV4YW1wbGUgYXV0aG9yaXR5MFkw
EwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEHXBEvgNCJ0W2ISdX6tJbyA4KRU/xY9Nr
xkzJD4iV8Jw+9OLPHTFvvXyN+EJNowjNaR1m6pjuEs4eQfOcf3tdtKNTMFEwHQYD
VR0OBBYEFNkYF16gltqxyFNjBiDys424BJVjMB8GA1UdIwQYMBaAFNkYF16gltqx
yFNjBiDys424BJVjMA8GA1UdEwEB/wQFMAMBAf8wCgYIKoZIzj0EAwIDRwAwRAIg
Ph60gOlgA4z9tZ7Vtip19JsPUQGV/UAO9x1AUp4/cmICIGoL6oBF5Tu7VQrZEbas
Bvn3Ei4MLVmLZza+nGlBTozP
-----END CERTIFICATE-----
`;
const UPID = "UPID:node-a:0000000A:00000001:6B49D200:vzcreate:105:user@pve!panel:";
const settings = (page: Page) => page.getByRole("region", { name: "Certificate of your authority" });

async function save(page: Page): Promise<void> {
  await setUp(page);
  await page.goto(`${new URL(page.url()).origin}/#/settings`);
  await settings(page).getByLabel("Public certificate").fill(CERTIFICATE);
  await settings(page).getByRole("button", { name: "Save the certificate" }).click();
  await expect(settings(page)).toContainText("Example authority");
}

test("the certificate is saved, shown and removed", async ({ page }) => {
  await setUp(page);
  await page.goto(`${new URL(page.url()).origin}/#/settings`);
  await settings(page).getByLabel("Public certificate").fill(`${CERTIFICATE}-----BEGIN PRIVATE KEY-----`);
  await settings(page).getByRole("button", { name: "Save the certificate" }).click();
  await expect(settings(page).getByRole("alert")).toContainText("private key");
  await settings(page).getByLabel("Public certificate").fill(CERTIFICATE);
  await settings(page).getByRole("button", { name: "Save the certificate" }).click();
  await expect(settings(page)).toContainText("Example authority");
  await page.setViewportSize({ width: 360, height: 800 });
  expect(await overflow(page)).toBeLessThanOrEqual(0);
  await page.reload();
  await settings(page).getByRole("button", { name: "Remove the certificate" }).click();
  await page.getByRole("dialog").getByRole("button", { name: "Remove the certificate" }).click();
  await expect(settings(page).getByLabel("Public certificate")).toBeVisible();
});

test("a new container shows the command", async ({ page }) => {
  await save(page);
  await page.getByRole("link", { name: "Nodes", exact: true }).click();
  await add(page, 0, "node-a");
  await command(`accept 0 /lxc ${UPID}`);
  await command(`answer 0 /tasks/${UPID}/status {"status":"running"}`);
  await page.getByRole("link", { name: /^VMs and containers/ }).first().click();
  await page.getByRole("link", { name: "New" }).click();
  await page.getByLabel("ID", { exact: true }).fill("105");
  await page.getByLabel("Name").fill("web");
  await page.getByLabel("Password of root", { exact: true }).fill("12345");
  await page.getByLabel("Repeat the password").fill("12345");
  await page.getByLabel("Trust the authority Example authority").check();
  await page.getByRole("button", { name: "Create" }).click();
  await expect(page.getByText("Creating").first()).toBeVisible();
  await command('answer 0 /lxc [{"vmid":105,"name":"web","status":"running"}]');
  await command('answer 0 /lxc/105/config {"hostname":"web","ostype":"debian","unprivileged":1,"digest":"a"}');
  await command("answer 0 /lxc/105/pending []");
  await command(`answer 0 /tasks/${UPID}/status {"status":"stopped","exitstatus":"OK"}`);
  const card = page.getByRole("region", { name: "Configuration" });
  await expect(card.getByText("update-ca-certificates", { exact: false })).toBeVisible();
  if (process.env.SHOTS) await card.screenshot({ path: `${process.env.SHOTS}/trust.png` });
  await page.setViewportSize({ width: 360, height: 800 });
  expect(await overflow(page)).toBeLessThanOrEqual(0);
});
