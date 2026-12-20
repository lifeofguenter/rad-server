import { screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";

import type { OwnPasskey } from "@/api/types/OwnPasskey";
import type { SecondFactor } from "@/api/types/SecondFactor";
import { formatMoment } from "@/lib/format";
import { answer, MANAGER, open, refusal } from "@/test/app";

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
  credentials.create.mockReset().mockResolvedValue({ toJSON: () => ({ id: "signed" }) });
});
afterEach(() => vi.unstubAllGlobals());

const passkey = (id: number, name: string, more: Partial<OwnPasskey> = {}): OwnPasskey => ({
  id,
  name,
  created_at: "2026-12-01T10:00:00Z",
  last_used_at: null,
  ...more,
});

const FACTOR: SecondFactor = {
  passkeys: [passkey(1, "Laptop")],
  app_since: null,
  recovery_codes: 8,
  passkey_host: "localhost",
};

/** Answers with what the server knows now, which the changes of a test may change. */
function serve(factor: SecondFactor, more: Parameters<typeof answer>[0] = {}) {
  return answer({ "GET /session": MANAGER, "GET /me/second-factor": () => factor, ...more });
}

const card = (title: string) => within(screen.getByRole("region", { name: title }));

describe("the own second factor", () => {
  test("adds a passkey with a name, after the password", async () => {
    offerPasskeys();
    let factor = FACTOR;
    const sent = serve(factor, {
      "GET /me/second-factor": () => factor,
      "POST /me/passkeys/options": { publicKey: { challenge: "new" } },
      "POST /me/passkeys": () => {
        factor = { ...FACTOR, passkeys: [passkey(1, "Laptop"), passkey(2, "Phone")] };
        return null;
      },
    });
    const { user } = open("/me/second-factor");
    await user.click(await screen.findByRole("button", { name: "Add passkey" }));
    const dialog = within(await screen.findByRole("dialog", { name: "Add passkey" }));
    await user.type(dialog.getByRole("textbox", { name: "Name" }), "Phone");
    await user.type(dialog.getByLabelText(/^Current password/), "right");
    await user.click(dialog.getByRole("button", { name: "Add passkey" }));
    expect(await screen.findByText("Passkey added")).toBeVisible();
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(await screen.findByText("Phone")).toBeVisible();
    expect(credentials.create).toHaveBeenCalledWith({ publicKey: { challenge: "new" } });
    expect(sent.filter(({ method }) => method === "POST").map(({ path, body }) => [path, body])).toEqual([
      ["/me/passkeys/options", { current_password: "right" }],
      ["/me/passkeys", { name: "Phone", credential: { id: "signed" } }],
    ]);
  });

  test("a passkey the device has already is not added again", async () => {
    offerPasskeys();
    credentials.create.mockImplementation(() => Promise.reject(new DOMException("exists", "InvalidStateError")));
    const sent = serve(FACTOR, { "POST /me/passkeys/options": { publicKey: { challenge: "new" } } });
    const { user } = open("/me/second-factor");
    await user.click(await screen.findByRole("button", { name: "Add passkey" }));
    const dialog = within(await screen.findByRole("dialog", { name: "Add passkey" }));
    await user.type(dialog.getByLabelText(/^Current password/), "right");
    await user.click(dialog.getByRole("button", { name: "Add passkey" }));
    expect(await dialog.findByRole("alert")).toHaveTextContent("This device has a passkey already");
    expect(sent.filter(({ path }) => path === "/me/passkeys")).toEqual([]);
  });

  test("renames a passkey", async () => {
    let factor = FACTOR;
    const sent = serve(factor, {
      "GET /me/second-factor": () => factor,
      "PUT /me/passkeys/1": ({ body }) => {
        factor = { ...FACTOR, passkeys: [passkey(1, (body as { name: string }).name)] };
        return null;
      },
    });
    const { user } = open("/me/second-factor");
    await user.click(await screen.findByRole("button", { name: "Rename" }));
    const dialog = within(await screen.findByRole("dialog", { name: "Rename passkey" }));
    const name = dialog.getByRole("textbox", { name: /^Name/ });
    expect(name).toHaveValue("Laptop");
    await user.clear(name);
    await user.type(name, "Work laptop");
    await user.type(dialog.getByLabelText(/^Current password/), "right");
    await user.click(dialog.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(await screen.findByText("Work laptop")).toBeVisible();
    expect(sent.find(({ method }) => method === "PUT")?.body).toEqual({
      name: "Work laptop",
      current_password: "right",
    });
  });

  test("sorts the passkeys by when they were added and last used", async () => {
    serve({
      ...FACTOR,
      passkeys: [
        passkey(1, "Laptop", { created_at: "2026-12-03T10:00:00Z", last_used_at: "2026-12-04T10:00:00Z" }),
        passkey(2, "Phone", { created_at: "2026-12-01T10:00:00Z" }),
      ],
    });
    const { user } = open("/me/second-factor");
    const table = within(await screen.findByRole("table", { name: "Passkeys" }));
    const names = () =>
      table
        .getAllByRole("row")
        .slice(1)
        .map((row) => within(row).getAllByRole("cell")[0]?.textContent);
    expect(names()).toEqual(["Laptop", "Phone"]);
    expect(table.getAllByText("-")).toHaveLength(1);
    expect(table.getByText(formatMoment("2026-12-04T10:00:00Z"))).toBeVisible();
    await user.click(table.getByRole("button", { name: "Added" }));
    expect(names()).toEqual(["Phone", "Laptop"]);
    await user.click(table.getByRole("button", { name: "Last used" }));
    expect(names()).toEqual(["Phone", "Laptop"]);
    await user.click(table.getByRole("button", { name: "Last used" }));
    expect(names()).toEqual(["Laptop", "Phone"]);
  });

  test("passkeys cannot be added where they do not work, and are not mentioned where there are none", async () => {
    serve({ ...FACTOR, passkey_host: "ads.example" });
    const { unmount } = open("/me/second-factor");
    expect(await screen.findByRole("region", { name: "Passkeys" })).toBeVisible();
    expect(screen.queryByRole("button", { name: "Add passkey" })).not.toBeInTheDocument();
    unmount();
    serve({ ...FACTOR, passkeys: [], app_since: "2026-11-02T08:00:00Z", passkey_host: null });
    open("/me/second-factor");
    expect(await screen.findByRole("region", { name: "Authenticator app" })).toBeVisible();
    expect(screen.queryByRole("region", { name: "Passkeys" })).not.toBeInTheDocument();
  });

  test("with only the app, the app can be replaced but not removed", async () => {
    serve({ ...FACTOR, passkeys: [], app_since: "2026-11-02T08:00:00Z" });
    open("/me/second-factor");
    await screen.findByRole("region", { name: "Authenticator app" });
    const app = card("Authenticator app");
    expect(app.getByText(formatMoment("2026-11-02T08:00:00Z"))).toBeVisible();
    expect(app.getByRole("button", { name: "Replace" })).toBeEnabled();
    expect(app.getByRole("button", { name: "Remove" })).toBeDisabled();
    expect(card("Passkeys").getByText("No passkeys")).toBeVisible();
    expect(card("Recovery codes").getByText("8")).toBeVisible();
  });

  test("removes the app with the password when there is a passkey besides", async () => {
    let factor: SecondFactor = { ...FACTOR, app_since: "2026-11-02T08:00:00Z" };
    const sent = serve(factor, {
      "GET /me/second-factor": () => factor,
      "DELETE /me/app": ({ body }) => {
        if ((body as { current_password: string }).current_password !== "right") {
          return refusal(422, "Please check the marked fields", { current_password: "The password is wrong" });
        }
        factor = FACTOR;
        return null;
      },
    });
    const { user } = open("/me/second-factor");
    await screen.findByRole("region", { name: "Authenticator app" });
    await user.click(card("Authenticator app").getByRole("button", { name: "Remove" }));
    const dialog = within(await screen.findByRole("dialog", { name: "Remove authenticator app" }));
    expect(dialog.queryByText("Laptop")).not.toBeInTheDocument();
    await user.type(dialog.getByLabelText(/^Current password/), "wrong");
    await user.click(dialog.getByRole("button", { name: "Remove" }));
    expect(await dialog.findByText("The password is wrong")).toBeVisible();
    await user.clear(dialog.getByLabelText(/^Current password/));
    await user.type(dialog.getByLabelText(/^Current password/), "right");
    await user.click(dialog.getByRole("button", { name: "Remove" }));
    expect(await screen.findByText("Removed")).toBeVisible();
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(await card("Authenticator app").findByText("No")).toBeVisible();
    expect(sent.filter(({ method }) => method === "DELETE").map(({ body }) => body)).toEqual([
      { current_password: "wrong" },
      { current_password: "right" },
    ]);
  });
});
