import { expect, type Page, test } from "@playwright/test";

import { add, card, choose, layout, setUp, useServer, widget } from "./support.ts";

useServer();

async function put(page: Page, node: string, group: string): Promise<void> {
  await choose(page, card(page, node), "Edit");
  const dialog = page.getByRole("dialog");
  await dialog.getByLabel("Group").fill(group);
  await dialog.getByRole("button", { name: "Save" }).click();
  await expect(dialog).toBeHidden();
}

test("the nodes page has a title for each group", async ({ page }) => {
  await setUp(page);
  await add(page, 0, "node-a");
  await add(page, 1, "node-b");
  await page.getByRole("link", { name: "Nodes", exact: true }).click();
  await expect(card(page, "node-a")).toBeVisible();
  await expect(page.getByText("Without a group")).toHaveCount(0);
  await put(page, "node-b", "Attic");
  await expect(page.locator(".card-group > h2")).toHaveText(["Attic", "Without a group"]);
  await expect(page.getByRole("region", { name: "Attic" }).getByRole("article")).toHaveCount(1);
  await expect(page.getByRole("region", { name: "Without a group" }).getByRole("article", { name: "node-a" })).toBeVisible();
  // The form offers the groups there are.
  await choose(page, card(page, "node-a"), "Edit");
  await expect(page.locator("dialog datalist option")).toHaveAttribute("value", "Attic");
  await page.getByRole("dialog").getByRole("button", { name: "Cancel" }).click();
  await put(page, "node-a", "<b>Cellar");
  await expect(page.locator(".card-group > h2")).toHaveText(["<b>Cellar", "Attic"]);
  await put(page, "node-a", "");
  await put(page, "node-b", "");
  await expect(page.locator(".card-group > h2")).toHaveCount(0);
  await expect(page.getByRole("article")).toHaveCount(2);
});

test("lists and widgets can be of a group", async ({ page }) => {
  await setUp(page);
  await add(page, 0, "node-a");
  await add(page, 1, "node-b");
  await page.getByRole("link", { name: "Nodes", exact: true }).click();
  await put(page, "node-b", "Attic");
  await page.getByRole("link", { name: "VMs and containers", exact: true }).click();
  await page.getByRole("button", { name: "Filters" }).click();
  const filter = page.getByRole("search").getByLabel("Node", { exact: true });
  await filter.selectOption({ label: "Attic" });
  await expect(page).toHaveURL(/group=Attic/);
  await expect(page.getByRole("region", { name: "node-b" })).toBeVisible();
  await expect(page.getByRole("region", { name: "node-a" })).toHaveCount(0);
  await filter.selectOption({ label: "node-a" });
  await expect(page).not.toHaveURL(/group=/);
  await expect(page.getByRole("region", { name: "node-a" })).toBeVisible();

  await layout(page, [{ kind: "guests" }]);
  await page.getByRole("link", { name: "Dashboard" }).click();
  await page.getByRole("button", { name: "Edit", exact: true }).click();
  await page.getByRole("button", { name: /^Settings of/ }).click();
  const dialog = page.getByRole("dialog");
  await dialog.getByLabel("Node", { exact: true }).selectOption({ label: "Attic" });
  await dialog.getByRole("button", { name: "Apply" }).click();
  await page.getByRole("button", { name: "Save", exact: true }).click();
  const guests = widget(page, "VMs and containers: Attic");
  await expect(guests.getByRole("listitem").first()).toBeVisible();
  await expect(guests.getByText("node-a")).toHaveCount(0);
  await page.reload();
  await expect(guests).toBeVisible();

  // The last node leaves the group, so there is no group.
  await page.getByRole("link", { name: "Nodes", exact: true }).click();
  await put(page, "node-b", "");
  await page.getByRole("link", { name: "Dashboard" }).click();
  await expect(page.getByText("This group has no nodes")).toBeVisible();
  await page.goto(page.url().replace(/#.*/, "#/guests?group=Attic"));
  await expect(filter).toHaveValue("g:Attic");
});
