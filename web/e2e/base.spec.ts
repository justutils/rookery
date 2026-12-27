import { type ChildProcess, spawn } from "node:child_process";
import { createInterface, type Interface } from "node:readline";

import { expect, type Page, test } from "@playwright/test";

interface Info {
  url: string;
  code: string;
  token_secret: string;
  nodes: { host: string; fingerprint: string }[];
}

const PASSWORD = "correct horse battery";
let server: ChildProcess;
let lines: Interface;
let info: Info;

const nextLine = () => new Promise<string>((resolve) => lines.once("line", resolve));

async function command(text: string): Promise<void> {
  const answer = nextLine();
  server.stdin!.write(`${text}\n`);
  expect(await answer).toBe("ok");
}

test.beforeEach(async () => {
  server = spawn("../target/debug/examples/dev_server", { stdio: ["pipe", "pipe", "inherit"] });
  lines = createInterface({ input: server.stdout! });
  info = JSON.parse(await nextLine());
});

test.afterEach(() => {
  server.kill();
});

async function setUp(page: Page): Promise<void> {
  await page.goto(info.url);
  await page.getByLabel("Code").fill(info.code);
  await page.getByLabel("New password").fill(PASSWORD);
  await page.getByLabel("Repeat the password").fill(PASSWORD);
  await page.getByRole("button", { name: "Set password" }).click();
  await expect(page.getByRole("heading", { name: "Servers", exact: true })).toBeVisible();
}

interface Options {
  mac?: string;
  mode?: RegExp;
  hostsPanel?: boolean;
}

async function add(page: Page, index: number, name: string, options: Options = {}): Promise<void> {
  const node = info.nodes[index]!;
  await page.getByRole("button", { name: "Add server" }).first().click();
  const dialog = page.getByRole("dialog");
  await dialog.getByLabel("Address").fill(`https://${node.host}/`);
  await dialog.getByRole("button", { name: "Continue" }).click();
  await expect(dialog.getByText(node.fingerprint)).toBeVisible();
  await dialog.getByLabel("The fingerprint is the same").check();
  await dialog.getByLabel("Name").fill(name);
  await dialog.getByLabel("Token ID").fill("user@pve!panel");
  await dialog.getByLabel("Token secret").fill(info.token_secret);
  if (options.mode) await dialog.getByLabel(options.mode).check();
  if (options.mac) await dialog.getByLabel("MAC address").fill(options.mac);
  if (options.hostsPanel) {
    await dialog.getByText("Advanced").click();
    await dialog.getByLabel("Broadcast address").fill("127.0.0.1");
    await dialog.getByLabel("Rookery runs on this server").check();
  }
  await dialog.getByRole("button", { name: "Save" }).click();
  await expect(dialog).toBeHidden();
}

const card = (page: Page, name: string) => page.getByRole("article", { name, exact: true });

test("first start, logout and login", async ({ page }) => {
  await setUp(page);
  await page.getByRole("button", { name: "Log out" }).click();
  await page.getByLabel("Password").fill("wrong");
  await page.getByRole("button", { name: "Log in" }).click();
  await expect(page.getByRole("alert")).toHaveText("The password is wrong.");
  await page.getByLabel("Password").fill(PASSWORD);
  await page.getByRole("button", { name: "Log in" }).click();
  await expect(page.getByText("No servers yet")).toBeVisible();
});

test("a node turns off and back on", async ({ page }) => {
  await setUp(page);
  await add(page, 0, "node-a", { mode: /should always be on/ });
  await add(page, 1, "node-b", { mac: "02:00:00:00:00:01", hostsPanel: true });
  await expect(card(page, "node-a").getByText("on", { exact: true })).toBeVisible();
  await expect(card(page, "node-b").getByText("up for 12 days")).toBeVisible();

  await command("stop 0");
  await expect(card(page, "node-a").getByText("error", { exact: true })).toBeVisible();
  await expect(card(page, "node-a").getByRole("button", { name: "Power on" })).toHaveCount(0);

  await command("stop 1");
  await expect(card(page, "node-b").getByText("off", { exact: true })).toBeVisible();
  await expect(card(page, "node-b").getByText("last seen")).toBeVisible();
  await card(page, "node-b").getByRole("button", { name: "Power on" }).click();
  await expect(card(page, "node-b").getByText("starting")).toBeVisible();
  await command("resume 1");
  await expect(card(page, "node-b").getByText("on", { exact: true })).toBeVisible();
});

test("shutdown shows what will stop", async ({ page }) => {
  await setUp(page);
  await add(page, 0, "node-a", { mode: /should always be on/, hostsPanel: true });
  await card(page, "node-a").getByRole("button", { name: "Shut down" }).click();
  const dialog = page.getByRole("dialog");
  await expect(dialog.getByText("guest-101")).toBeVisible();
  await expect(dialog.getByText("guest-102")).toBeVisible();
  await expect(dialog.getByText("Rookery will stop too")).toBeVisible();
  await dialog.getByRole("button", { name: "Cancel" }).click();
  await expect(card(page, "node-a").getByText("on", { exact: true })).toBeVisible();

  await card(page, "node-a").getByRole("button", { name: "Shut down" }).click();
  await dialog.getByRole("button", { name: "Shut down" }).click();
  await expect(card(page, "node-a").getByText("stopping")).toBeVisible();
  await command("stop 0");
  await expect(card(page, "node-a").getByText("stopped by you")).toBeVisible();
});

test("a changed certificate must be confirmed again", async ({ page }) => {
  await setUp(page);
  await add(page, 0, "node-a");
  await command("certificate 0");
  await card(page, "node-a").getByRole("button", { name: "Check certificate" }).click();
  const dialog = page.getByRole("dialog");
  await expect(dialog.getByText("Certificate fingerprint")).toBeVisible();
  await expect(dialog.getByText(info.nodes[0]!.fingerprint)).toHaveCount(0);
  await dialog.getByLabel("The fingerprint is the same").check();
  await dialog.getByRole("button", { name: "Save" }).click();
  await expect(card(page, "node-a").getByText("on", { exact: true })).toBeVisible();
});

test("names are text, and removal asks first", async ({ page }) => {
  const name = "<img src=x onerror=alert(1)>";
  page.on("dialog", () => expect(true, "script ran").toBe(false));
  await setUp(page);
  await add(page, 0, name);
  await expect(card(page, name).getByRole("heading", { name })).toBeVisible();
  await expect(card(page, name).locator("img")).toHaveCount(0);

  await card(page, name).getByRole("button", { name: "Edit" }).click();
  await page.getByRole("dialog").getByLabel("Name").fill("node-a");
  await page.getByRole("dialog").getByRole("button", { name: "Save" }).click();
  await card(page, "node-a").getByRole("button", { name: "Remove" }).click();
  await expect(page.getByRole("dialog").getByText("Remember to revoke the token")).toBeVisible();
  await page.getByRole("dialog").getByRole("button", { name: "Remove" }).click();
  await expect(page.getByText("No servers yet")).toBeVisible();
});

test("a lost connection is shown", async ({ page }) => {
  await setUp(page);
  await add(page, 0, "node-a");
  server.kill();
  await expect(page.getByText("Connection to Rookery lost")).toBeVisible();
});

test("a connection that dies silently is shown", async ({ page }) => {
  await page.clock.install();
  await setUp(page);
  await add(page, 0, "node-a");
  server.kill("SIGSTOP");
  await page.clock.runFor(50_000);
  await expect(page.getByText("Connection to Rookery lost")).toBeVisible();
  server.kill("SIGCONT");
  await page.clock.runFor(1000);
  await expect(page.getByText("Connection to Rookery lost")).toBeHidden();
});

test("a whole token can be pasted as its ID", async ({ page }) => {
  await setUp(page);
  await page.getByRole("button", { name: "Add server" }).first().click();
  const dialog = page.getByRole("dialog");
  await dialog.getByLabel("Address").fill(info.nodes[0]!.host);
  await dialog.getByRole("button", { name: "Continue" }).click();
  await dialog.getByLabel("The fingerprint is the same").check();
  await dialog.getByLabel("Name").fill("node-a");
  await dialog.getByLabel("Token ID").fill(`user@pve!panel=${info.token_secret}`);
  await dialog.getByRole("button", { name: "Save" }).click();
  await expect(card(page, "node-a").getByText("on", { exact: true })).toBeVisible();
});

test("another address needs the secret again", async ({ page }) => {
  await setUp(page);
  await add(page, 0, "node-a");
  await card(page, "node-a").getByRole("button", { name: "Edit" }).click();
  const dialog = page.getByRole("dialog");
  await dialog.getByLabel("Address", { exact: true }).fill(info.nodes[1]!.host);
  await dialog.getByRole("button", { name: "Save" }).click();
  await expect(dialog.getByLabel("Token secret")).toBeFocused();
  await dialog.getByLabel("Token secret").fill(info.token_secret);
  await dialog.getByRole("button", { name: "Save" }).click();
  await dialog.getByLabel("The fingerprint is the same").check();
  await dialog.getByRole("button", { name: "Save" }).click();
  await expect(card(page, "node-a").getByText(info.nodes[1]!.host)).toBeVisible();
});

test("the keyboard keeps its place", async ({ page }) => {
  await setUp(page);
  await add(page, 0, "node-a");
  await expect(card(page, "node-a").getByText("on", { exact: true })).toBeVisible();
  await card(page, "node-a").getByRole("button", { name: "Edit" }).press("Enter");
  await page.getByLabel("Name").fill("node-b");
  await page.getByLabel("Name").press("Enter");
  await expect(page.getByRole("dialog")).toBeHidden();
  await expect(card(page, "node-b").getByRole("button", { name: "Edit" })).toBeFocused();

  await card(page, "node-b").getByRole("button", { name: "Shut down" }).press("Enter");
  const confirm = page.getByRole("dialog").getByRole("button", { name: "Shut down" });
  await expect(confirm).toBeEnabled();
  await confirm.press("Enter");
  await expect(card(page, "node-b").getByText("stopping")).toBeVisible();
  await expect(card(page, "node-b")).toBeFocused();
});

test("shutdown waits for the list of guests", async ({ page }) => {
  await setUp(page);
  await add(page, 0, "node-a");
  let release = () => {};
  const held = new Promise<void>((resolve) => (release = resolve));
  await page.route("**/shutdown-preview", async (route) => {
    await held;
    await route.continue();
  });
  await card(page, "node-a").getByRole("button", { name: "Shut down" }).click();
  const confirm = page.getByRole("dialog").getByRole("button", { name: "Shut down" });
  await expect(confirm).toBeDisabled();
  release();
  await expect(page.getByText("guest-101")).toBeVisible();
  await expect(confirm).toBeEnabled();
});

test("many tabs do not block each other", async ({ page, context }) => {
  await setUp(page);
  for (let i = 0; i < 7; i++) {
    const tab = await context.newPage();
    await tab.goto(info.url);
    await expect(tab.getByText("No servers yet")).toBeVisible();
  }
  await add(page, 0, "node-a");
  await expect(card(page, "node-a").getByText("on", { exact: true })).toBeVisible();
});

test("a failed logout is shown", async ({ page }) => {
  await setUp(page);
  await page.route("**/api/logout", (route) => route.abort());
  await page.getByRole("button", { name: "Log out" }).click();
  await expect(page.getByRole("alert").filter({ hasText: "You are still logged in" })).toBeVisible();
  await page.unroute("**/api/logout");
  await page.getByRole("button", { name: "Log out" }).click();
  await expect(page.getByRole("heading", { name: "Log in" })).toBeVisible();
});

test("only a visible page keeps the session", async ({ page }) => {
  await page.clock.install();
  await setUp(page);
  let checks = 0;
  page.on("request", (request) => {
    if (request.url().endsWith("/api/session")) checks++;
  });
  const show = (state: string) =>
    page.evaluate((value) => {
      Object.defineProperty(document, "visibilityState", { value, configurable: true });
      document.dispatchEvent(new Event("visibilitychange"));
    }, state);
  await show("hidden");
  await page.clock.fastForward(2 * 3_600_000);
  expect(checks).toBe(0);
  await show("visible");
  await expect.poll(() => checks).toBe(1);
  await page.clock.fastForward(3_600_000);
  await expect.poll(() => checks).toBeGreaterThan(1);
});

test("works on a phone", async ({ browser }) => {
  const context = await browser.newContext({
    ignoreHTTPSErrors: true, locale: "it-IT", viewport: { width: 360, height: 740 },
  });
  const page = await context.newPage();
  await page.goto(info.url);
  await expect(page.getByRole("heading", { name: "Imposta la password" })).toBeVisible();
  const overflow = () =>
    page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
  expect(await overflow()).toBe(0);
  await page.getByLabel("Codice").fill(info.code);
  await page.getByLabel("Nuova password").fill(PASSWORD);
  await page.getByLabel("Ripeti la password").fill(PASSWORD);
  await page.getByRole("button", { name: "Imposta password" }).click();
  await page.getByRole("button", { name: "Aggiungi server" }).first().click();
  await page.getByLabel("Indirizzo").fill(info.nodes[0]!.host);
  await page.getByRole("button", { name: "Continua" }).click();
  await expect(page.getByText("Impronta del certificato")).toBeVisible();
  const dialog = page.getByRole("dialog");
  expect(await dialog.evaluate((element) => element.scrollWidth - element.clientWidth)).toBe(0);
  expect(await overflow()).toBe(0);
  await context.close();
});
