import { readFile } from "node:fs/promises";

import type { Locator, Page } from "@playwright/test";

import type { Created } from "../src/api/types/Created.ts";
import type { Statistics } from "../src/api/types/Statistics.ts";
import { expect, saved, seeded, test, watch } from "./fixtures.ts";
import { CAMPAIGN, PICTURE, ZONE } from "./seed.ts";
import { ACCOUNTS } from "./setup.ts";

/** Presses a key until the focus is where somebody without a mouse wants it. */
async function tabTo(page: Page, target: Locator, key = "Tab") {
  for (let presses = 0; presses < 80; presses += 1) {
    if (await target.evaluate((element) => element === document.activeElement)) return;
    await page.keyboard.press(key);
  }
  await expect(target, `${key} leads there`).toBeFocused();
}

test("somebody logs in and out", async ({ page, inventory }) => {
  const person = await inventory.person();
  await page.goto("/campaigns");
  const name = page.getByRole("textbox", { name: "Username" });
  const password = page.getByLabel("Password", { exact: true });
  await name.fill(person.username);
  await password.fill("something else");
  await page.getByRole("button", { name: "Log in", exact: true }).click();
  await expect(page.getByRole("alert"), "a wrong password is refused").toBeVisible();
  await password.fill(person.password);
  await password.press("Enter");
  const code = page.getByRole("textbox", { name: "Code of the authenticator app" });
  await code.fill(person.client.app.code());
  await code.press("Enter");
  await expect(page.getByRole("heading", { name: "Campaigns" }), "the page asked for opens").toBeVisible();

  await page.getByRole("button", { name: person.username }).click();
  await page.getByRole("menuitem", { name: "Log out" }).click();
  await expect(page.getByRole("button", { name: "Log in", exact: true }), "the session is over").toBeVisible();
  await page.goto("/campaigns");
  await expect(page.getByRole("button", { name: "Log in", exact: true }), "nothing is left to see").toBeVisible();
});

test.describe("videos", () => {
  test.use({ storageState: `${ACCOUNTS}/manager.json` });

  test("one is uploaded, and plays on the page of the banner", async ({ page, inventory }) => {
    const campaign = { ...CAMPAIGN, name: inventory.unique("Videos"), advertiser_id: seeded().advertiser };
    const { id } = await inventory.client.post<Created>("/campaigns", campaign);
    await page.goto(`/banners/new?campaign=${id}`);
    const recorded = await page.evaluate(async () => {
      const canvas = Object.assign(document.createElement("canvas"), { width: 320, height: 180 });
      const context = canvas.getContext("2d");
      const recorder = new MediaRecorder(canvas.captureStream(25), { mimeType: "video/webm" });
      const parts: Blob[] = [];
      recorder.ondataavailable = ({ data }) => parts.push(data);
      const stopped = new Promise((resolve) => (recorder.onstop = resolve));
      recorder.start();
      for (let frame = 0; frame < 20; frame += 1) {
        context?.fillRect(frame * 10, 0, 10, 180);
        await new Promise(requestAnimationFrame);
      }
      recorder.stop();
      await stopped;
      return [...new Uint8Array(await new Blob(parts).arrayBuffer())];
    });
    await page.getByLabel("Type", { exact: true }).selectOption("Inline video");
    const name = inventory.unique("Film");
    await page.getByRole("textbox", { name: "Name" }).fill(name);
    await page
      .locator("input[name=video_file]")
      .setInputFiles({ name: "ad.webm", mimeType: "video/webm", buffer: Buffer.from(recorded) });
    await expect(page.getByRole("textbox", { name: "Width" }), "the file says its size").toHaveValue("320");
    await page.getByRole("textbox", { name: "Duration" }).fill("2");
    await page.getByRole("button", { name: "Add banner" }).click();
    await page.getByRole("link", { name: "Properties" }).click();
    const film = page.getByRole("region", { name: "Preview" }).getByLabel(name);
    const width = () => film.evaluate((video: HTMLVideoElement) => video.videoWidth);
    await expect.poll(width, "the stored video can be played").toBe(320);
  });
});

test("an administrator changes accounts without running into closed pages", async ({ page, inventory }) => {
  // Another account would appear in all tests with the same session.
  const { client } = await inventory.person(saved("admin"));
  await page.context().addCookies(client.state().cookies);
  // A page that is still loading when the account changes is refused, which is not the point here.
  await page.goto("/", { waitUntil: "networkidle" });
  const account = page.getByRole("button", { name: /^Working as/ });
  await expect(account, "there are several accounts").toBeVisible();
  const answers = watch(page, "/api");
  const change = async (name: string, start: string, path: string) => {
    await account.click();
    await page.getByRole("option", { name, exact: true }).click();
    await expect(account, `works as ${name}`).toHaveAccessibleName(`Working as: ${name}`);
    await expect(page.getByRole("heading", { level: 1, name: start }), "its first page opens").toBeVisible();
    await page.goto(path, { waitUntil: "networkidle" });
    await expect(page.getByRole("heading", { level: 1 }), `${path} opens`).toBeVisible();
  };
  const current = (await account.getAttribute("aria-label")) ?? "";
  if (!current.includes("Northern Media")) await change("Northern Media", "Home", "/advertisers");
  else await page.goto("/advertisers", { waitUntil: "networkidle" });
  await change("Alpine Outfitters", "Campaigns", "/campaigns");
  await change("Daily News", "Zones", "/zones");
  await change("Northern Media", "Home", "/websites");
  const refused = answers.filter(({ status }) => status >= 400);
  expect(refused, "no page asks for something its account may not see").toEqual([]);
});

test.describe("as a manager", () => {
  test.use({ storageState: `${ACCOUNTS}/manager.json` });

  test("a new campaign goes live, is seen, clicked and counted", async ({ page, inventory, publish }) => {
    const { client } = inventory;
    const company = inventory.unique("Company");
    const website_id = await inventory.website();
    const zone = inventory.unique("Zone");
    const { id } = await client.post<{ id: number }>("/zones", { ...ZONE, name: zone, website_id });
    const landing = publish("<h1>Shop</h1>");
    const name = page.getByRole("textbox", { name: "Name", exact: true });

    await page.goto("/advertisers/new");
    await name.fill(company);
    await page.getByRole("textbox", { name: "Contact" }).fill("Carla");
    await page.getByRole("textbox", { name: "Email", exact: true }).fill("carla@example.com");
    await page.getByRole("button", { name: "Save changes" }).click();
    await page.getByRole("link", { name: "Add campaign" }).click();
    await name.fill("Spring");
    await page.getByRole("button", { name: "Add campaign" }).click();

    await expect(page.getByRole("heading", { name: "Add banner" }), "a banner is next").toBeVisible();
    await name.fill("Picture");
    const file = { name: "ad.svg", mimeType: "image/svg+xml", buffer: Buffer.from(PICTURE) };
    await page.locator("input[type=file]").setInputFiles(file);
    await page.getByRole("textbox", { name: "Destination URL" }).fill(landing);
    await page.getByRole("textbox", { name: "Alt text" }).fill(company);
    await page.getByRole("button", { name: "Add banner" }).click();
    await page.getByRole("link", { name: "Linked zones" }).click();
    await page.getByRole("checkbox", { name: zone }).check();
    const saved = page.waitForResponse((response) => response.request().method() === "PUT");
    await page.getByRole("button", { name: "Save changes" }).click();
    expect((await saved).ok(), "the zone is linked").toBe(true);
    const banner = new URL(page.url()).pathname.split("/")[2];

    await page.goto(`/zones/${id}/tags`);
    const script = page.getByRole("textbox", { name: "Code for the head" });
    const code = page.getByRole("textbox", { name: "Code", exact: true });
    await expect(code, "the tag is for this zone").toHaveValue(new RegExp(`data-reoxide-zoneid="${id}"`));
    const news = publish((await script.inputValue()) + (await code.inputValue()));
    // Delivery takes over the link within a second or two. The page is opened only once that is
    // done, as each opening may count a view.
    const served = async () => (await fetch(`${process.env.E2E_SERVER}/d/ad.js?zoneid=${id}`)).text();
    await expect.poll(served, { message: "delivery has the banner" }).toMatch(new RegExp(`\\bb=${banner}\\b`));
    const ad = page.locator("ins").getByRole("img", { name: company });
    await page.goto(news);
    await expect(ad, "the picture is shown").toBeVisible();
    const opened = page.waitForEvent("popup");
    await ad.click();
    await expect(await opened, "a click leads to the shop").toHaveURL(landing);

    const total = async () => {
      const { total } = await client.get<Statistics>(`/statistics?by=day&banner=${banner}`);
      return [total.impressions, total.clicks];
    };
    await expect.poll(total, { message: "both are counted once", timeout: 20_000 }).toEqual([1, 1]);
    await page.goto(`/statistics/banners/${banner}?period=today`);
    const table = page.getByRole("table", { name: "History" });
    const sum = table.getByRole("row", { name: /^Total/ });
    await expect(sum, "the statistics show it").toContainText("100.00%");
  });

  test("statistics open down to the banners and keep their period", async ({ page }) => {
    await page.goto("/statistics?period=last_7_days");
    await expect(page.getByRole("link", { name: "Winter jackets" }), "rows start closed").toBeHidden();
    await page.getByRole("button", { name: "Expand all" }).click();
    await expect(page.getByRole("link", { name: "Jackets 468x60" }), "banners are listed").toBeVisible();
    await page.getByRole("button", { name: "Banners of Winter jackets" }).click();
    await expect(page.getByRole("link", { name: "Jackets 468x60" }), "one row closes").toBeHidden();
    await page.getByRole("link", { name: "Winter jackets" }).click();
    await expect(page, "the period is kept").toHaveURL(/campaigns\/1\?period=last_7_days/);
    await expect(page.getByRole("img", { name: /^Impressions: average/ }), "there is a chart").toBeVisible();
  });

  test("a report is downloaded", async ({ page }) => {
    await page.goto("/reports");
    const started = page.waitForEvent("download");
    await page.getByRole("button", { name: "Generate report" }).click();
    const file = await started;
    expect(file.suggestedFilename(), "it is an Excel file").toMatch(/\.xlsx$/);
    const content = await readFile(await file.path());
    expect(content.subarray(0, 2).toString(), "it is not empty").toBe("PK");
  });

  test("everything can be done by keyboard", async ({ page, inventory }) => {
    const zone = inventory.unique("Keys");
    const website_id = await inventory.website();
    await inventory.client.post("/zones", { ...ZONE, name: zone, website_id });
    await page.goto(`/websites/${website_id}/zones`);
    const box = page.getByRole("checkbox", { name: zone });
    await expect(box, "the zone is listed").toBeVisible();
    await page.keyboard.press("Tab");
    await expect(page.getByRole("link", { name: "Skip to content" }), "comes first").toBeFocused();
    await tabTo(page, box);
    await page.keyboard.press("Space");
    const remove = page.getByRole("button", { name: "Delete" });
    await tabTo(page, remove);
    await page.keyboard.press("Enter");
    const dialog = page.getByRole("alertdialog");
    await expect(dialog.locator(":focus"), "the question has the focus").toHaveCount(1);
    await page.keyboard.press("Escape");
    await expect(dialog, "escape means no").toBeHidden();
    await expect(remove, "the focus is back").toBeFocused();

    // The same question can come from a menu, which is gone by then.
    await tabTo(page, page.getByRole("link", { name: zone }), "Shift+Tab");
    await page.keyboard.press("Enter");
    // The rows of the list have buttons for "More actions".
    const actions = page.getByRole("button", { name: "Actions", exact: true });
    await expect(actions, "the zone opens").toBeVisible();
    await tabTo(page, actions);
    const entry = page.getByRole("menuitem", { name: /^Delete/ });
    const ask = async () => {
      await page.keyboard.press("Enter");
      await expect(entry, "the menu opens").toBeVisible();
      await page.keyboard.press("End");
      await expect(entry, "it is the last entry").toBeFocused();
      await page.keyboard.press("Enter");
      await expect(dialog, "it asks again").toBeVisible();
    };
    await ask();
    await page.keyboard.press("Escape");
    await expect(actions, "the focus is back at the menu").toBeFocused();
    await ask();
    await tabTo(page, dialog.getByRole("button", { name: "Delete" }));
    await page.keyboard.press("Enter");
    await expect(page.getByText("No zones"), "the zone is gone").toBeVisible();
  });
});
