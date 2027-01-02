import { expect, type Page, test } from "@playwright/test";

import { add, command, info, layout, overflow, setUp, useServer, widget } from "./support.ts";

useServer();

/** One of the parts of a server: "CPU", "RAM", "Network". */
const part = (page: Page, node: string, name: string) =>
  widget(page, node).getByRole("group", { name, exact: true });
const charts = (page: Page, node: string) => widget(page, node).getByRole("img");

/** The first server that a test adds has this ID. */
const A = { kind: "server", node: 1 };
const B = { kind: "server", node: 2 };

async function openWith(page: Page, nodes: number, widgets: object[]): Promise<void> {
  await setUp(page);
  for (let i = 0; i < nodes; i++) await add(page, i, ["node-a", "node-b"][i]!);
  await layout(page, widgets);
  await page.getByRole("link", { name: "Dashboard" }).click();
}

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

test("the busiest guests are bars with their value, and open their page", async ({ page }) => {
  await setUp(page);
  const guest = (vmid: number, cpu: number, mem: number, status = "running") => ({ vmid, name: `guest-${vmid}`, status, cpu, mem, maxmem: 100, maxcpu: 2 });
  await command(`answer 0 /lxc ${JSON.stringify([guest(102, 0.2, 90), guest(103, 0.75, 10), guest(104, 0, 0, "stopped")])}`);
  await command("answer 0 /qemu []");
  await command(`answer 1 /lxc ${JSON.stringify([guest(102, 0.5, 50)])}`);
  await command("answer 1 /qemu []");
  await add(page, 0, "node-a");
  await add(page, 1, "node-b");
  await layout(page, [{ kind: "busiest" }]);
  await page.getByRole("link", { name: "Dashboard" }).click();
  await expect(widget(page, "Busiest by CPU")).toBeVisible();
  const rows = page.locator(".busiest").getByRole("listitem");
  await expect(rows).toHaveText([/guest-103node-a75\s?%/, /guest-102node-b50\s?%/, /guest-102node-a20\s?%/]);
  await page.getByRole("button", { name: "Edit", exact: true }).click();
  await page.getByRole("button", { name: /^Settings of/ }).click();
  await page.getByLabel("Order by").selectOption("RAM");
  await page.getByRole("dialog").getByRole("button", { name: "Apply" }).click();
  await page.getByRole("button", { name: "Save" }).click();
  await expect(widget(page, "Busiest by RAM")).toBeVisible();
  await expect(rows).toHaveText([/guest-102node-a90\s?%/, /guest-102node-b50\s?%/, /guest-103node-a10\s?%/]);
  expect(await overflow(page)).toBeLessThanOrEqual(0);
  await rows.first().getByRole("link").click();
  await expect(page.getByRole("heading", { name: "guest-102" })).toBeVisible();
});

test("a hidden page asks for nothing", async ({ page }) => {
  await page.clock.install();
  await openWith(page, 1, [A]);
  await expect(charts(page, "node-a").first()).toBeVisible();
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
  await page.getByRole("link", { name: "Nodes", exact: true }).click();
  await expect(page.getByText('--privs "Sys.PowerMgmt VM.Audit VM.')).toBeVisible();
});


test("a node shows its values together and greys them when it stops", async ({ page }) => {
  await openWith(page, 2, [A, B]);
  await expect(part(page, "node-a", "CPU").getByText("5%", { exact: true })).toBeVisible();
  await command("cpu 0 0.4");
  await expect(part(page, "node-a", "CPU").getByText("40%", { exact: true })).toBeVisible();
  await expect(part(page, "node-b", "CPU").getByText("5%", { exact: true })).toBeVisible();
  await expect(part(page, "node-a", "RAM").getByText(/^2 GiB of /)).toBeVisible();
  await expect(widget(page, "node-a").getByText("local-lvm")).toBeVisible();
  await expect(widget(page, "node-a").getByText("almost full")).toHaveCount(1);
  await expect(widget(page, "node-a").getByRole("link", { name: /^VMs and containers: \d+ of \d+ running$/ })).toBeVisible();

  await command("stop 0");
  const stopped = widget(page, "node-a");
  await expect(stopped.getByText("off", { exact: true })).toBeVisible();
  await expect(stopped.getByText(/^values of \d\d:\d\d/)).toBeVisible();
  await expect(charts(page, "node-a")).toHaveCount(0);
  await page.reload();
  await expect(part(page, "node-a", "CPU").getByText("40%", { exact: true })).toBeVisible();
  await expect(charts(page, "node-b").first()).toBeVisible();
});

test("a narrow widget keeps everything in its place", async ({ page }) => {
  const disks = Array.from({ length: 8 }, (_, i) => ({ storage: `storage-with-a-long-name-${i}`, type: "dir", content: "iso", active: 1, enabled: 1, used: i * 1e12, avail: 9e12, total: 2e13 }));
  await command(`answer 0 /storage ${JSON.stringify(disks)}`);
  await openWith(page, 1, [
    ...["lines", "rings"].flatMap((style, i) => [3, 4, 5].map((w, j) => ({ ...A, style, w, h: 4, x: [0, 3, 7][j], y: 4 * i, title: `${style} ${w}` }))),
  ]);
  await expect(page.locator(".plot svg")).toHaveCount(12);
  for (const width of [1500, 1100, 900, 821, 760, 700, 360]) {
    await page.setViewportSize({ width, height: 900 });
    const wrong = await page.evaluate(() => [...document.querySelectorAll<HTMLElement>(".widget")].flatMap((widget) => {
      const name = widget.querySelector("h2")!.textContent;
      const box = (selector: string) => [...widget.querySelectorAll(selector)].map((element) => element.getBoundingClientRect());
      const content = widget.querySelector(".content")!;
      const disks = box(".disks")[0]!;
      const foot = box(".host-foot")[0]!;
      const places = box(".tile, .numbers, .host-main");
      return [
        content.scrollWidth > content.clientWidth && `${name}: ${content.scrollWidth} in ${content.clientWidth}`,
        places.some((place) => place.bottom > foot.top + 1) && `${name}: the foot is over the values`,
        disks.height < 60 && `${name}: the disks are ${disks.height} tall`,
        box(".host-main .hint, .host-main .value").some((text) => text.right > content.getBoundingClientRect().right + 1) && `${name}: a text goes out`,
      ].filter(Boolean);
    }));
    expect(wrong, String(width)).toEqual([]);
    if (process.env.SHOTS) await page.screenshot({ path: `${process.env.SHOTS}/narrow-${width}.png`, fullPage: true });
  }
});

test("a node is drawn as tiles, unless the options ask for rings", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 1100 });
  await openWith(page, 1, [
    { ...A, w: 12 }, { ...A, w: 6, style: "lines", title: "lines" }, { ...A, w: 12, style: "rings", title: "rings" },
  ]);
  // Rings have one chart for CPU and RAM. As tiles each of the three values has its own.
  await expect(charts(page, "node-a")).toHaveCount(3);
  await expect(charts(page, "lines")).toHaveCount(3);
  // What is out of sight asks for nothing.
  await widget(page, "rings").scrollIntoViewIfNeeded();
  await expect(charts(page, "rings")).toHaveCount(1);
  await page.setViewportSize({ width: 600, height: 1100 });
  expect(await overflow(page)).toBe(0);
});

test("switches choose what a node shows", async ({ page }) => {
  await openWith(page, 1, [A]);
  await expect(part(page, "node-a", "Network")).toBeVisible();
  await page.getByRole("button", { name: "Edit", exact: true }).click();
  await page.getByRole("button", { name: "Settings of node-a" }).click();
  const dialog = page.getByRole("dialog");
  for (const name of ["Network", "Disks", "Updates", "Proxmox version"]) await dialog.getByRole("switch", { name }).uncheck();
  await dialog.getByLabel("Drawing").selectOption("Rings and one chart");
  await dialog.getByRole("button", { name: "Apply" }).click();
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await page.reload();
  await expect(part(page, "node-a", "RAM")).toBeVisible();
  await expect(part(page, "node-a", "Network")).toHaveCount(0);
  for (const text of ["local-lvm", "no updates", /^Proxmox VE \d/]) await expect(widget(page, "node-a").getByText(text)).toBeHidden();
  await page.getByRole("button", { name: "Edit", exact: true }).click();
  await page.getByRole("button", { name: "Settings of node-a" }).click();
  await expect(dialog.getByRole("switch", { name: "Network" })).not.toBeChecked();
  await expect(dialog.getByRole("switch", { name: "CPU" })).toBeChecked();
});

test("charts can be read with the pointer and the keys", async ({ page }) => {
  await openWith(page, 1, [{ ...A, h: 5 }]);
  const network = widget(page, "node-a").getByRole("img", { name: /in, out/ });
  await page.setViewportSize({ width: 690, height: 900 });
  await expect(network).toBeVisible();
  const tip = part(page, "node-a", "Network").getByRole("status");
  await network.hover();
  await expect(tip).toContainText("KiB/s");
  await page.mouse.move(0, 0);
  await expect(tip).toBeEmpty();
  await network.focus();
  await network.press("ArrowLeft");
  await expect(tip).toContainText("out");
});

const LINES = { ...A, style: "lines" };
const details = (page: Page, name: string) => page.getByRole("dialog", { name, exact: true });

test("a click on a chart opens its details", async ({ page }) => {
  await openWith(page, 1, [LINES]);
  await widget(page, "node-a").getByRole("img", { name: /CPU/ }).click();
  const cpu = details(page, "CPU of node-a");
  await expect(cpu.getByRole("group", { name: "CPU" }).getByText("5%", { exact: true })).toBeVisible();
  for (const text of ["0%", "25%", "50%", "75%", "100%"]) await expect(cpu.locator(".scale").getByText(text, { exact: true })).toBeVisible();
  expect(await cpu.locator(".times span").count()).toBeGreaterThan(2);
  await expect(cpu.getByRole("radio", { name: "Hour" })).toBeChecked();
  const asked = page.waitForRequest((request) => request.url().includes("range=week"));
  await cpu.getByRole("radio", { name: "Week" }).check();
  await asked;
  await command("cpu 0 0.4");
  await expect(cpu.getByText("40%", { exact: true })).toBeVisible();
  await cpu.getByRole("button", { name: "Show as table" }).click();
  await expect(cpu.getByRole("row").first()).toContainText("TimeCPU");
  await expect(cpu.getByRole("img")).toHaveCount(0);
  await cpu.getByRole("button", { name: "Close" }).click();
  await expect(cpu).toHaveCount(0);
  // The widget has kept its own period.
  await expect(widget(page, "node-a").getByText("Last hour")).toBeVisible();
});

test("the details of the RAM count bytes, and those of the network have no ring", async ({ page }) => {
  await openWith(page, 1, [LINES]);
  const opener = widget(page, "node-a").getByRole("button", { name: "RAM", exact: true });
  await opener.press("Enter");
  const memory = details(page, "RAM of node-a");
  await expect(memory.getByText(/^2 GiB of /)).toBeVisible();
  await expect(memory.locator(".scale")).toContainText("GiB");
  if (process.env.SHOTS) await page.screenshot({ path: `${process.env.SHOTS}/details-memory.png` });
  await page.keyboard.press("Escape");
  await expect(opener).toBeFocused();
  await widget(page, "node-a").getByRole("img", { name: /in, out/ }).press("Enter");
  const network = details(page, "Network of node-a");
  await expect(network.getByText(/\/s in$/)).toBeVisible();
  await expect(network.locator(".ring")).toHaveCount(0);
  await expect(network.getByRole("img")).toBeVisible();
  if (process.env.SHOTS) await page.screenshot({ path: `${process.env.SHOTS}/details-network.png` });
});

test("the chart of CPU and RAM together has the details of both", async ({ page }) => {
  await openWith(page, 1, [{ ...A, style: "rings" }]);
  await charts(page, "node-a").first().click();
  const both = details(page, "CPU and RAM of node-a");
  await expect(both.locator(".ring")).toHaveCount(2);
  await page.keyboard.press("Escape");
  await part(page, "node-a", "RAM").getByText(/^2 GiB of /).click();
  await expect(details(page, "RAM of node-a")).toBeVisible();
});

test("the details of a node that stops keep its last values", async ({ page }) => {
  await openWith(page, 1, [LINES]);
  await charts(page, "node-a").first().click();
  const cpu = details(page, "CPU of node-a");
  await expect(cpu.getByRole("img")).toBeVisible();
  await command("stop 0");
  await expect(cpu.getByText("The history cannot be read while the node is not on.")).toBeVisible();
  await expect(cpu.getByText(/^values of \d\d:\d\d/)).toBeVisible();
  await expect(cpu.getByText("5%", { exact: true })).toBeVisible();
  await expect(cpu.getByRole("img")).toHaveCount(0);
  await command("resume 0");
  await expect(cpu.getByRole("img")).toBeVisible();
});

test("a slow period does not replace the one chosen after it", async ({ page }) => {
  await openWith(page, 1, [LINES]);
  await charts(page, "node-a").first().click();
  const cpu = details(page, "CPU of node-a");
  await expect(cpu.getByRole("img")).toBeVisible();
  let answer = () => {};
  await page.route("**/history?range=year", async (route) => {
    await new Promise<void>((done) => (answer = done));
    await route.fulfill({ json: [] });
  });
  const slow = page.waitForRequest("**/history?range=year");
  await cpu.getByRole("radio", { name: "Year" }).check();
  await slow;
  await cpu.getByRole("radio", { name: "Day" }).check();
  await expect(cpu.getByRole("img")).toBeVisible();
  const late = page.waitForResponse("**/history?range=year");
  answer();
  await late;
  await page.waitForTimeout(100);
  await expect(cpu.getByRole("img")).toBeVisible();
});

test("the details fit on a phone", async ({ page }) => {
  await page.setViewportSize({ width: 360, height: 740 });
  await openWith(page, 1, [LINES]);
  await charts(page, "node-a").first().click();
  const cpu = page.getByRole("dialog");
  await expect(cpu.getByRole("img")).toBeVisible();
  if (process.env.SHOTS) await page.screenshot({ path: `${process.env.SHOTS}/details-phone.png` });
  const boxes = await cpu.locator(".times span:visible").evaluateAll((all) => all.map((one) => one.getBoundingClientRect().toJSON()));
  expect(boxes.length).toBeGreaterThan(1);
  for (let i = 1; i < boxes.length; i++) expect(boxes[i].left).toBeGreaterThan(boxes[i - 1].right);
  // Letters are wider with the fonts of some systems, and words are longer in Italian.
  await cpu.locator(".spans").evaluate((one) => {
    one.style.fontFamily = "DejaVu Sans, sans-serif";
    ["Ora", "Giorno", "Settimana", "Mese", "Anno"].forEach((word, i) => (one.querySelectorAll("label span")[i].textContent = word));
  });
  const tops = await cpu.getByRole("radio").evaluateAll((all) => all.map((one) => one.getBoundingClientRect().top));
  expect(new Set(tops).size).toBe(1);
  expect(await cpu.evaluate((one) => one.scrollWidth - one.clientWidth)).toBe(0);
  expect(await overflow(page)).toBe(0);
});

test("one widget can show every node", async ({ page }) => {
  await openWith(page, 2, [{ kind: "server", h: 8 }]);
  const all = widget(page, "Nodes");
  for (const name of ["node-a", "node-b"]) {
    const one = all.getByRole("group", { name, exact: true });
    await expect(one.getByRole("heading", { name })).toBeVisible();
    await expect(one.getByRole("link", { name, exact: true })).toHaveAttribute("href", "#/nodes");
    await expect(one.getByRole("img").first()).toBeVisible();
  }
});

test("a slow node does not stop the others", async ({ page }) => {
  await setUp(page);
  await command("hang 0 /rrddata");
  await add(page, 0, "node-a");
  await add(page, 1, "node-b");
  await layout(page, [A, B]);
  await page.goto(info.url);
  await expect(charts(page, "node-b").first()).toBeVisible();
  await expect(part(page, "node-a", "CPU").getByText("5%", { exact: true })).toBeVisible();
});

test("values fit on a phone", async ({ page }) => {
  await page.setViewportSize({ width: 360, height: 740 });
  await openWith(page, 2, [A, { ...B, style: "rings" }, { kind: "server" }, { kind: "guests" }]);
  await expect(charts(page, "node-a").first()).toBeVisible();
  await widget(page, "node-b").getByText("CPU").first().evaluate((one) => one.scrollIntoView());
  await expect(charts(page, "node-b").first()).toBeVisible();
  expect(await overflow(page)).toBe(0);
  const wide = await page.locator(".content").evaluateAll((all) =>
    all.filter((element) => element.scrollWidth > element.clientWidth).length,
  );
  expect(wide).toBe(0);
});

test("a disk list that never came is not an empty one", async ({ page }) => {
  await setUp(page);
  await command("answer 0 /storage {}");
  await add(page, 0, "node-a");
  await layout(page, [A]);
  await page.getByRole("link", { name: "Dashboard" }).click();
  await expect(widget(page, "node-a").getByText("System disk")).toBeVisible();
  await expect(widget(page, "node-a").getByText("no data on the storages yet")).toBeVisible();
});

test("the chart comes as soon as the only node is on", async ({ page }) => {
  await openWith(page, 1, [A]);
  await command("stop 0");
  await expect(widget(page, "node-a").getByText("off", { exact: true })).toBeVisible();
  await page.reload();
  await expect(widget(page, "node-a").getByText("off", { exact: true })).toBeVisible();
  await expect(charts(page, "node-a")).toHaveCount(0);
  await command("resume 0");
  await expect(charts(page, "node-a").first()).toBeVisible();
});

test("a chart that could not be updated says so", async ({ page }) => {
  await page.clock.install();
  await openWith(page, 1, [A]);
  await expect(charts(page, "node-a").first()).toBeVisible();
  await page.route("**/history?*", (route) => route.abort());
  await page.clock.runFor(61_000);
  await expect(widget(page, "node-a").getByText(/^Not updated: /).first()).toBeVisible();
  await expect(charts(page, "node-a").first()).toBeVisible();
});
