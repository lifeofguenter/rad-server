import { screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";

import type { SecondFactor } from "@/api/types/SecondFactor";
import type { SecondHalf } from "@/api/types/SecondHalf";
import type { SystemCheck } from "@/api/types/SystemCheck";
import { browserTimezone } from "@/lib/format";
import { answer, MANAGER, open, refusal } from "@/test/app";

const NOBODY = { "GET /session": () => refusal(401, "Please log in") };

const HALF: SecondHalf = {
  username: "maria",
  is_new: false,
  has_passkey: false,
  has_app: true,
  passkey_host: "localhost",
};

const HERE = { "GET /start": { needs_setup: false, passkey_host: "localhost" } };

/** Nothing is asked for on the first page. */
const HOME = {
  "GET /campaigns": [],
  "GET /me": null,
};

const signed = { toJSON: () => ({ id: "signed" }) };
const credentials = { create: vi.fn(), get: vi.fn() };

/** jsdom has no passkeys. Both functions of the browser pass on what they get. */
function offerPasskeys() {
  const same = (options: unknown) => options;
  const PublicKeyCredential = Object.assign(() => {}, {
    parseCreationOptionsFromJSON: same,
    parseRequestOptionsFromJSON: same,
  });
  vi.stubGlobal("PublicKeyCredential", PublicKeyCredential);
  vi.stubGlobal("isSecureContext", true);
  Object.defineProperty(navigator, "credentials", { value: credentials, configurable: true });
}

beforeEach(() => {
  credentials.create.mockReset().mockResolvedValue(signed);
  credentials.get.mockReset().mockResolvedValue(signed);
});
afterEach(() => vi.unstubAllGlobals());

async function typePassword(user: ReturnType<typeof open>["user"]) {
  await user.type(await screen.findByLabelText("Username"), "maria");
  await user.type(screen.getByLabelText("Password"), "a long password");
  await user.click(screen.getByRole("button", { name: "Log in" }));
}

describe("second factor", () => {
  test("a passkey is a whole login", async () => {
    offerPasskeys();
    const sent = answer({
      ...NOBODY,
      ...HERE,
      ...HOME,
      "POST /session/passkey": { publicKey: { challenge: "x" } },
      "PUT /session/passkey": MANAGER,
    });
    const { user } = open("/me");
    await user.click(await screen.findByRole("button", { name: "Log in with a passkey" }));
    expect(await screen.findByRole("heading", { level: 1, name: "Name" })).toBeVisible();
    expect(credentials.get).toHaveBeenCalledWith({ publicKey: { challenge: "x" } });
    expect(sent.find(({ method }) => method === "PUT")?.body).toEqual({ credential: { id: "signed" } });
  });

  test("somebody who cancels can try again", async () => {
    offerPasskeys();
    credentials.get.mockRejectedValue(new DOMException("cancelled", "NotAllowedError"));
    answer({ ...NOBODY, ...HERE, "POST /session/passkey": { publicKey: {} } });
    const { user } = open("/");
    await user.click(await screen.findByRole("button", { name: "Log in with a passkey" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("No passkey was used");
    expect(screen.getByRole("button", { name: "Log in with a passkey" })).toBeEnabled();
  });

  test("passkeys are not offered where they cannot work", async () => {
    answer({ ...NOBODY, ...HERE, "POST /session": { ...HALF, is_new: true } });
    const { user, unmount } = open("/");
    await typePassword(user);
    expect(await screen.findByRole("button", { name: "Authenticator app" })).toBeVisible();
    expect(screen.queryByRole("button", { name: "Passkey" })).not.toBeInTheDocument();
    unmount();

    offerPasskeys();
    answer({ ...NOBODY, "GET /start": { needs_setup: false, passkey_host: "ads.example" } });
    open("/");
    await screen.findByLabelText("Username");
    expect(screen.queryByRole("button", { name: "Log in with a passkey" })).not.toBeInTheDocument();
  });

  test("a wrong code can be corrected, or replaced by a recovery code", async () => {
    const sent = answer({
      ...NOBODY,
      ...HOME,
      "POST /session": HALF,
      "POST /session/second-factor": ({ body }) =>
        (body as { kind: string }).kind === "recovery_code"
          ? MANAGER
          : refusal(422, "Please check the marked fields", { code: "The code is wrong" }),
    });
    const { user } = open("/me");
    await typePassword(user);
    await user.type(await screen.findByLabelText("Code of the authenticator app"), "111111");
    await user.click(screen.getByRole("button", { name: "Log in" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("The code is wrong");
    await user.click(screen.getByRole("button", { name: "Use a recovery code" }));
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    await user.type(screen.getByLabelText("Recovery code"), "abcd-efgh");
    await user.click(screen.getByRole("button", { name: "Log in" }));
    expect(await screen.findByRole("heading", { level: 1, name: "Name" })).toBeVisible();
    expect(sent.filter(({ path }) => path === "/session/second-factor").map(({ body }) => body)).toEqual([
      { kind: "app", code: "111111" },
      { kind: "recovery_code", code: "abcd-efgh" },
    ]);
  });

  test("a login that took too long begins again", async () => {
    answer({
      ...NOBODY,
      "POST /session": HALF,
      "POST /session/second-factor": refusal(401, "This took too long. Please log in again"),
    });
    const { user } = open("/");
    await typePassword(user);
    await user.type(await screen.findByLabelText("Code of the authenticator app"), "111111");
    await user.click(screen.getByRole("button", { name: "Log in" }));
    expect(await screen.findByText("This took too long. Please log in again")).toBeVisible();
    expect(await screen.findByLabelText("Username")).toBeVisible();
  });

  test("the first login sets up an app and shows the recovery codes before anything else", async () => {
    const sent = answer({
      ...NOBODY,
      ...HOME,
      "POST /session": { ...HALF, is_new: true, has_app: false },
      "POST /session/new-factor/app": { key: "ABCDEFGH", qr: "<svg/>" },
      "PUT /session/new-factor/app": { codes: ["aaaa-bbbb", "cccc-dddd"] },
      "POST /session/new-factor": MANAGER,
    });
    const { user } = open("/me");
    await typePassword(user);
    await user.click(await screen.findByRole("button", { name: "Authenticator app" }));
    expect(await screen.findByRole("img", { name: "QR code for the authenticator app" })).toBeVisible();
    expect(screen.getByRole("status", { name: "Key" })).toHaveTextContent("ABCD EFGH");
    await user.type(screen.getByLabelText("Code of the authenticator app"), "123456");
    await user.click(screen.getByRole("button", { name: "Set up" }));
    expect(await screen.findByRole("textbox", { name: "Recovery codes" })).toHaveValue("aaaa-bbbb\ncccc-dddd");
    expect(sent.some(({ path }) => path === "/session/new-factor")).toBe(false);
    await user.click(screen.getByRole("button", { name: "Continue" }));
    expect(await screen.findByRole("heading", { level: 1, name: "Name" })).toBeVisible();
  });

  test("the first login can create a passkey", async () => {
    offerPasskeys();
    const sent = answer({
      ...NOBODY,
      ...HERE,
      "POST /session": { ...HALF, is_new: true, has_app: false },
      "POST /session/new-factor/passkey": { publicKey: { challenge: "new" } },
      "PUT /session/new-factor/passkey": { codes: ["aaaa-bbbb"] },
    });
    const { user } = open("/");
    await typePassword(user);
    await user.click(await screen.findByRole("button", { name: "Passkey" }));
    expect(await screen.findByRole("textbox", { name: "Recovery codes" })).toHaveValue("aaaa-bbbb");
    expect(credentials.create).toHaveBeenCalledWith({ publicKey: { challenge: "new" } });
    expect(sent.at(-1)?.body).toEqual({ name: "", credential: { id: "signed" } });
  });

  test("a link in an email still asks for the second factor", async () => {
    answer({
      "GET /password-links/abc": { username: "maria", is_new: false, min_length: 12 },
      "PUT /password-links/abc": HALF,
      "POST /session/second-factor": MANAGER,
      "GET /session": MANAGER,
      "GET /statistics/summary": refusal(500, "Not part of this test"),
    });
    const { user, router } = open("/password/abc");
    await user.type(await screen.findByLabelText("New password (at least 12 characters)"), "a new password");
    await user.type(screen.getByLabelText("Repeat password"), "a new password");
    await user.click(screen.getByRole("button", { name: "Save" }));
    expect(await screen.findByLabelText("Code of the authenticator app")).toBeVisible();
    expect(router.state.location.pathname).toBe("/password/abc");
  });
});

describe("forgotten password", () => {
  test("a link is sent to the email address, and the login is a click away", async () => {
    const sent = answer({ ...NOBODY, "POST /password-links": null });
    const { user } = open("/");
    await user.click(await screen.findByRole("button", { name: "Forgot password" }));
    await user.type(await screen.findByLabelText("Email address"), "maria@example.com");
    await user.click(screen.getByRole("button", { name: "Send" }));
    expect(await screen.findByText("If there is a user with this address, an email is on its way.")).toBeVisible();
    expect(screen.queryByRole("button", { name: "Send" })).not.toBeInTheDocument();
    expect(sent.find(({ method }) => method === "POST")?.body).toEqual({ email: "maria@example.com" });
    await user.click(screen.getByRole("button", { name: "Back" }));
    expect(await screen.findByLabelText("Username")).toBeVisible();
  });

  test("an address the server refuses says why", async () => {
    answer({
      ...NOBODY,
      "POST /password-links": refusal(422, "Please check the marked fields", { email: "Not an email address" }),
    });
    const { user } = open("/");
    await user.click(await screen.findByRole("button", { name: "Forgot password" }));
    await user.type(await screen.findByLabelText("Email address"), "maria@localhost");
    await user.click(screen.getByRole("button", { name: "Send" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Not an email address");
    expect(screen.getByRole("button", { name: "Send" })).toBeVisible();
  });
});

describe("new password", () => {
  test("is typed twice the same, then the second factor leads to the first page", async () => {
    const sent = answer({
      "GET /password-links/abc": { username: "maria", is_new: true, min_length: 12 },
      "PUT /password-links/abc": ({ body }) =>
        (body as { password: string }).password.length < 12
          ? refusal(422, "Please check the marked fields", { password: "At least 12 characters" })
          : HALF,
      "POST /session/second-factor": MANAGER,
      "GET /session": MANAGER,
      "GET /zones": [],
      "GET /dashboard": {
        days: [],
        previous_impressions: 0,
        previous_clicks: 0,
        has_campaigns: false,
        campaigns: [],
        changes: [],
      },
    });
    const { user, router } = open("/password/abc");
    const password = await screen.findByLabelText("New password (at least 12 characters)");
    expect(screen.getByRole("heading", { level: 1, name: "Set a password" })).toBeInTheDocument();
    expect(screen.getByText("maria")).toBeVisible();
    await user.type(password, "a new password");
    await user.type(screen.getByLabelText("Repeat password"), "another password");
    await user.click(screen.getByRole("button", { name: "Save" }));
    expect(screen.getByRole("alert")).toHaveTextContent("The passwords do not match");
    expect(sent).toHaveLength(1);

    await user.clear(password);
    await user.type(password, "too short");
    await user.clear(screen.getByLabelText("Repeat password"));
    await user.type(screen.getByLabelText("Repeat password"), "too short");
    await user.click(screen.getByRole("button", { name: "Save" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("At least 12 characters");

    await user.clear(password);
    await user.type(password, "a new password");
    await user.clear(screen.getByLabelText("Repeat password"));
    await user.type(screen.getByLabelText("Repeat password"), "a new password");
    await user.click(screen.getByRole("button", { name: "Save" }));
    expect(await screen.findByText("The password is set")).toBeVisible();
    await user.type(await screen.findByLabelText("Code of the authenticator app"), "123456");
    await user.click(screen.getByRole("button", { name: "Log in" }));
    expect(await screen.findByText("No campaigns")).toBeVisible();
    expect(router.state.location.pathname).toBe("/");
    expect(sent.filter(({ method }) => method === "PUT").map(({ body }) => body)).toEqual([
      { password: "too short" },
      { password: "a new password" },
    ]);
  });

  test("of a user who has one already is a change", async () => {
    answer({ "GET /password-links/abc": { username: "maria", is_new: false, min_length: 12 } });
    open("/password/abc");
    expect(await screen.findByRole("heading", { level: 1, name: "Change the password" })).toBeInTheDocument();
  });

  test("with a link that is no longer valid leads to the login", async () => {
    answer({ ...NOBODY, "GET /password-links/old": refusal(404, "Not found") });
    const { user, router } = open("/password/old");
    expect(await screen.findByRole("alert")).toHaveTextContent("This link is no longer valid.");
    await user.click(screen.getByRole("button", { name: "Log in" }));
    expect(await screen.findByLabelText("Username")).toBeVisible();
    expect(router.state.location.pathname).toBe("/");
  });

  test("can begin again with the password", async () => {
    answer({ ...NOBODY, "GET /password-links/abc": { username: "maria", is_new: false, min_length: 12 }, "PUT /password-links/abc": HALF });
    const { user, router } = open("/password/abc");
    await user.type(await screen.findByLabelText("New password (at least 12 characters)"), "a new password");
    await user.type(screen.getByLabelText("Repeat password"), "a new password");
    await user.click(screen.getByRole("button", { name: "Save" }));
    await user.click(await screen.findByRole("button", { name: "Back" }));
    expect(await screen.findByLabelText("Username")).toBeVisible();
    expect(router.state.location.pathname).toBe("/");
  });
});

describe("own second factor", () => {
  const passkey = (id: number, name: string) => ({
    id,
    name,
    created_at: "2026-12-01T10:00:00Z",
    last_used_at: null,
  });
  const FACTOR: SecondFactor = {
    passkeys: [passkey(1, "Laptop")],
    app_since: null,
    recovery_codes: 8,
    passkey_host: "localhost",
  };

  test("the last factor cannot be removed", async () => {
    answer({ "GET /session": MANAGER, "GET /me/second-factor": FACTOR });
    open("/me/second-factor");
    expect(await screen.findByRole("button", { name: "Remove" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Rename" })).toBeEnabled();
  });

  test("a passkey is removed with the password", async () => {
    let factor: SecondFactor = { ...FACTOR, passkeys: [passkey(1, "Laptop"), passkey(2, "Phone")] };
    const sent = answer({
      "GET /session": MANAGER,
      "GET /me/second-factor": () => factor,
      "DELETE /me/passkeys/2": ({ body }) => {
        if ((body as { current_password: string }).current_password !== "right") {
          const fields = { current_password: "The password is wrong" };
          return refusal(422, "Please check the marked fields", fields);
        }
        factor = FACTOR;
        return null;
      },
    });
    const { user } = open("/me/second-factor");
    const row = (await screen.findByText("Phone")).closest("tr")!;
    await user.click(within(row).getByRole("button", { name: "Remove" }));
    const dialog = await screen.findByRole("dialog", { name: "Remove passkey" });
    await user.type(within(dialog).getByLabelText(/^Current password/), "wrong");
    await user.click(within(dialog).getByRole("button", { name: "Remove" }));
    expect(await within(dialog).findByText("The password is wrong")).toBeVisible();
    await user.clear(within(dialog).getByLabelText(/^Current password/));
    await user.type(within(dialog).getByLabelText(/^Current password/), "right");
    await user.click(within(dialog).getByRole("button", { name: "Remove" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(screen.queryByText("Phone")).not.toBeInTheDocument();
    expect(sent.filter(({ method }) => method === "DELETE")).toHaveLength(2);
  });

  test("an app is set up in two steps, and new codes are shown once", async () => {
    const sent = answer({
      "GET /session": MANAGER,
      "GET /me/second-factor": FACTOR,
      "POST /me/app": { key: "ABCDEFGH", qr: "<svg/>" },
      "PUT /me/app": null,
      "POST /me/recovery-codes": { codes: ["aaaa-bbbb"] },
    });
    const { user } = open("/me/second-factor");
    await user.click(await screen.findByRole("button", { name: "Set up" }));
    await user.type(await screen.findByLabelText(/^Current password/), "right");
    await user.click(screen.getByRole("button", { name: "Continue" }));
    await user.type(await screen.findByLabelText(/^Code of the app/), "123456");
    await user.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Set up" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(sent.find(({ method }) => method === "PUT")?.body).toEqual({ code: "123456" });

    await user.click(screen.getByRole("button", { name: "New recovery codes" }));
    await user.type(await screen.findByLabelText(/^Current password/), "right");
    await user.click(screen.getByRole("button", { name: "Continue" }));
    expect(await screen.findByRole("textbox", { name: "Recovery codes" })).toHaveValue("aaaa-bbbb");
    await user.click(within(screen.getByRole("dialog")).getAllByRole("button", { name: "Close" })[0]!);
    await waitFor(() => expect(screen.queryByRole("textbox")).not.toBeInTheDocument());
  });

  test("administrators reset the second factor of somebody else", async () => {
    const person = (id: number, username: string) => ({
      id,
      username,
      name: "",
      email: `${username}@example.com`,
      has_password: true,
      has_second_factor: true,
      permissions: [],
      linked_at: "2026-12-01T10:00:00Z",
      last_login_at: null,
    });
    const sent = answer({
      "GET /session": { ...MANAGER, is_admin: true },
      "GET /accounts/2/users": { users: [person(2, "maria"), person(5, "adam")], grantable: [] },
      "DELETE /accounts/2/users/5/second-factor": null,
    });
    const { user } = open("/access");
    await user.click(await screen.findByRole("button", { name: "More actions for maria" }));
    const own = await screen.findByRole("menuitem", { name: "Reset second factor" });
    expect(own).toHaveAttribute("aria-disabled", "true");
    await user.keyboard("{Escape}");
    await user.click(screen.getByRole("button", { name: "More actions for adam" }));
    await user.click(await screen.findByRole("menuitem", { name: "Reset second factor" }));
    await user.click(await screen.findByRole("button", { name: "Reset" }));
    expect(await screen.findByText("Second factor reset")).toBeVisible();
    expect(sent.filter(({ method }) => method === "DELETE")).toHaveLength(1);
  });
});

describe("setup", () => {
  const START = { "GET /start": { needs_setup: true, passkey_host: null } };
  const CHECK: SystemCheck = {
    postgres: null,
    redis: null,
    storage: null,
    password_min_length: 12,
    timezones: ["Asia/Tokyo", "Europe/Stockholm", "UTC", browserTimezone()].filter(
      (name, index, all) => all.indexOf(name) === index,
    ),
  };

  test("every address leads there, but only the link in the log leads further", async () => {
    answer({ ...NOBODY, ...START });
    const { router } = open("/campaigns");
    expect(await screen.findByText("Open the link in the log of the server")).toBeVisible();
    expect(router.state.location.pathname).toBe("/setup");
    expect(screen.queryByLabelText("Username")).not.toBeInTheDocument();
  });

  test("the first administrator is created with the timezone of the browser", async () => {
    const sent = answer({
      ...START,
      "GET /setup/c0de": CHECK,
      "POST /setup/c0de": { ...HALF, username: "root", is_new: true, has_app: false },
    });
    const { user } = open("/setup/c0de");
    const parts = await screen.findByRole("list", { name: "System check" });
    expect(within(parts).getAllByText("Works")).toHaveLength(3);
    expect(screen.getByLabelText("Timezone")).toHaveValue(browserTimezone());
    await user.selectOptions(screen.getByLabelText("Timezone"), "Asia/Tokyo");
    await user.type(screen.getByLabelText("Username"), "root");
    await user.type(screen.getByLabelText("Email address"), "root@example.com");
    await user.type(screen.getByLabelText("Password (at least 12 characters)"), "a long password");
    await user.click(screen.getByRole("button", { name: "Create administrator" }));
    expect(await screen.findByRole("button", { name: "Authenticator app" })).toBeVisible();
    expect(sent.find(({ method }) => method === "POST")?.body).toEqual({
      username: "root",
      email: "root@example.com",
      password: "a long password",
      timezone: "Asia/Tokyo",
    });
  });

  test("what does not work is shown", async () => {
    let storage: string | null = "connection refused";
    answer({ ...START, "GET /setup/c0de": () => ({ ...CHECK, storage }) });
    const { user } = open("/setup/c0de");
    expect(await screen.findByText("connection refused")).toBeVisible();
    storage = null;
    await user.click(screen.getByRole("button", { name: "Check again" }));
    await waitFor(() => expect(screen.queryByText("connection refused")).not.toBeInTheDocument());
  });

  test("a wrong link says so, and the page is gone after the setup", async () => {
    answer({ ...START, "GET /setup/wrong": refusal(409, "This link is no longer valid") });
    const { unmount } = open("/setup/wrong");
    expect(await screen.findByText("This link is no longer valid")).toBeVisible();
    unmount();
    answer({ ...NOBODY, "GET /setup/old": refusal(409, "This link is no longer valid") });
    const { router } = open("/setup/old");
    expect(await screen.findByRole("button", { name: "Log in" })).toBeVisible();
    expect(router.state.location.pathname).toBe("/");
  });
});

test("every request says where the browser is", async () => {
  const seen: (string | null)[] = [];
  const { server } = await import("@/test/setup");
  answer({ ...NOBODY });
  server.events.on("request:start", ({ request }) => void seen.push(request.headers.get("X-Timezone")));
  open("/");
  await screen.findByLabelText("Username");
  server.events.removeAllListeners();
  expect(seen.length).toBeGreaterThan(0);
  expect(new Set(seen)).toEqual(new Set([browserTimezone()]));
});
