import { expect, type Page, test } from "@playwright/test";

import { add, command, info, overflow, setUp, useServer } from "./support.ts";

useServer();

/** Opens the page of a guest and then its console, in a new tab. */
async function open(page: Page, guest: string): Promise<{ console: Page; sent: string[] }> {
  await page.getByRole("link", { name: /^VMs and containers/ }).first().click();
  await page.getByRole("link", { name: guest, exact: true }).click();
  await expect(page.getByRole("heading", { name: guest, level: 1 })).toBeVisible();
  const sent: string[] = [];
  page.context().once("page", (tab) =>
    tab.on("websocket", (socket) => socket.on("framesent", ({ payload }) => sent.push(payload.toString()))),
  );
  const tab = page.waitForEvent("popup");
  await page.getByRole("link", { name: "Console" }).click();
  return { console: await tab, sent };
}

const state = (page: Page) => page.getByRole("status");

test("a terminal shows colors, takes text and follows the window", async ({ page }) => {
  const asked: string[] = [];
  page.on("request", (request) => asked.push(request.url()));
  await setUp(page);
  await add(page, 0, "node-a");
  const { console: tab, sent } = await open(page, "guest-102");
  await expect(state(tab)).toHaveText("Connected");
  await expect(tab).toHaveTitle("guest-102 · Rookery");
  await expect(tab.getByText("Press Enter if nothing appears")).toBeVisible();
  const rows = tab.locator(".xterm-rows");
  await expect(rows).toContainText("guest$");
  await expect(rows.locator(".xterm-fg-2")).toHaveText("guest");
  await tab.keyboard.type("è");
  await expect(rows).toContainText("guest$ è");
  // The length counts the bytes.
  expect(sent).toContain("0:2:è");
  const sizes = () => sent.filter((text) => /^1:\d+:\d+:$/.test(text));
  await expect.poll(() => sizes().length).toBeGreaterThan(0);
  const before = sizes().at(-1);
  await tab.setViewportSize({ width: 600, height: 400 });
  await expect.poll(() => sizes().at(-1)).not.toBe(before);
  expect(await overflow(tab)).toBeLessThanOrEqual(0);
  if (process.env.SHOTS) await tab.screenshot({ path: `${process.env.SHOTS}/terminal.png` });

  await command("close_consoles 0");
  await expect(state(tab)).toHaveText("Disconnected");
  await expect(tab.getByText("The console was closed")).toBeVisible();
  await tab.getByRole("button", { name: "Connect again" }).click();
  await expect(state(tab)).toHaveText("Connected");
  // The other pages never load the libraries of the console.
  expect(asked.filter((url) => /console|terminal|screen|xterm|rfb/.test(new URL(url).pathname))).toEqual([]);
});

test("text that is pasted arrives whole", async ({ page }) => {
  await setUp(page);
  await add(page, 0, "node-a");
  const { console: tab, sent } = await open(page, "guest-102");
  await expect(state(tab)).toHaveText("Connected");
  await expect(tab.locator(".xterm-rows")).toContainText("guest$");
  const text = `${"è".repeat(50_000)}end`;
  await tab.evaluate((text) => {
    const data = new DataTransfer();
    data.setData("text/plain", text);
    document.activeElement!.dispatchEvent(new ClipboardEvent("paste", { clipboardData: data, bubbles: true, cancelable: true }));
  }, text);
  await expect(tab.locator(".xterm-rows")).toContainText("èend");
  const parts = sent.filter((part) => part.startsWith("0:")).map((part) => part.replace(/^0:\d+:/, ""));
  expect(parts.length).toBeGreaterThan(1);
  expect(parts.join("")).toBe(text);
});

test("the screen of a VM connects, and asks before Ctrl+Alt+Del", async ({ page }) => {
  await setUp(page);
  await add(page, 0, "node-a");
  const { console: tab, sent } = await open(page, "guest-101");
  await expect(state(tab)).toHaveText("Connected");
  await expect(tab.locator("canvas")).toBeVisible();
  await expect(tab.getByRole("button", { name: "Full screen" })).toBeVisible();
  // The messages of the keys start with a 4.
  const keys = () => sent.filter((text) => text.startsWith("\x04")).length;
  const dialog = tab.getByRole("dialog");
  await tab.getByRole("button", { name: "Send Ctrl+Alt+Del" }).click();
  await expect(dialog).toContainText("guest-101");
  await expect(dialog).toContainText("restart at once");
  await expect(dialog.getByRole("button", { name: "Cancel" })).toBeFocused();
  if (process.env.SHOTS) await tab.screenshot({ path: `${process.env.SHOTS}/ctrl.png` });
  await tab.keyboard.press("Enter");
  await expect(dialog).toHaveCount(0);
  expect(keys()).toBe(0);
  await tab.getByRole("button", { name: "Send Ctrl+Alt+Del" }).click();
  await dialog.getByRole("button", { name: "Send Ctrl+Alt+Del" }).click();
  await expect(dialog).toHaveCount(0);
  await expect.poll(keys).toBeGreaterThan(0);
  if (process.env.SHOTS) await tab.screenshot({ path: `${process.env.SHOTS}/screen.png` });
  await command("close_consoles 0");
  await expect(state(tab)).toHaveText("Disconnected");
});

test("a refusal says why", async ({ page }) => {
  await setUp(page);
  await add(page, 0, "node-a");
  await command("refuse_post 0 /lxc/102/termproxy no such container");
  const { console: tab } = await open(page, "guest-102");
  await expect(state(tab)).toHaveText("Disconnected");
  await expect(tab.getByRole("alert")).toContainText("no such container");
  await command("stop 0");
  await expect(page.getByRole("link", { name: "Console" })).toHaveCount(0);
  await tab.getByRole("button", { name: "Connect again" }).click();
  await expect(tab.getByRole("alert")).toContainText("not on");
});

test("a logout ends the console", async ({ page }) => {
  await setUp(page);
  await add(page, 0, "node-a");
  const { console: tab } = await open(page, "guest-102");
  await expect(state(tab)).toHaveText("Connected");
  await page.getByRole("button", { name: "Log out" }).click();
  await expect(state(tab)).toHaveText("Disconnected", { timeout: 25_000 });
  await expect(tab.getByRole("alert")).toContainText(/log in/i);
  await expect(tab.getByRole("link", { name: "Rookery" })).toHaveAttribute("href", "/");
});

test("a wrong address is told", async ({ page }) => {
  await setUp(page);
  await page.goto(`${info.url}/console.html?node=x`);
  await expect(page.getByRole("alert")).toBeVisible();
});
