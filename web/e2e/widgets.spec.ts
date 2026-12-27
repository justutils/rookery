import { expect, type Page, test } from "@playwright/test";

import { add, command, info, layout, overflow, setUp, useServer, widget } from "./support.ts";

useServer();

const row = (page: Page, name: string, node: string) =>
  widget(page, name).getByRole("group", { name: node, exact: true });

async function openWith(page: Page, nodes: number, widgets: object[]): Promise<void> {
  await setUp(page);
  for (let i = 0; i < nodes; i++) await add(page, i, ["node-a", "node-b"][i]!);
  await layout(page, widgets);
  await page.getByRole("link", { name: "Dashboard" }).click();
}

test("values follow the node and stay grey when it stops", async ({ page }) => {
  await openWith(page, 2, [{ kind: "cpu" }, { kind: "cpu", total: true }, { kind: "memory" }]);
  await expect(row(page, "CPU", "node-a").getByText("5%", { exact: true })).toBeVisible();
  await command("cpu 0 0.4");
  await expect(row(page, "CPU", "node-a").getByText("40%", { exact: true })).toBeVisible();
  await expect(widget(page, "CPU: total").getByText("2 of 2 servers")).toBeVisible();
  await expect(row(page, "RAM", "node-a").getByText("2 GiB", { exact: true })).toBeVisible();

  await command("stop 0");
  const stopped = row(page, "CPU", "node-a");
  await expect(stopped.getByText("off", { exact: true })).toBeVisible();
  await expect(stopped.getByText(/^last: 40%, \d\d:\d\d/)).toBeVisible();
  await expect(widget(page, "CPU: total").getByText("1 of 2 servers")).toBeVisible();
  await page.reload();
  await expect(stopped.getByText(/^last: 40%, /)).toBeVisible();
  await command("stop 1");
  await expect(widget(page, "CPU: total").getByText("off", { exact: true })).toBeVisible();
});

test("charts can be read with the pointer, the keys and as a table", async ({ page }) => {
  await openWith(page, 1, [{ kind: "network", h: 5 }]);
  const chart = widget(page, "Network").getByRole("img");
  await expect(chart).toBeVisible();
  await chart.hover();
  await expect(widget(page, "Network").getByRole("status")).toContainText("KiB/s");
  await page.mouse.move(0, 0);
  await expect(widget(page, "Network").getByRole("status")).toBeEmpty();
  await chart.focus();
  await chart.press("ArrowLeft");
  await expect(widget(page, "Network").getByRole("status")).toContainText("out");
  await widget(page, "Network").getByRole("button", { name: "Show as table" }).click();
  const rows = widget(page, "Network").getByRole("row");
  expect(await rows.count()).toBeGreaterThan(10);
  await expect(rows.first()).toContainText("Time");
});

test("disks say when they are almost full", async ({ page }) => {
  await openWith(page, 1, [{ kind: "disk" }]);
  const disks = widget(page, "Disks");
  await expect(disks.getByText("local-lvm")).toBeVisible();
  await expect(disks.getByText("almost full")).toHaveCount(1);
  await command("answer 0 /storage []");
  await expect(disks.getByText("System disk")).toBeVisible();
});

test("guests are listed as text", async ({ page }) => {
  page.on("dialog", () => expect(true, "script ran").toBe(false));
  const name = "<img src=x onerror=alert(1)>";
  await setUp(page);
  await command(`answer 0 /qemu [{"vmid":101,"name":"${name}","status":"running"}]`);
  await add(page, 0, "node-a");
  await layout(page, [{ kind: "guests" }]);
  await page.getByRole("link", { name: "Dashboard" }).click();
  await expect(widget(page, "VMs and containers").getByText(name)).toBeVisible();
  await expect(widget(page, "VMs and containers").getByText("running").first()).toBeVisible();
  await expect(widget(page, "VMs and containers").locator("img")).toHaveCount(0);
});

test("a hidden page asks for nothing", async ({ page }) => {
  await page.clock.install();
  await openWith(page, 1, [{ kind: "cpu" }]);
  await expect(widget(page, "CPU").getByRole("img")).toBeVisible();
  let asked = 0;
  page.on("request", (request) => {
    if (request.url().includes("/history")) asked++;
  });
  const show = (state: string) =>
    page.evaluate((value) => {
      Object.defineProperty(document, "visibilityState", { value, configurable: true });
      document.dispatchEvent(new Event("visibilitychange"));
    }, state);
  await show("hidden");
  await page.clock.fastForward(600_000);
  expect(asked).toBe(0);
  await show("visible");
  await expect.poll(() => asked).toBe(1);
});

test("a slow node does not stop the others", async ({ page }) => {
  await setUp(page);
  await command("hang 0 /rrddata");
  await add(page, 0, "node-a");
  await add(page, 1, "node-b");
  await layout(page, [{ kind: "cpu" }]);
  await page.goto(info.url);
  await expect(row(page, "CPU", "node-b").getByRole("img")).toBeVisible();
  await expect(row(page, "CPU", "node-a").getByText("5%", { exact: true })).toBeVisible();
});

test("values fit on a phone", async ({ page }) => {
  await page.setViewportSize({ width: 360, height: 740 });
  await openWith(page, 2, [
    { kind: "cpu" }, { kind: "memory", total: true }, { kind: "network" }, { kind: "disk" }, { kind: "guests" },
  ]);
  await expect(widget(page, "CPU").getByRole("img").first()).toBeVisible();
  expect(await overflow(page)).toBe(0);
  const wide = await page.locator(".content").evaluateAll((all) =>
    all.filter((element) => element.scrollWidth > element.clientWidth).length,
  );
  expect(wide).toBe(0);
});

test("a disk list that never came is not a missing one", async ({ page }) => {
  await setUp(page);
  await command("answer 0 /storage {}");
  await add(page, 0, "node-a");
  await layout(page, [{ kind: "disk" }, { kind: "guests" }]);
  await page.getByRole("link", { name: "Dashboard" }).click();
  await expect(widget(page, "VMs and containers").getByText("guest-101")).toBeVisible();
  await expect(widget(page, "Disks").getByText("no data yet")).toBeVisible();
  await expect(widget(page, "Disks").getByText("System disk")).toHaveCount(0);
});

test("guests that the token cannot see are not missing", async ({ page }) => {
  await setUp(page);
  await add(page, 0, "node-a");
  await command('answer 0 //access/permissions {"/":{"Sys.Audit":1,"Sys.Syslog":1,"Datastore.Audit":1}}');
  await command("answer 0 /qemu []");
  await command("answer 0 /lxc []");
  await layout(page, [{ kind: "guests" }]);
  await page.getByRole("link", { name: "Dashboard" }).click();
  const guests = widget(page, "VMs and containers");
  await expect(guests.getByText('--privs "VM.Audit"')).toBeVisible();
  await expect(guests.getByText("No VMs or containers")).toHaveCount(0);
  await page.getByRole("link", { name: "Servers" }).click();
  await expect(page.getByText('--privs "Sys.PowerMgmt VM.Audit VM.')).toBeVisible();
});

test("the chart comes as soon as the only server is on", async ({ page }) => {
  await openWith(page, 1, [{ kind: "cpu" }]);
  await command("stop 0");
  await expect(row(page, "CPU", "node-a").getByText("off", { exact: true })).toBeVisible();
  await page.reload();
  await expect(row(page, "CPU", "node-a").getByText("off", { exact: true })).toBeVisible();
  await expect(widget(page, "CPU").getByRole("img")).toHaveCount(0);
  await command("resume 0");
  await expect(widget(page, "CPU").getByRole("img")).toBeVisible();
});

test("a chart that could not be updated says so", async ({ page }) => {
  await page.clock.install();
  await openWith(page, 1, [{ kind: "cpu" }, { kind: "cpu", total: true }]);
  await expect(widget(page, "CPU").getByRole("img")).toBeVisible();
  await page.route("**/history?*", (route) => route.abort());
  await page.clock.runFor(61_000);
  await expect(widget(page, "CPU").getByText(/^Not updated: /)).toBeVisible();
  await expect(widget(page, "CPU").getByRole("img")).toBeVisible();
  await expect(widget(page, "CPU: total").getByText(/^Not updated: node-a: /)).toBeVisible();
});
