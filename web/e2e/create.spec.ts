import { expect, type Page, test } from "@playwright/test";

import { add, command, info, overflow, setUp, useServer } from "./support.ts";

useServer();

const UPID = "UPID:node-a:0000000A:00000001:6B49D200:create:103:user@pve!panel:";
const TASK = `/tasks/${UPID}/status`;
const running = () => command(`answer 0 ${TASK} {"status":"running"}`);
const ended = (text = "OK") => command(`answer 0 ${TASK} ${JSON.stringify({ status: "stopped", exitstatus: text })}`);

async function open(page: Page, before: string[] = []): Promise<void> {
  await setUp(page);
  // The samples have a template whose configuration is not there.
  await command('answer 0 /qemu [{"vmid":101,"name":"guest-101","status":"running"}]');
  for (const one of before) await command(one);
  await running();
  await add(page, 0, "node-a");
  await page.getByRole("link", { name: /^VMs and containers/ }).first().click();
  await expect(page.getByRole("link", { name: "guest-102" })).toBeVisible();
  await page.getByRole("link", { name: "New", exact: true }).click();
  await expect(card(page).getByLabel("ID", { exact: true })).toHaveValue("103");
}

const card = (page: Page) => page.getByRole("region", { name: "New VM or container" });
const create = (page: Page) => card(page).getByRole("button", { name: "Create" }).click();
const shot = async (page: Page, name: string) => {
  if (process.env.SHOTS) await page.screenshot({ path: `${process.env.SHOTS}/${name}.png`, fullPage: true });
};

test("a container is created and followed", async ({ page }) => {
  await open(page, [`accept 0 /lxc ${UPID}`]);
  await card(page).getByLabel("Name").fill("web");
  await create(page);
  // Nobody could log in.
  await expect(card(page).getByRole("alert")).toContainText("Enter a password or an SSH key");
  await expect(card(page).getByLabel("Password of root")).toBeFocused();
  await card(page).getByLabel("Password of root").fill("12345");
  await card(page).getByLabel("Repeat the password").fill("12345");
  await card(page).getByLabel("IPv4 address", { exact: true }).selectOption("Fixed");
  await card(page).getByLabel("IPv4: address").fill("192.0.2.21/24");
  await card(page).getByLabel("IPv4: gateway").fill("198.51.100.1");
  await expect(card(page)).toContainText("another network than the address");
  await card(page).getByLabel("IPv4: gateway").fill("192.0.2.1");
  await card(page).getByLabel("Disk in GiB").fill("9999");
  await expect(card(page)).toContainText("larger than the free space");
  await card(page).getByLabel("Disk in GiB").fill("8");
  await card(page).getByText("Advanced").click();
  await expect(card(page).getByLabel(/^Nesting/)).toBeChecked();
  await shot(page, "create-container");
  const sent = page.waitForRequest((request) => request.method() === "POST" && request.url().endsWith("/guests"));
  await create(page);
  expect((await sent).postDataJSON()).toEqual({
    type: "container", vmid: 103, name: "web", template: "local:vztmpl/debian-13-standard_13.1-2_amd64.tar.zst",
    password: "12345", ssh_keys: "", storage: "local-lvm", disk_gib: 8, cores: 1, memory: 512, swap: 512,
    net: { bridge: "vmbr0", v4: { type: "static", address: "192.0.2.21/24", gateway: "192.0.2.1" }, v6: { type: "none" } },
    start_at_boot: false, start: true, nesting: true, privileged: false, devices: [], features: [],
  });
  await expect(page.getByRole("heading", { name: "web" })).toBeVisible();
  await expect(page.getByText("Creating", { exact: true })).toBeVisible();
  await command('answer 0 /lxc [{"vmid":103,"name":"web","status":"running","uptime":5}]');
  await ended();
  await expect(page.getByRole("region", { name: "State and use" })).toContainText("103");
  await expect(page.getByText("Creating", { exact: true })).toBeHidden();
});

test("a creation that fails says why", async ({ page }) => {
  await open(page, [`accept 0 /lxc ${UPID}`]);
  await card(page).getByLabel("Name").fill("web");
  await card(page).getByLabel("Public SSH keys").fill("ssh-ed25519 AAAAC3 me@example");
  await create(page);
  await ended("no <b>space</b> left");
  await expect(page.getByRole("alert")).toContainText("Creating: failed. no <b>space</b> left");
  await page.getByRole("button", { name: "Dismiss" }).click();
  await expect(page.getByText("does not exist any more")).toBeVisible();
});

test("a creation that fails is told in the list too", async ({ page }) => {
  await open(page, [`accept 0 /lxc ${UPID}`]);
  await card(page).getByLabel("Name").fill("web");
  await card(page).getByLabel("Public SSH keys").fill("ssh-ed25519 AAAAC3 me@example");
  await create(page);
  await expect(page.getByText("Creating", { exact: true })).toBeVisible();
  await page.getByRole("link", { name: /^VMs and containers/ }).first().click();
  const told = page.getByRole("region", { name: "web" });
  await expect(told).toContainText("Creating");
  await ended("no space left");
  await expect(told.getByRole("alert")).toContainText("Creating: failed. no space left");
  await shot(page, "list-failed");
  await told.getByRole("button", { name: "Dismiss" }).click();
  await expect(told).toBeHidden();
});

test("a VM is created from an ISO", async ({ page }) => {
  await open(page, [`accept 0 /qemu ${UPID}`]);
  await card(page).getByLabel("VM from an ISO").check();
  // What was typed for one kind stays for the other.
  await expect(card(page).getByLabel("ID", { exact: true })).toHaveValue("103");
  await card(page).getByLabel("Name").fill("desk");
  await shot(page, "create-vm");
  const sent = page.waitForRequest((request) => request.method() === "POST" && request.url().endsWith("/guests"));
  await create(page);
  expect((await sent).postDataJSON()).toMatchObject({
    type: "vm", iso: "local:iso/debian-13.1.0-amd64-netinst.iso", os: "linux", bridge: "vmbr0", uefi: false,
  });
  await expect(page.getByText("Creating", { exact: true })).toBeVisible();
});

const TEMPLATES = [
  'answer 0 /qemu [{"vmid":900,"name":"cloud","status":"stopped","template":1},{"vmid":901,"name":"plain","status":"stopped","template":1}]',
  'answer 0 /qemu/900/config {"boot":"order=scsi0","ide2":"local-lvm:vm-900-cloudinit,media=cdrom","scsi0":"local-lvm:base-900-disk-0,size=3G"}',
  'answer 0 /qemu/901/config {"boot":"order=scsi0","scsi0":"local-lvm:base-901-disk-0,size=8G"}',
];

test("a VM is cloned with its user and address", async ({ page }) => {
  await open(page, [...TEMPLATES, `accept 0 /qemu/900/clone ${UPID}`]);
  await card(page).getByLabel("VM from a template").check();
  await card(page).getByLabel("Name").fill("copy");
  await expect(card(page)).toContainText("It has 3G now.");
  await card(page).getByLabel("GiB to add to the disk").fill("5");
  await card(page).getByLabel("User").fill("admin");
  await card(page).getByLabel("IPv4 address", { exact: true }).selectOption("From the network, DHCP");
  await shot(page, "create-clone");
  const sent = page.waitForRequest((request) => request.method() === "POST" && request.url().endsWith("/guests"));
  await create(page);
  expect((await sent).postDataJSON()).toEqual({
    type: "clone", vmid: 103, name: "copy", template: 900, grow: { disk: "scsi0", gib: 5 },
    cloud: { user: "admin", ssh_keys: "", v4: { type: "dhcp" }, v6: { type: "none" } }, start_at_boot: false, start: true,
  });
  await expect(page.getByText("Creating from a template", { exact: true })).toBeVisible();
});

test("a template without cloud-init has no user to set", async ({ page }) => {
  await open(page, [...TEMPLATES, `accept 0 /qemu/901/clone ${UPID}`]);
  await card(page).getByLabel("VM from a template").check();
  await expect(card(page).getByLabel("User")).toBeVisible();
  await card(page).getByLabel("User").fill("bad user");
  await card(page).getByLabel("Template", { exact: true }).selectOption("plain, 901");
  await expect(card(page).getByLabel("User")).toBeHidden();
  await card(page).getByLabel("Name").fill("copy");
  const sent = page.waitForRequest((request) => request.method() === "POST" && request.url().endsWith("/guests"));
  await create(page);
  expect((await sent).postDataJSON()).not.toHaveProperty("cloud");
});

test("a template is downloaded and then chosen", async ({ page }) => {
  await open(page, ["answer 0 /storage/local/content?content=vztmpl []", `accept 0 /aplinfo ${UPID}`]);
  await expect(card(page)).toContainText("no container templates yet");
  await card(page).getByLabel("Name").fill("web");
  await card(page).getByRole("button", { name: "Download a template" }).click();
  const dialog = page.getByRole("dialog");
  await dialog.getByLabel("Template").selectOption("Debian 13 Trixie (standard)");
  await dialog.getByRole("button", { name: "Download" }).click();
  await expect(card(page)).toContainText("Downloading debian-13-standard");
  const file = "debian-13-standard_13.1-2_amd64.tar.zst";
  await command(`answer 0 /storage/local/content?content=vztmpl [{"volid":"local:vztmpl/${file}","size":1}]`);
  await ended();
  await expect(card(page)).toContainText(`${file} is ready.`);
  await expect(card(page).getByLabel("Template", { exact: true })).toHaveValue(`local:vztmpl/${file}`);
  await expect(card(page).getByLabel("Name")).toHaveValue("web");
});

test("what the node lacks is said", async ({ page }) => {
  await open(page, [
    "answer 0 /storage/local/content?content=iso []",
    "answer 0 /network []",
  ]);
  // Without them from the start, adding the server would stop to say it.
  await command(
    'answer 0 //access/permissions {"/":{"Sys.Audit":1,"VM.Audit":1,"Datastore.Audit":1,"VM.Allocate":1,"Datastore.AllocateSpace":1}}',
  );
  await card(page).getByLabel("VM from an ISO").check();
  await expect(card(page)).toContainText("Add one in Proxmox");
  await page.getByRole("link", { name: "Nodes", exact: true }).click();
  await expect(page.getByRole("article")).toContainText("SDN.Use");
  await page.goBack();
  await card(page).getByLabel("VM from an ISO").check();
  await expect(card(page)).toContainText("The token cannot see the networks of this node.");
  await expect(card(page).getByText(/SDN\.Use/).first()).toBeVisible();
  await card(page).getByLabel("VM from a template").check();
  await expect(card(page)).toContainText("no VM templates");
});

test("the form fits a phone", async ({ page }) => {
  await page.setViewportSize({ width: 360, height: 800 });
  await open(page, TEMPLATES);
  for (const kind of ["Container", "VM from an ISO", "VM from a template"]) {
    await card(page).getByRole("radio", { name: kind }).check();
    expect(await overflow(page), kind).toBeLessThanOrEqual(0);
  }
  await shot(page, "create-phone");
});

test("without a node that is on there is nothing to fill in", async ({ page }) => {
  await setUp(page);
  await command("stop 0");
  await page.goto(`${info.url}/#/new`);
  await expect(page.getByText("No node is on.")).toBeVisible();
  await expect(card(page)).toBeHidden();
});
