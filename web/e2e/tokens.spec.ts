import { type APIRequestContext, expect, type Page, test } from "@playwright/test";

import { add, card, choose, command, info, overflow, PASSWORD, setUp, useServer } from "./support.ts";

useServer();

const TASK = "UPID:node-a:0000000A:00000001:6B49D200:vzstart:102:user@pve!panel:";
const dialog = (page: Page) => page.getByRole("dialog");
const tokens = (page: Page) => page.getByRole("region", { name: "API tokens" });
const actions = (page: Page) => page.getByRole("region", { name: "Latest actions" });

async function open(page: Page): Promise<void> {
  await page.getByRole("link", { name: "Settings" }).click();
  await page.getByRole("link", { name: "API tokens" }).click();
}

/** Creates a token as a person would, and gives back its header. */
async function create(page: Page, name: string, choose: () => Promise<void> = async () => {}): Promise<string> {
  await tokens(page).getByRole("button", { name: "New token" }).click();
  await dialog(page).getByLabel("Name", { exact: true }).fill(name);
  await choose();
  await dialog(page).getByLabel("Password").fill(PASSWORD);
  await dialog(page).getByRole("button", { name: "Create token" }).click();
  const header = await dialog(page).getByText(/^Authorization: PVE/).textContent();
  await dialog(page).getByRole("button", { name: "Close" }).click();
  return header!.replace("Authorization: ", "");
}

const ask = (request: APIRequestContext, header: string, path: string, method = "GET") =>
  request.fetch(`${info.url}/api2/json${path}`, { method, headers: { authorization: header } });

test("a token is created and shown once", async ({ page, request }) => {
  await setUp(page);
  await add(page, 0, "node-a");
  await open(page);
  await expect(tokens(page)).toContainText("No tokens yet.");
  await expect(tokens(page)).toContainText(/also answers on port \d+/);
  await expect(tokens(page).getByText(`${info.url}/api2/json`)).toBeVisible();

  await tokens(page).getByRole("button", { name: "New token" }).click();
  await expect(dialog(page).getByLabel("VM.Audit")).toBeChecked();
  await expect(dialog(page).getByLabel("VM.PowerMgmt")).not.toBeChecked();
  await dialog(page).getByLabel("Name", { exact: true }).fill("reader");
  await dialog(page).getByLabel("Password").fill("a wrong password");
  await dialog(page).getByRole("button", { name: "Create token" }).click();
  await expect(dialog(page).getByRole("alert")).toHaveText("The password is wrong.");
  await dialog(page).getByLabel("Password").fill(PASSWORD);
  await dialog(page).getByRole("button", { name: "Create token" }).click();

  await expect(dialog(page)).toContainText("Copy the secret now");
  const header = (await dialog(page).getByText(/^Authorization: PVE/).textContent())!.replace("Authorization: ", "");
  expect(header).toMatch(/^PVEAPIToken=rookery@pve!reader=[0-9a-f-]{36}$/);
  await expect(dialog(page).getByText(/^curl /)).toContainText(`-H 'Authorization: ${header}' ${info.url}/api2/json/nodes`);
  const other = (await dialog(page).getByText(/^Authorization: PDM/).textContent())!.replace("Authorization: ", "");
  expect(other).toBe(`PDMAPIToken=rookery@pdm!reader:${header.split("=")[2]}`);
  await expect(dialog(page).getByRole("button", { name: "Copy Header for PDM" })).toBeVisible();
  await dialog(page).getByRole("button", { name: "Close" }).click();
  await expect(page.locator("body")).not.toContainText(header.split("=")[2]!);

  const row = tokens(page).getByRole("listitem", { name: "reader" });
  await expect(row).toContainText("Datastore.Audit");
  await expect(row).toContainText("on every node");
  await expect(row).toContainText("Never used");
  const answer = await ask(request, header, "/nodes");
  expect((await answer.json()).data[0].node).toBe("node-a");
  const remotes = await ask(request, other, "/pve/remotes");
  expect((await remotes.json()).data).toEqual([{ remote: "node-a" }]);
  await page.reload();
  await expect(row).toContainText(/Used \d/);
});

test("the page shows both formats, and who is missing from one", async ({ page }) => {
  await setUp(page);
  await add(page, 0, "node-a");
  await open(page);
  await expect(tokens(page).getByText("PVEAPIToken=rookery@pve!NAME=SECRET")).toBeVisible();
  await expect(tokens(page).getByText("PDMAPIToken=rookery@pdm!NAME:SECRET")).toBeVisible();
  const rename = async (name: string) => {
    await dialog(page).getByText("Advanced").click();
    await dialog(page).getByLabel("Name in the API").fill(name);
    await dialog(page).getByRole("button", { name: "Save" }).click();
    await expect(dialog(page)).toHaveCount(0);
  };
  await page.getByRole("link", { name: "Nodes", exact: true }).click();
  await choose(page, card(page, "node-a"), "Edit");
  await rename("a".repeat(33));
  await open(page);
  await expect(page.getByText("The format of PDM leaves out node-a")).toBeVisible();
  expect(await overflow(page)).toBeLessThanOrEqual(0);
  await page.getByRole("button", { name: "Give it a shorter name" }).click();
  await rename("attic");
  await expect(page.getByText("The format of PDM leaves out")).toHaveCount(0);
});

test("closed privileges cannot be chosen", async ({ page }) => {
  await setUp(page);
  await add(page, 0, "node-a");
  await open(page);
  await tokens(page).getByRole("button", { name: "New token" }).click();
  await dialog(page).getByText("Not available yet (32)").click();
  await expect(dialog(page).getByLabel("VM.Allocate")).toBeDisabled();
  await expect(dialog(page).getByLabel("Permissions.Modify")).toBeDisabled();
  // For one guest, what is not of a guest closes too.
  await dialog(page).getByLabel("It is for").selectOption({ label: "guest-102 (102) on node-a" });
  await expect(dialog(page).getByLabel("Sys.Audit")).toBeDisabled();
  await expect(dialog(page).getByLabel("Sys.Audit")).not.toBeChecked();
  await expect(dialog(page).getByLabel("VM.Audit")).toBeChecked();
});

test("a token with two permissions is made with the keyboard and changed", async ({ page }) => {
  await setUp(page);
  await add(page, 0, "node-a");
  await open(page);
  await expect(tokens(page).getByRole("button", { name: "New token" })).toBeEnabled();
  await tokens(page).getByRole("button", { name: "New token" }).focus();
  await page.keyboard.press("Enter");
  await expect(dialog(page).getByLabel("Name", { exact: true })).toBeFocused();
  await page.keyboard.type("power-script");
  await expect(dialog(page).getByRole("button", { name: "Remove this permission" })).toHaveCount(0);
  await dialog(page).getByRole("button", { name: "Add a permission" }).focus();
  await page.keyboard.press("Enter");
  const second = dialog(page).getByRole("group", { name: "Permission" }).nth(1);
  await expect(second.getByLabel("It is for")).toBeFocused();
  await second.getByLabel("It is for").selectOption({ label: "guest-102 (102) on node-a" });
  await second.getByLabel("VM.PowerMgmt").focus();
  await page.keyboard.press("Space");
  await dialog(page).getByLabel("Last day").fill("2999-12-31");
  await dialog(page).getByLabel("Password").fill(PASSWORD);
  await page.keyboard.press("Enter");
  await expect(dialog(page).getByRole("button", { name: "Copy Token ID" })).toBeFocused();
  await page.keyboard.press("Escape");

  const row = tokens(page).getByRole("listitem", { name: "power-script" });
  await expect(row).toContainText("VM.PowerMgmt on guest-102 (102) on node-a");
  await expect(row).toContainText(/Expires .*2999/);
  await row.getByRole("button", { name: "Edit power-script" }).click();
  await expect(dialog(page).getByLabel("Last day")).toHaveValue("2999-12-31");
  await dialog(page).getByRole("button", { name: "Remove this permission" }).first().click();
  await dialog(page).getByLabel("Last day").fill("");
  await dialog(page).getByLabel("Password").fill(PASSWORD);
  await dialog(page).getByRole("button", { name: "Save" }).click();
  await expect(dialog(page)).toHaveCount(0);
  await expect(row).not.toContainText("on every node");
  await expect(row).toContainText("No expiry");
});

test("a permission of a guest that is gone does not pass to the next one", async ({ page }) => {
  await setUp(page);
  await add(page, 0, "node-a");
  await open(page);
  await create(page, "one", async () => {
    await dialog(page).getByLabel("It is for").selectOption({ label: "guest-102 (102) on node-a" });
  });
  await command("answer 0 /lxc []");
  const row = tokens(page).getByRole("listitem", { name: "one" });
  await expect(row).toContainText("which is no longer there", { timeout: 15_000 });
  await command('answer 0 /lxc [{"vmid":102,"name":"guest-102","status":"stopped"}]');
  await row.getByRole("button", { name: "Edit one" }).click();
  await expect(dialog(page)).toContainText("A permission was for a guest that is no longer there");
  await expect(dialog(page).getByLabel("VM.Audit")).not.toBeChecked();
  await dialog(page).getByLabel("Password").fill(PASSWORD);
  await dialog(page).getByRole("button", { name: "Save" }).click();
  await expect(dialog(page).getByRole("alert")).toHaveText("Choose at least one permission.");
});

test("what the node's token lacks is named", async ({ page }) => {
  await setUp(page);
  const all = ["Datastore.Audit", "Sys.Audit", "Sys.PowerMgmt", "Sys.Syslog", "VM.Audit"];
  await command(`answer 0 //access/permissions ${JSON.stringify({ "/": Object.fromEntries(all.map((name) => [name, 1])) })}`);
  await add(page, 0, "node-a").catch(() => {});
  await dialog(page).getByRole("button", { name: "Close" }).click();
  await open(page);
  await tokens(page).getByRole("button", { name: "New token" }).click();
  await expect(dialog(page).getByText("The token lacks")).toHaveCount(0);
  await dialog(page).getByLabel("VM.PowerMgmt").check();
  await expect(dialog(page)).toContainText("The token lacks VM.PowerMgmt.");
  await expect(dialog(page)).toContainText('--privs "VM.PowerMgmt"');
});

test("an action of the API appears, and the token is revoked after a question", async ({ page, request }) => {
  await setUp(page);
  await command('answer 0 /lxc [{"vmid":102,"name":"guest-102","status":"stopped"}]');
  await add(page, 0, "node-a");
  await open(page);
  await expect(actions(page)).toContainText("No token has changed anything yet.");
  const header = await create(page, "power-script", () => dialog(page).getByLabel("VM.PowerMgmt").check());
  await command(`accept 0 /lxc/102/status/start ${TASK}`);
  await command(`answer 0 /tasks/${TASK}/status {"status":"stopped","exitstatus":"OK"}`);
  expect((await ask(request, header, "/nodes/node-a/lxc/1000102/status/start", "POST")).status()).toBe(200);
  expect((await ask(request, header, "/nodes/node-a/status?command=reboot", "POST")).status()).toBe(403);
  await expect(actions(page).getByRole("listitem")).toHaveCount(2, { timeout: 15_000 });
  await expect(actions(page).getByRole("listitem").first()).toContainText("Permission check failed (/nodes/node-a, Sys.PowerMgmt)");
  await expect(actions(page).getByRole("listitem").nth(1)).toContainText("Start guest-102 (102)Accepted");
  await page.setViewportSize({ width: 360, height: 800 });
  expect(await overflow(page)).toBeLessThanOrEqual(0);
  await page.setViewportSize({ width: 1280, height: 800 });
  if (process.env.SHOTS) await page.screenshot({ path: `${process.env.SHOTS}/tokens.png`, fullPage: true });

  await tokens(page).getByRole("button", { name: "Revoke power-script" }).click();
  await dialog(page).getByRole("button", { name: "Cancel" }).click();
  expect((await ask(request, header, "/version")).status()).toBe(200);
  await tokens(page).getByRole("button", { name: "Revoke power-script" }).click();
  await dialog(page).getByRole("button", { name: "Revoke" }).click();
  await expect(tokens(page)).toContainText("No tokens yet.");
  expect((await ask(request, header, "/version")).status()).toBe(401);
});

test("the form of a token fits a phone", async ({ page }) => {
  await setUp(page);
  await add(page, 0, "node-a");
  await open(page);
  await tokens(page).getByRole("button", { name: "New token" }).click();
  if (process.env.SHOTS) await dialog(page).screenshot({ path: `${process.env.SHOTS}/token-form.png` });
  await page.setViewportSize({ width: 360, height: 800 });
  await dialog(page).getByText(/^Not available yet \(/).click();
  const wide = () => dialog(page).evaluate((one) => one.scrollWidth - one.clientWidth);
  expect(await wide()).toBeLessThanOrEqual(0);
  await dialog(page).getByLabel("Name", { exact: true }).fill("phone");
  await dialog(page).getByLabel("Password").fill(PASSWORD);
  await page.keyboard.press("Enter");
  await expect(dialog(page)).toContainText("Copy the secret now");
  expect(await wide()).toBeLessThanOrEqual(0);
  if (process.env.SHOTS) await dialog(page).screenshot({ path: `${process.env.SHOTS}/token-secret.png` });
});

test("the prefix of a node changes after a warning, and its guests show their ID", async ({ page }) => {
  await setUp(page);
  await add(page, 0, "node-a");
  await choose(page, card(page, "node-a"), "Edit");
  await dialog(page).getByText("Advanced").click();
  await expect(dialog(page).getByLabel("API prefix")).toHaveValue("1");
  await expect(dialog(page).getByText("stop working")).toBeHidden();
  await dialog(page).getByLabel("API prefix").fill("7");
  await expect(dialog(page).getByText("Scripts that use the old IDs")).toBeVisible();
  await dialog(page).getByRole("button", { name: "Save" }).click();
  await expect(dialog(page)).toHaveCount(0);
  await page.getByRole("link", { name: /^VMs and containers/ }).first().click();
  await page.getByRole("link", { name: "guest-102" }).click();
  await expect(page.getByRole("region", { name: "State and use" })).toContainText("ID in the API7000102");
});

test("a double name asks for another", async ({ page }) => {
  await setUp(page);
  await add(page, 0, "First");
  await add(page, 1, "Second");
  await open(page);
  await expect(page.getByText("The API leaves out Second, because another node is called node-a too.")).toBeVisible();
  await page.getByRole("button", { name: "Give it another name" }).click();
  await dialog(page).getByText("Advanced").click();
  await dialog(page).getByLabel("Name in the API").fill("node-b");
  await dialog(page).getByRole("button", { name: "Save" }).click();
  await expect(page.getByText("The API leaves out")).toHaveCount(0);
});
