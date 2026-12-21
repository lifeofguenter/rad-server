import { screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";

import type { SecondHalf } from "@/api/types/SecondHalf";
import { answer, MANAGER, open, refusal } from "@/test/app";

const NOBODY = { "GET /session": () => refusal(401, "Please log in") };

const HALF: SecondHalf = {
  username: "maria",
  is_new: false,
  has_passkey: true,
  has_app: true,
  passkey_host: "localhost",
};

const credentials = { create: vi.fn(), get: vi.fn() };

/** jsdom has no passkeys. The browser passes on what it gets, and signs it. */
function offerPasskeys() {
  const same = (options: unknown) => options;
  vi.stubGlobal(
    "PublicKeyCredential",
    Object.assign(() => {}, { parseCreationOptionsFromJSON: same, parseRequestOptionsFromJSON: same }),
  );
  vi.stubGlobal("isSecureContext", true);
  Object.defineProperty(navigator, "credentials", { value: credentials, configurable: true });
}

beforeEach(() => {
  credentials.create.mockReset().mockResolvedValue({ toJSON: () => ({ id: "created" }) });
  credentials.get.mockReset().mockResolvedValue({ toJSON: () => ({ id: "signed" }) });
});
afterEach(() => {
  vi.unstubAllGlobals();
});

type User = ReturnType<typeof open>["user"];

/** Logs in with a password, after which the second step follows. */
async function typePassword(user: User) {
  await user.type(await screen.findByLabelText("Username"), "maria");
  await user.type(screen.getByLabelText("Password"), "a long password");
  await user.click(screen.getByRole("button", { name: "Log in" }));
}

/** Where the login leads, once it has loaded. */
const ZONES = { "GET /zones": [] };

describe("the password", () => {
  test("can be shown while it is typed", async () => {
    answer(NOBODY);
    const { user } = open("/");
    const password = await screen.findByLabelText("Password");
    const show = screen.getByRole("button", { name: "Show password" });
    expect(password).toHaveAttribute("type", "password");
    await user.click(show);
    expect(password).toHaveAttribute("type", "text");
    expect(show).toHaveAttribute("aria-pressed", "true");
    await user.click(show);
    expect(password).toHaveAttribute("type", "password");
  });
});

describe("the second step", () => {
  test("offers a passkey before the app, and the passkey is a whole second factor", async () => {
    offerPasskeys();
    const sent = answer({
      ...NOBODY,
      ...ZONES,
      "POST /session": HALF,
      "POST /session/second-factor/passkey": { publicKey: { challenge: "second" } },
      "POST /session/second-factor": MANAGER,
    });
    const { user } = open("/zones");
    await typePassword(user);
    const passkey = await screen.findByRole("button", { name: "Use a passkey" });
    expect(screen.getByLabelText("Code of the authenticator app")).toBeVisible();
    await user.click(passkey);
    expect(await screen.findByText("No zones")).toBeVisible();
    expect(credentials.get).toHaveBeenCalledWith({ publicKey: { challenge: "second" } });
    expect(sent.filter(({ path }) => path === "/session/second-factor").map(({ body }) => body)).toEqual([
      { kind: "passkey", credential: { id: "signed" } },
    ]);
  });

  test("a passkey that the browser refuses leaves the second step open", async () => {
    offerPasskeys();
    credentials.get.mockImplementation(() => Promise.reject(new DOMException("cancelled", "NotAllowedError")));
    const sent = answer({
      ...NOBODY,
      "POST /session": { ...HALF, has_app: false },
      "POST /session/second-factor/passkey": { publicKey: { challenge: "second" } },
    });
    const { user } = open("/");
    await typePassword(user);
    await user.click(await screen.findByRole("button", { name: "Use a passkey" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("No passkey was used");
    expect(screen.getByRole("button", { name: "Use a passkey" })).toBeEnabled();
    expect(screen.queryByLabelText("Code of the authenticator app")).not.toBeInTheDocument();
    expect(sent.filter(({ path }) => path === "/session/second-factor")).toEqual([]);
  });

  test("somebody with only a passkey can use a recovery code instead, and change their mind", async () => {
    offerPasskeys();
    answer({ ...NOBODY, "POST /session": { ...HALF, has_app: false } });
    const { user } = open("/");
    await typePassword(user);
    await user.click(await screen.findByRole("button", { name: "Use a recovery code" }));
    expect(screen.getByLabelText("Recovery code")).toBeVisible();
    expect(screen.queryByRole("button", { name: "Use a passkey" })).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Use the second factor" }));
    expect(screen.getByRole("button", { name: "Use a passkey" })).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Back" }));
    expect(await screen.findByLabelText("Username")).toBeVisible();
  });

  test("somebody whose only factor does not work here needs a recovery code", async () => {
    const sent = answer({
      ...NOBODY,
      ...ZONES,
      "POST /session": { ...HALF, has_app: false, passkey_host: "ads.example" },
      "POST /session/second-factor": MANAGER,
    });
    const { user } = open("/zones");
    await typePassword(user);
    await user.type(await screen.findByLabelText("Recovery code"), "abcd-efgh");
    expect(screen.queryByRole("button", { name: "Use the second factor" })).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Log in" }));
    expect(await screen.findByText("No zones")).toBeVisible();
    expect(sent.filter(({ path }) => path === "/session/second-factor").map(({ body }) => body)).toEqual([
      { kind: "recovery_code", code: "abcd-efgh" },
    ]);
  });
});

describe("the first login", () => {
  const NEW = { ...HALF, is_new: true, has_passkey: false, has_app: false };

  test("can go back from the app to the choice, and from there to the password", async () => {
    offerPasskeys();
    answer({ ...NOBODY, "POST /session": NEW, "POST /session/new-factor/app": { key: "ABCDEFGHIJ", qr: "<svg/>" } });
    const { user } = open("/");
    await typePassword(user);
    expect(await screen.findByRole("button", { name: "Passkey" })).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Authenticator app" }));
    expect(await screen.findByRole("status", { name: "Key" })).toHaveTextContent("ABCD EFGH IJ");
    await user.click(screen.getByRole("button", { name: "Back" }));
    expect(await screen.findByRole("button", { name: "Authenticator app" })).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Back" }));
    expect(await screen.findByLabelText("Username")).toBeVisible();
  });

  test("says what went wrong while the factor is set up", async () => {
    let offers = 0;
    answer({
      ...NOBODY,
      "POST /session": NEW,
      "POST /session/new-factor/app": () =>
        ++offers === 1 ? refusal(409, "An app is being set up already") : { key: "ABCDEFGH", qr: "<svg/>" },
      "PUT /session/new-factor/app": refusal(422, "Please check the marked fields", { code: "The code is wrong" }),
    });
    const { user } = open("/");
    await typePassword(user);
    await user.click(await screen.findByRole("button", { name: "Authenticator app" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("An app is being set up already");
    await user.click(screen.getByRole("button", { name: "Authenticator app" }));
    await user.type(await screen.findByLabelText("Code of the authenticator app"), "111111");
    await user.click(screen.getByRole("button", { name: "Set up" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("The code is wrong");
  });

  test("says what went wrong when it is finished, and can finish again", async () => {
    let finishes = 0;
    answer({
      ...NOBODY,
      ...ZONES,
      "POST /session": NEW,
      "POST /session/new-factor/app": { key: "ABCDEFGH", qr: "<svg/>" },
      "PUT /session/new-factor/app": { codes: ["aaaa-bbbb"] },
      "POST /session/new-factor": () => (++finishes === 1 ? refusal(409, "Please try again") : MANAGER),
    });
    const { user } = open("/zones");
    await typePassword(user);
    await user.click(await screen.findByRole("button", { name: "Authenticator app" }));
    await user.type(await screen.findByLabelText("Code of the authenticator app"), "123456");
    await user.click(screen.getByRole("button", { name: "Set up" }));
    await user.click(await screen.findByRole("button", { name: "Continue" }));
    expect(await screen.findByText("Please try again")).toBeVisible();
    expect(screen.getByRole("textbox", { name: "Recovery codes" })).toHaveValue("aaaa-bbbb");
    await user.click(screen.getByRole("button", { name: "Continue" }));
    expect(await screen.findByText("No zones")).toBeVisible();
  });

  test("that took too long begins again", async () => {
    answer({
      ...NOBODY,
      "POST /session": NEW,
      "POST /session/new-factor/app": refusal(401, "This took too long. Please log in again"),
    });
    const { user } = open("/");
    await typePassword(user);
    await user.click(await screen.findByRole("button", { name: "Authenticator app" }));
    expect(await screen.findByText("This took too long. Please log in again")).toBeVisible();
    await waitFor(() => expect(screen.getByLabelText("Username")).toBeVisible());
  });
});
