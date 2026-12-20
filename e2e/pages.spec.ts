import type { Page } from "@playwright/test";

import type { AddedUser } from "../src/api/types/AddedUser.ts";
import type { Current } from "../src/api/types/Current.ts";
import { expect, expectToFit, test } from "./fixtures.ts";
import { ACCOUNTS } from "./setup.ts";

const WEEK = "?period=last_7_days";

const PAGES = {
  admin: [
    "/",
    "/statistics",
    "/statistics/history",
    "/reports",
    "/managers",
    "/managers/new",
    "/managers/1",
    "/managers/1/users",
    "/access",
    "/settings/delivery",
    "/settings/banners",
    "/settings/logging",
    "/settings/email",
    "/settings/maintenance",
    "/settings/security",
    "/settings/interface",
    "/settings/geotargeting",
    "/maintenance",
    "/audit",
    "/events",
    "/search?query=a",
    "/me",
    "/me/email",
    "/me/password",
    "/me/second-factor",
    "/preferences/interface",
  ],
  manager: [
    "/",
    `/statistics${WEEK}`,
    `/statistics/inventory${WEEK}`,
    `/statistics/history${WEEK}`,
    "/statistics/conversions",
    "/statistics/video",
    `/statistics/campaigns/1${WEEK}`,
    `/statistics/advertisers/1/breakdown${WEEK}`,
    `/statistics/campaigns/1/distribution${WEEK}`,
    "/reports",
    "/advertisers",
    "/advertisers/new",
    "/advertisers/1",
    "/advertisers/1/campaigns",
    "/advertisers/1/trackers",
    "/advertisers/1/users",
    "/campaigns",
    "/campaigns/new?advertiser=1",
    "/campaigns/1",
    "/campaigns/1/banners",
    "/campaigns/1/zones",
    "/campaigns/1/trackers",
    "/banners",
    "/banners/new?campaign=1",
    "/banners/1",
    "/banners/2",
    "/banners/1/rules",
    "/banners/1/zones",
    "/banners/1/advanced",
    "/websites",
    "/websites/new",
    "/websites/1",
    "/websites/1/zones",
    "/websites/1/tags",
    "/websites/1/users",
    "/zones",
    "/zones/new?website=1",
    "/zones/1",
    "/zones/1/advanced",
    "/zones/1/links",
    "/zones/1/probability",
    "/zones/1/tags",
    "/trackers/new?advertiser=1",
    "/trackers/1",
    "/trackers/1/campaigns",
    "/trackers/1/variables",
    "/trackers/1/codes",
    "/trackers/1/tags",
    "/rule-sets",
    "/rule-sets/new",
    "/rule-sets/1",
    "/rule-sets/1/rules",
    "/tags",
    "/access",
    "/audit",
    "/search?query=b",
    "/nowhere",
    "/preferences/banners",
    "/preferences/campaigns",
    "/preferences/email",
    "/preferences/trackers",
    "/preferences/interface",
    "/preferences/timezone",
  ],
  advertiser: [
    "/",
    `/statistics${WEEK}`,
    `/statistics/inventory${WEEK}`,
    "/statistics/history",
    "/statistics/conversions",
    "/campaigns",
    "/campaigns/1/banners",
    "/banners",
    "/banners/1",
    "/reports",
    "/preferences/interface",
  ],
  website: [
    "/",
    `/statistics${WEEK}`,
    `/statistics/distribution${WEEK}`,
    "/zones",
    "/zones/1",
    "/zones/1/links",
    "/zones/1/probability",
    "/zones/1/tags",
    "/invocation",
    "/reports",
  ],
};

for (const [account, paths] of Object.entries(PAGES)) {
  test.describe(account, () => {
    test.use({ storageState: `${ACCOUNTS}/${account}.json`, contextOptions: { reducedMotion: "reduce" } });

    for (const path of paths) {
      test(`${path} loads, fits and is accessible`, async ({ page }) => {
        const problems: string[] = [];
        page.on("pageerror", (error) => problems.push(error.message));
        page.on("console", (message) => {
          if (message.type() === "error" || message.type() === "warning") problems.push(message.text());
        });
        await page.goto(path, { waitUntil: "networkidle" });
        await expect(page.getByRole("heading", { level: 1 }), "there should be a title").toBeVisible();
        await expect(page.getByRole("alert"), "there should be no problem on the page").toHaveCount(0);

        await expectToFit(page);
        expect(problems, "the browser should have nothing to report").toEqual([]);
      });
    }
  });
}

/** What is marked before anything is sent has to be what the server misses. */
async function expectMarks(page: Page, what: string) {
  const names = (selector: string) =>
    page
      .locator(`main form :is(${selector})`)
      .evaluateAll((fields) => fields.map((field) => field.getAttribute("name")).toSorted());
  const submit = page.locator("main form button[type=submit]");
  await expect(submit, `${what}: the form opens`).toBeVisible();
  const marked = await names("[aria-required=true], [required]");
  expect(marked, `${what}: something is required`).not.toEqual([]);
  await submit.click();
  await expect.poll(() => names("[aria-invalid=true]"), `${what}: exactly that is missing`).toEqual(marked);
}

test.describe("forms mark exactly what is required", () => {
  test.describe("by the administrator", () => {
    test.use({ storageState: `${ACCOUNTS}/admin.json` });

    test("managers", async ({ page }) => {
      await page.goto("/managers/new");
      await expectMarks(page, "managers");
    });
  });

  test.describe("by a manager", () => {
    test.use({ storageState: `${ACCOUNTS}/manager.json` });

    for (const path of [
      "/advertisers/new",
      "/campaigns/new?advertiser=1",
      "/websites/new",
      "/zones/new?website=1",
      "/trackers/new?advertiser=1",
      "/rule-sets/new",
    ]) {
      test(path, async ({ page }) => {
        await page.goto(path);
        await expectMarks(page, path);
      });
    }

    test("advertisers who get emails", async ({ page }) => {
      await page.goto("/advertisers/new");
      await page.getByRole("checkbox", { name: "Email campaign delivery reports" }).check();
      await expectMarks(page, "reports");
    });

    for (const [kind, sources] of Object.entries({
      Image: [],
      "External image": [],
      "Generic HTML": [],
      HTML5: [],
      "Generic text": [],
      "Inline video": ["Upload", "Video URL", "VAST tag of another ad server"],
      "Overlay video": ["None", "Upload", "Video URL"],
    })) {
      test(`banners: ${kind}`, async ({ page }) => {
        await page.goto("/banners/new?campaign=1");
        await page.getByLabel("Type", { exact: true }).selectOption(kind);
        if (sources.length === 0) await expectMarks(page, kind);
        for (const source of sources) {
          await page.getByRole("radio", { name: source, exact: true }).check();
          await expectMarks(page, `${kind}, ${source}`);
        }
      });
    }
  });
});

test.describe("on a small laptop", () => {
  test.use({ storageState: `${ACCOUNTS}/manager.json`, viewport: { width: 1280, height: 800 } });

  test("lists show their links without scrolling sideways", async ({ page }) => {
    for (const path of ["/advertisers", "/campaigns", "/banners", "/websites", "/zones"]) {
      await page.goto(path);
      const table = page.getByRole("table");
      await expect(table, `${path} has a list`).toBeVisible();
      const hidden = () =>
        table.evaluate(({ parentElement: frame }) => frame && frame.scrollWidth - frame.clientWidth);
      await expect.poll(hidden, `${path}: nothing should be cut off`).toBe(0);
    }
  });
});

test.describe("the band at the top", () => {
  test.use({ storageState: `${ACCOUNTS}/admin.json` });

  for (const width of [1024, 1280, 1440, 1920]) {
    test(`keeps the account, the search and the user next to the logo at ${width}`, async ({ page }) => {
      await page.setViewportSize({ width, height: 800 });
      await page.goto("/audit");
      const band = page.getByRole("banner");
      const account = band.getByRole("button", { name: /^Working as/ });
      const middle = (element: Element) => {
        const { top, height } = element.getBoundingClientRect();
        return Math.round(top + height / 2);
      };
      const logo = await band.getByRole("img", { name: "reoxide Ad Server" }).evaluate(middle);
      for (const part of [account, band.getByRole("searchbox"), band.getByRole("button", { name: "AD admin", exact: true })]) {
        const distance = Math.abs((await part.evaluate(middle)) - logo);
        expect(distance, `${await part.getAttribute("aria-label")} is in the row of the logo`).toBeLessThan(4);
      }
      const name = account.getByText("Administrator account", { exact: true });
      const hidden = await name.evaluate((element) => element.scrollWidth - element.clientWidth);
      expect(hidden, "nothing of the name is cut off").toBe(0);
    });
  }
});

test.describe("with large text", () => {
  test.use({ storageState: `${ACCOUNTS}/manager.json`, viewport: { width: 1440, height: 900 } });

  test("one still sees which account one works as", async ({ page }) => {
    await page.goto("/campaigns");
    const name = page.getByRole("banner").getByText("Northern Media", { exact: true });
    await expect(name, "the name is there").toBeVisible();
    await page.evaluate(() => (document.documentElement.style.fontSize = "150%"));
    const hidden = () => name.evaluate((element) => element.scrollWidth - element.clientWidth);
    await expect.poll(hidden, "nothing of the name is cut off").toBe(0);
  });
});

test.describe("with reduced motion", () => {
  test.use({ storageState: `${ACCOUNTS}/manager.json`, contextOptions: { reducedMotion: "reduce" } });

  test("a new theme is complete at once", async ({ page }) => {
    await page.emulateMedia({ colorScheme: "light" });
    await page.goto("/preferences/interface");
    // Has the color of the page, through several elements.
    const label = page.getByText("Decimals of percentages", { exact: true });
    const color = await label.evaluate((element) => {
      const before = getComputedStyle(element).color;
      document.documentElement.classList.add("dark");
      const { color } = getComputedStyle(element);
      return { changed: color !== before, missing: color !== getComputedStyle(document.body).color };
    });
    expect(color, "text has its new color").toEqual({ changed: true, missing: false });
  });
});

test.describe("nobody", () => {
  // Colors that are still changing have no contrast to speak of.
  test.use({ contextOptions: { reducedMotion: "reduce" } });

  test("the login page is accessible", async ({ page }) => {
    await page.goto("/campaigns");
    await expect(page.getByRole("button", { name: "Log in", exact: true }), "nobody is logged in").toBeVisible();
    await expectToFit(page);
  });

  test("the page to set a password is accessible", async ({ page, inventory }) => {
    const { client } = inventory;
    const { account } = await client.get<Current>("/session");
    const username = inventory.unique("new").toLowerCase();
    const form = { username, name: username, email: "new@example.com", permissions: [] };
    const { password_link } = await client.post<AddedUser>(`/accounts/${account.id}/users`, form);
    await page.goto(new URL(password_link ?? "").pathname);
    await expect(page.getByLabel(/^New password/), "the link works").toBeVisible();
    await expectToFit(page);
  });
});
