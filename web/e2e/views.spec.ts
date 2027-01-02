import { expect, type Page, test } from "@playwright/test";

import { add, choose, overflow, setUp, useServer } from "./support.ts";

useServer();

const HTML = "<img src=x onerror=alert(1)>";
const views = (page: Page) => page.getByRole("navigation", { name: "Saved views" });
const dialog = (page: Page) => page.getByRole("dialog");

async function save(page: Page, name: string): Promise<void> {
  await views(page).getByRole("button", { name: "Save this view" }).click();
  await dialog(page).getByLabel("Name").fill(name);
  await dialog(page).getByRole("button", { name: "Save" }).click();
  await expect(dialog(page)).toBeHidden();
}

test("the filters of the guests become a view", async ({ page, context }) => {
  page.on("dialog", () => expect(true, "script ran").toBe(false));
  await setUp(page);
  await add(page, 0, "node-a");
  await page.getByRole("link", { name: "VMs and containers", exact: true }).click();
  await expect(views(page)).toBeHidden();
  const search = page.getByRole("searchbox");
  await search.fill(HTML);
  await save(page, HTML);
  const link = views(page).getByRole("link", { name: HTML });
  await expect(link).toHaveAttribute("aria-current", "true");
  await expect(views(page).getByRole("button", { name: "Save this view" })).toBeHidden();

  // Another device has it at once.
  const other = await context.newPage();
  await other.goto(page.url().replace(/#.*/, "#/guests"));
  await expect(views(other).getByRole("link", { name: HTML })).not.toHaveAttribute("aria-current");
  await views(other).getByRole("link", { name: HTML }).click();
  await expect(other.getByRole("searchbox")).toHaveValue(HTML);

  // The same name is refused, and the dialog stays.
  await search.fill("proxy");
  await views(page).getByRole("button", { name: "Save this view" }).click();
  await dialog(page).getByLabel("Name").fill(HTML.toUpperCase());
  await dialog(page).getByRole("button", { name: "Save" }).click();
  await expect(dialog(page).getByRole("alert")).toHaveText("Another view has this name.");
  await dialog(page).getByRole("button", { name: "Cancel" }).click();

  await choose(page, views(page), "Update with these filters");
  await dialog(page).getByRole("button", { name: "Update with these filters" }).click();
  await expect(link).toHaveAttribute("aria-current", "true");
  await choose(page, views(page), "Rename");
  await dialog(page).getByLabel("Name").fill("Proxy");
  await dialog(page).getByRole("button", { name: "Save" }).click();
  await search.fill("");
  await views(page).getByRole("link", { name: "Proxy" }).click();
  await expect(search).toHaveValue("proxy");
  await page.setViewportSize({ width: 360, height: 740 });
  expect(await overflow(page)).toBe(0);
  await choose(page, views(page), "Delete");
  await dialog(page).getByRole("button", { name: "Delete" }).click();
  await expect(views(page).getByRole("link")).toHaveCount(0);
  await expect(views(other).getByRole("link")).toHaveCount(0);
});

test("a view of the logs keeps its tab, and one of a group that is gone says so", async ({ page }) => {
  await setUp(page);
  await add(page, 0, "node-a");
  await page.getByRole("link", { name: "Logs", exact: true }).click();
  await page.getByRole("link", { name: "System" }).click();
  await page.getByLabel("Messages").selectOption("error");
  await save(page, "Errors");
  await page.getByRole("link", { name: "Tasks", exact: true }).click();
  await views(page).getByRole("link", { name: "Errors" }).click();
  await expect(page.getByLabel("Messages")).toHaveValue("error");

  await page.goto(page.url().replace(/#.*/, "#/guests?group=Attic"));
  await save(page, "Attic");
  await page.reload();
  await views(page).getByRole("link", { name: "Attic" }).click();
  const scope = page.getByRole("search").getByLabel("Node", { exact: true });
  await expect(scope).toHaveValue("g:Attic");
  await scope.selectOption({ label: "All" });
  await expect(page.getByRole("region", { name: "node-a" })).toBeVisible();
});
