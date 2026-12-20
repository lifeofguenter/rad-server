import type { Page } from "@playwright/test";

import type { Current } from "../src/api/types/Current.ts";
import { AuthenticatorApp, Client } from "./client.ts";
import { expect, expectToFit, saved, test } from "./fixtures.ts";
import { EMPTY, freePort, startServer } from "./setup.ts";

/** A device with a fingerprint reader. Returns how many passkeys are on it. */
async function plugIn(page: Page) {
  const devtools = await page.context().newCDPSession(page);
  await devtools.send("WebAuthn.enable");
  const { authenticatorId } = await devtools.send("WebAuthn.addVirtualAuthenticator", {
    options: {
      protocol: "ctap2",
      transport: "internal",
      hasResidentKey: true,
      hasUserVerification: true,
      isUserVerified: true,
      automaticPresenceSimulation: true,
    },
  });
  return {
    count: async () =>
      (await devtools.send("WebAuthn.getCredentials", { authenticatorId })).credentials.length,
    /** Somebody else has the device now. */
    refuse: () => devtools.send("WebAuthn.setUserVerified", { authenticatorId, isUserVerified: false }),
  };
}

async function typePassword(page: Page, { username, password }: { username: string; password: string }) {
  await page.getByRole("textbox", { name: "Username" }).fill(username);
  await page.getByLabel("Password", { exact: true }).fill(password);
  await page.getByRole("button", { name: "Log in", exact: true }).click();
}

async function logOut(page: Page, username: string) {
  await page.getByRole("button", { name: username }).click();
  await page.getByRole("menuitem", { name: "Log out" }).click();
  await expect(page.getByRole("button", { name: "Log in", exact: true }), "the session is over").toBeVisible();
}

/** Checks a step on all kinds of screens, and goes on with the one there was. */
async function look(page: Page) {
  const size = page.viewportSize();
  await expectToFit(page);
  if (size) await page.setViewportSize(size);
}

const title = (page: Page, name: string) => page.getByRole("heading", { level: 1, name });

test("a passkey is added, logs in alone, and is refused without the finger", async ({ page, inventory }) => {
  const person = await inventory.person();
  await page.context().addCookies(person.client.state().cookies);
  const device = await plugIn(page);
  await page.goto("/me/second-factor");
  await page.getByRole("button", { name: "Add passkey" }).click();
  const dialog = page.getByRole("dialog", { name: "Add passkey" });
  await dialog.getByLabel("Name").fill("Laptop");
  await dialog.getByLabel("Current password").fill(person.password);
  await dialog.getByRole("button", { name: "Add passkey" }).click();
  await expect(dialog, "it is done").toBeHidden();
  await expect(page.getByRole("cell", { name: "Laptop" }), "the passkey is listed").toBeVisible();
  expect(await device.count(), "it is on the device").toBe(1);

  await page.goto("/campaigns");
  await logOut(page, person.username);
  await page.getByRole("button", { name: "Log in with a passkey" }).click();
  await expect(title(page, "Campaigns"), "no password was needed").toBeVisible();

  await logOut(page, person.username);
  await device.refuse();
  await page.getByRole("button", { name: "Log in with a passkey" }).click();
  await expect(page.getByRole("alert"), "the device does not know this person").toHaveText("No passkey was used");
});

test("the first login sets up a passkey, which then follows the password", async ({ page, inventory }) => {
  const person = await inventory.person();
  const { user, account } = await person.client.get<Current>("/session");
  await reset(account.id, user.id);
  await plugIn(page);
  await page.goto("/campaigns");
  await typePassword(page, person);
  await page.getByRole("button", { name: "Passkey", exact: true }).click();
  const codes = page.getByRole("textbox", { name: "Recovery codes" });
  await expect(codes, "there are codes to write down").toHaveValue(/^(\S+\n){9}\S+$/);
  const [recovery = ""] = (await codes.inputValue()).split("\n");
  await page.getByRole("button", { name: "Continue" }).click();
  await expect(title(page, "Campaigns"), "the page asked for opens").toBeVisible();

  await logOut(page, person.username);
  await typePassword(page, person);
  await page.getByRole("button", { name: "Use a passkey" }).click();
  await expect(title(page, "Campaigns"), "password and passkey log in").toBeVisible();

  await logOut(page, person.username);
  for (const attempt of ["used for the first time", "used again"]) {
    await typePassword(page, person);
    await page.getByRole("button", { name: "Use a recovery code" }).click();
    await page.getByRole("textbox", { name: "Recovery code" }).fill(recovery);
    await page.getByRole("button", { name: "Log in", exact: true }).click();
    if (attempt === "used again") break;
    await expect(title(page, "Campaigns"), "a recovery code logs in").toBeVisible();
    await logOut(page, person.username);
  }
  await expect(page.getByRole("alert"), "a code works once").toHaveText("The code is wrong");
});

/** What an administrator does after somebody's phone was lost. */
async function reset(account: number, user: number) {
  await saved("admin").request("DELETE", `/accounts/${account}/users/${user}/second-factor`);
}

test.describe("every step", () => {
  // Colors that are still changing have no contrast to speak of.
  test.use({ contextOptions: { reducedMotion: "reduce" } });

  test("of logging in fits and is accessible", async ({ page, inventory }) => {
    const person = await inventory.person();
    const { user, account } = await person.client.get<Current>("/session");
    await plugIn(page);
    await page.goto("/me/second-factor");
    await typePassword(page, person);
    await expect(page.getByLabel("Code of the authenticator app"), "the app is asked for").toBeVisible();
    await look(page);
    await page.getByRole("button", { name: "Use a recovery code" }).click();
    await look(page);

    await reset(account.id, user.id);
    await page.goto("/me/second-factor");
    await typePassword(page, person);
    await expect(page.getByRole("button", { name: "Passkey", exact: true }), "both are offered").toBeVisible();
    await look(page);
    await page.getByRole("button", { name: "Authenticator app" }).click();
    await expect(page.getByRole("img", { name: /^QR code/ }), "there is a code to scan").toBeVisible();
    await look(page);
    const app = new AuthenticatorApp(await page.getByRole("status", { name: "Key" }).innerText());
    await page.getByLabel("Code of the authenticator app").fill(app.code());
    await page.getByRole("button", { name: "Set up" }).click();
    await expect(page.getByRole("textbox", { name: "Recovery codes" }), "the codes are shown").toBeVisible();
    await look(page);
    await page.getByRole("button", { name: "Continue" }).click();
    for (const name of ["Add passkey", "Replace", "New recovery codes"]) {
      await page.getByRole("button", { name }).click();
      await expect(page.getByRole("dialog"), `${name} asks for the password`).toBeVisible();
      await look(page);
      await page.getByRole("button", { name: "Close" }).click();
    }
    await look(page);
  });
});

test.describe("a new installation", () => {
  test.use({ timezoneId: "Asia/Tokyo", contextOptions: { reducedMotion: "reduce" } });

  test("is set up in the browser, up to the first zone", async ({ page }, { retry }) => {
    const env = JSON.parse(process.env.E2E_ENV ?? "{}") as NodeJS.ProcessEnv;
    const port = await freePort();
    const address = `http://localhost:${port}`;
    const server = await startServer(
      {
        ...env,
        DATABASE_URL: env.DATABASE_URL?.replace(/\/reoxide$/, `/${EMPTY[retry] ?? ""}`),
        REDIS_URL: `${env.REDIS_URL}/${retry + 1}`,
        LISTEN: `127.0.0.1:${port}`,
        ADMIN_URL: address,
      },
      `setup-${retry}`,
    );
    try {
      await page.goto(`${address}/campaigns`);
      await expect(page, "there is nothing else yet").toHaveURL(`${address}/setup`);
      await expect(page.getByRole("status"), "the way on is shown").toHaveText("Open the link in the log of the server");
      const [link = ""] = server.log().match(/http:\S+\/setup\/\w+/) ?? [];
      await page.goto(link);
      await expect(page.getByRole("list", { name: "System check" }), "all parts work").toHaveText(
        "PostgresWorksRedisWorksFile storageWorks",
      );
      await expect(page.getByLabel("Timezone"), "nobody has to look for it").toHaveValue("Asia/Tokyo");
      await look(page);
      await page.getByLabel("Username").fill("root");
      await page.getByLabel("Email address").fill("root@example.com");
      await page.getByLabel(/^Password \(/).fill("a new and long password");
      await page.getByRole("button", { name: "Create administrator" }).click();
      await page.getByRole("button", { name: "Authenticator app" }).click();
      const app = new AuthenticatorApp(await page.getByRole("status", { name: "Key" }).innerText());
      await page.getByLabel("Code of the authenticator app").fill(app.code());
      await page.getByRole("button", { name: "Set up" }).click();
      await page.getByRole("button", { name: "Continue" }).click();
      await expect(
        page.getByRole("button", { name: /^Working as/ }),
        "there is a manager to work as",
      ).toHaveAccessibleName("Working as: Default manager");
      await expect(page.getByRole("heading", { level: 1, name: "Home" }), "the first page appears").toBeVisible();
      await expect(page.getByText("No campaigns"), "with what there is so far").toBeVisible();

      await page.goto(`${address}/zones/new`);
      await page.getByRole("link", { name: "Add a website" }).click();
      await page.getByLabel(/^Website URL/).fill("https://news.example");
      await page.getByLabel(/^Name/).fill("Daily News");
      await page.getByLabel(/^Email/).fill("wendy@example.com");
      await page.getByLabel(/^Contact/).fill("Wendy");
      await page.getByRole("button", { name: "Save changes" }).click();
      await expect(page, "there is a website").toHaveURL(/\/websites\/\d+\/zones/);
      await page.goto(`${address}/zones/new`);
      await expect(
        page.getByRole("button", { name: "Website: Daily News" }),
        "the only website is chosen already",
      ).toBeVisible();
      await page.getByLabel(/^Name/).fill("Front page top");
      await page.getByRole("button", { name: "Add zone" }).click();
      await expect(page, "there is a zone").toHaveURL(/\/zones\/\d+/);

      await page.goto(`${address}/preferences/timezone`);
      await expect(page.getByRole("combobox", { name: "Timezone" }), "the choice is kept").toHaveValue("Asia/Tokyo");
      const client = new Client(address);
      const thief = {
        username: "thief",
        email: "thief@example.com",
        password: "a new and long password",
        timezone: "UTC",
      };
      await expect(client.post(new URL(link).pathname, thief), "the link is used up").rejects.toThrow(
        /: 409 .*This link is no longer valid/,
      );
      await page.goto(link);
      await expect(page, "and leads home").toHaveURL(`${address}/`);
    } finally {
      await server.stop();
    }
  });
});
