import { expect, type Page, test } from "@playwright/test";

import { add, command, overflow, setUp, tab, useServer } from "./support.ts";

useServer();

const UPID = "UPID:node-a:0000000A:00000001:6B49D200:bulkshutdown::user@pve!panel:";
const BULK = "//cluster/bulk-action/guest";

/** Containers of a node, each with its state. */
const list = (node: number, guests: [number, string, string][]) =>
  command(`answer ${node} /lxc ${JSON.stringify(guests.map(([vmid, name, status]) => ({ vmid, name, status, uptime: 90, cpus: 1, maxmem: 536870912 })))}`);
const task = (node: number, status: object) => command(`answer ${node} /tasks/${UPID}/status ${JSON.stringify(status)}`);
const row = (page: Page, name: string) => page.getByRole("listitem", { name, exact: true });
const pick = (page: Page, name: string) => page.getByLabel(`Select ${name}`, { exact: true });
const bar = (page: Page) => page.getByRole("region", { name: "Selected guests" });
const dialog = (page: Page) => page.getByRole("dialog");

async function two(page: Page): Promise<void> {
  await setUp(page);
  for (const node of [0, 1]) {
    await command(`answer ${node} /qemu []`);
    await command(`accept ${node} ${BULK}/shutdown ${UPID}`);
    await task(node, { status: "running" });
  }
  await list(0, [[102, "proxy", "running"], [103, "files", "running"], [104, "old", "stopped"]]);
  await list(1, [[102, "db", "running"]]);
  await add(page, 0, "node-a", { hostsPanel: true });
  await add(page, 1, "node-b");
  await page.getByRole("link", { name: /^VMs and containers/ }).first().click();
  await expect(row(page, "db")).toBeVisible();
}

test("many guests shut down together, each with its own end", async ({ page }) => {
  await two(page);
  await page.getByRole("link", { name: "proxy" }).click();
  await tab(page, "Options");
  await page.getByLabel("DNS").check();
  await page.getByRole("link", { name: "VMs and containers", exact: true }).first().click();
  await page.getByRole("button", { name: "Select", exact: true }).click();
  await expect(bar(page)).toContainText("0 selected");
  await expect(bar(page).getByRole("button", { name: "Shut down" })).toBeDisabled();
  for (const name of ["proxy", "files", "old", "db"]) await pick(page, name).check();
  await expect(bar(page)).toContainText("4 selected");
  await bar(page).getByRole("button", { name: "Shut down" }).click();
  await expect(dialog(page).getByRole("region", { name: "node-a" }).getByRole("listitem")).toHaveText([/proxy/, /files/]);
  await expect(dialog(page).getByRole("region", { name: "node-b" }).getByRole("listitem")).toHaveText([/db/]);
  await expect(dialog(page).getByRole("region", { name: "Left out" })).toContainText("It is already off.");
  await expect(dialog(page).getByText("It provides DNS to the network")).toHaveCount(1);
  await expect(dialog(page).getByText("If Rookery runs in it")).toHaveCount(1);
  if (process.env.SHOTS) await page.screenshot({ path: `${process.env.SHOTS}/many-dialog.png` });
  await dialog(page).getByRole("button", { name: "Shut down" }).click();
  await expect(dialog(page)).toBeHidden();
  await expect(bar(page)).toBeHidden();
  for (const name of ["proxy", "files", "db"]) await expect(row(page, name).getByText("Shutting down")).toBeVisible();
  await expect(row(page, "old").getByText("Shutting down")).toHaveCount(0);

  await list(0, [[102, "proxy", "stopped"], [103, "files", "running"], [104, "old", "stopped"]]);
  await list(1, [[102, "db", "stopped"]]);
  await task(0, { status: "stopped", exitstatus: "Some guests failed to shutdown 103" });
  await task(1, { status: "stopped", exitstatus: "OK" });
  await expect(row(page, "proxy").getByText("stopped by you")).toBeVisible();
  await expect(row(page, "db").getByText("stopped by you")).toBeVisible();
  await expect(row(page, "files")).toContainText("Some guests failed to shutdown 103");
  await expect(row(page, "proxy")).not.toContainText("failed");
});

test("the filter decides who is selected", async ({ page }) => {
  await two(page);
  await page.getByRole("button", { name: "Select", exact: true }).click();
  const search = page.getByRole("searchbox");
  await search.fill("node-nothing");
  await search.fill("o");
  await bar(page).getByRole("button", { name: "Select all" }).click();
  await expect(bar(page)).toContainText("2 selected");
  await search.fill("proxy");
  await expect(bar(page)).toContainText("1 selected");
  // Who left the filter does not come back by itself.
  await search.fill("");
  await expect(bar(page)).toContainText("1 selected");
  await expect(pick(page, "proxy")).toBeChecked();
  await expect(pick(page, "old")).not.toBeChecked();
  // Nor does one that is gone.
  await list(0, [[103, "files", "running"]]);
  await expect(bar(page)).toContainText("0 selected");
});

test("one node refuses and the other goes on", async ({ page }) => {
  await two(page);
  await command(`refuse_post 1 ${BULK}/shutdown no such thing`);
  await page.getByRole("button", { name: "Select", exact: true }).click();
  await pick(page, "proxy").check();
  await pick(page, "db").check();
  await bar(page).getByRole("button", { name: "Shut down" }).click();
  await dialog(page).getByRole("button", { name: "Shut down" }).click();
  await expect(dialog(page).getByRole("alert")).toContainText(/node-b: .*no such thing/);
  await expect(dialog(page).getByRole("button", { name: "Shut down" })).toHaveCount(0);
  await dialog(page).getByRole("button", { name: "Close" }).click();
  await expect(row(page, "proxy").getByText("Shutting down")).toBeVisible();
  await expect(row(page, "db").getByText("running")).toBeVisible();
  // A node that is off is not turned on for this.
  await command("stop 1");
  await expect(row(page, "db").getByText("was running")).toBeVisible();
  await page.getByRole("button", { name: "Select", exact: true }).click();
  await pick(page, "db").check();
  await bar(page).getByRole("button", { name: "Start" }).click();
  await expect(dialog(page)).toContainText("Its node is not on.");
  await expect(dialog(page).getByRole("button", { name: "Start" })).toHaveCount(0);
});

test("many guests on a phone", async ({ page }) => {
  await page.setViewportSize({ width: 360, height: 740 });
  await two(page);
  await page.getByRole("button", { name: "Select", exact: true }).click();
  await pick(page, "proxy").check();
  expect(await overflow(page)).toBeLessThanOrEqual(0);
  // The navigation at the bottom does not cover it.
  await bar(page).getByRole("button", { name: "Hibernate" }).click({ trial: true });
  if (process.env.SHOTS) await page.screenshot({ path: `${process.env.SHOTS}/many-phone.png` });
  await bar(page).getByRole("button", { name: "Shut down" }).click();
  await expect(dialog(page)).toContainText("proxy");
});
