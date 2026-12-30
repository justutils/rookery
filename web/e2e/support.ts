import { type ChildProcess, spawn } from "node:child_process";
import { createInterface, type Interface } from "node:readline";

import { expect, type Locator, type Page, test } from "@playwright/test";

export interface Info {
  url: string;
  code: string;
  token_secret: string;
  nodes: { host: string; fingerprint: string }[];
}

export const PASSWORD = "correct horse battery";
export let server: ChildProcess;
let lines: Interface;
export let info: Info;

const nextLine = () => new Promise<string>((resolve) => lines.once("line", resolve));

export async function command(text: string): Promise<void> {
  const answer = nextLine();
  server.stdin!.write(`${text}\n`);
  expect(await answer).toBe("ok");
}

/** Every test has its own Rookery. */
export function useServer(): void {
  test.beforeEach(async () => {
    server = spawn("../target/debug/examples/dev_server", { stdio: ["pipe", "pipe", "inherit"] });
    lines = createInterface({ input: server.stdout! });
    info = JSON.parse(await nextLine());
  });
  test.afterEach(() => {
    server.kill();
  });
}

export async function setUp(page: Page): Promise<void> {
  await page.goto(info.url);
  await page.getByLabel("Code").fill(info.code);
  await page.getByLabel("New password").fill(PASSWORD);
  await page.getByLabel("Repeat the password").fill(PASSWORD);
  await page.getByRole("button", { name: "Set password" }).click();
  await expect(page.getByRole("heading", { name: "No nodes yet" })).toBeVisible();
  await page.getByRole("link", { name: "Nodes", exact: true }).click();
}

interface Options {
  mac?: string;
  mode?: RegExp;
  hostsPanel?: boolean;
  widget?: boolean;
}

export async function add(page: Page, index: number, name: string, options: Options = {}): Promise<void> {
  const node = info.nodes[index]!;
  await page.getByRole("button", { name: "Add node" }).first().click();
  const dialog = page.getByRole("dialog");
  await dialog.getByLabel("Address").fill(`https://${node.host}/`);
  await dialog.getByRole("button", { name: "Continue" }).click();
  await expect(dialog.getByText(node.fingerprint)).toBeVisible();
  await dialog.getByLabel("The fingerprint is the same").check();
  await dialog.getByLabel("Name", { exact: true }).fill(name);
  await dialog.getByLabel("Token ID").fill("user@pve!panel");
  await dialog.getByLabel("Token secret").fill(info.token_secret);
  if (options.widget === false) await dialog.getByLabel("Add its widget to the dashboard").uncheck();
  if (options.mode) await dialog.getByLabel(options.mode).check();
  if (options.mac) await dialog.getByLabel("MAC address").fill(options.mac);
  if (options.mac || options.hostsPanel) {
    await dialog.getByText("Advanced").click();
    // A wake-up packet must not leave this computer.
    await dialog.getByLabel("Broadcast address").fill("127.0.0.1");
  }
  if (options.hostsPanel) await dialog.getByLabel("Rookery runs on this node").check();
  await dialog.getByRole("button", { name: "Save" }).click();
  await expect(dialog).toBeHidden();
}

export const card = (page: Page, name: string) => page.getByRole("article", { name, exact: true });

/** An action behind the "..." of a card, a row or a page. */
export async function choose(page: Page, place: Page | Locator, name: string): Promise<void> {
  await place.getByRole("button", { name: /^Actions of / }).click();
  await page.getByRole("menuitem", { name, exact: true }).click();
}

/** Opens a part of the page of a guest. */
export const tab = (page: Page, name: string) => page.getByRole("tab", { name, exact: true }).click();

/** Pixels that make the page scroll sideways. */
export const overflow = (page: Page) =>
  page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);

export const widget = (page: Page, name: string) => page.getByRole("region", { name, exact: true });

/** Saves a layout without the mouse. The page keeps the one before until the server tells it, a little later. */
export async function saveLayout(page: Page, widgets: object[]): Promise<void> {
  const status = await page.evaluate(async (widgets) => {
    const { csrf } = await (await fetch("/api/session")).json();
    const { revision } = await (await fetch("/api/dashboard")).json();
    const base = { title: "", node: null, range: "hour", level: "warning", style: "auto", hidden: [], x: 0, w: 12, h: 4 };
    const all = widgets.map((widget, i) => ({ ...base, id: `w${i}`, y: i * 4, ...widget }));
    const response = await fetch("/api/dashboard", {
      method: "PUT",
      headers: { "content-type": "application/json", "x-csrf-token": csrf },
      body: JSON.stringify({ revision, widgets: all }),
    });
    return response.status;
  }, widgets);
  expect(status).toBe(200);
}

/** Saves a layout and opens the page again. A click cannot land on the layout before. */
export async function layout(page: Page, widgets: object[]): Promise<void> {
  await saveLayout(page, widgets);
  await page.reload();
}
