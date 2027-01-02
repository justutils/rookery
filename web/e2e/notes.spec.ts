import { expect, type Page, test } from "@playwright/test";

import { add, choose, command, overflow, setUp, useServer } from "./support.ts";

useServer();

const notes = (text: string, letter: string) => command(`answer 0 /config ${JSON.stringify({ description: `${text}\n`, digest: letter.repeat(40) })}`);
const dialog = (page: Page) => page.getByRole("dialog", { name: "Notes of node-a" });
const password = (page: Page) => dialog(page).getByLabel("Password of root@pam on node-a");
const save = (page: Page) => dialog(page).getByRole("button", { name: "Save" });

async function open(page: Page): Promise<void> {
  await page.getByRole("link", { name: "Nodes" }).first().click();
  await choose(page, page.getByRole("article", { name: "node-a" }), "Notes");
}

test("the notes are read as text and saved with the password of root", async ({ page }) => {
  page.on("dialog", () => expect(true, "script ran").toBe(false));
  const html = "# Cellar\n<img src=x onerror=alert(1)>";
  await setUp(page);
  await notes(html, "a");
  await command("root 0 secret-root");
  await add(page, 0, "node-a");
  await open(page);
  const text = dialog(page).getByLabel("Text");
  await expect(text).toHaveValue(html);
  await expect(dialog(page)).toContainText("Proxmox shows the same notes");
  await expect(dialog(page).locator("img")).toHaveCount(0);
  await expect(save(page)).toBeHidden();
  await expect(password(page)).toBeHidden();
  await text.fill("two disks");
  await password(page).fill("wrong");
  await save(page).click();
  await expect(dialog(page).getByRole("alert")).toContainText("The password of root@pam is wrong.");
  await expect(text).toHaveValue("two disks");
  await notes("other", "b");
  await password(page).fill("secret-root");
  await save(page).click();
  await expect(dialog(page).getByRole("alert")).toContainText("Someone else changed these notes");
  await expect(text).toHaveValue("two disks");
  await notes(html, "a");
  await command("root_put 0 /config -");
  await password(page).fill("secret-root");
  await save(page).click();
  await expect(dialog(page)).toBeHidden();
});

test("the notes fit on a phone", async ({ page }) => {
  await page.setViewportSize({ width: 360, height: 700 });
  await setUp(page);
  await notes("x".repeat(300), "a");
  await add(page, 0, "node-a");
  await open(page);
  await dialog(page).getByLabel("Text").fill("new");
  await expect(password(page)).toBeVisible();
  expect(await overflow(page)).toBe(0);
  await dialog(page).getByRole("button", { name: "Close" }).click();
  await command("stop 0");
});
