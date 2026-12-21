import { screen, waitFor } from "@testing-library/react";
import { describe, expect, test } from "vitest";

import { answer, MANAGER, open, refusal, type Sent } from "@/test/app";

type User = ReturnType<typeof open>["user"];

/** Saves the form, and gives what was sent once everything is loaded again. */
async function save(user: User, sent: Sent[]) {
  const saves = () => sent.filter(({ method }) => method === "PUT");
  const before = saves().length;
  const button = screen.getByRole("button", { name: "Save changes" });
  await user.click(button);
  await waitFor(() => expect(saves()).toHaveLength(before + 1));
  await waitFor(() => expect(button).toBeEnabled());
  return saves().at(-1);
}

describe("the own user", () => {
  test("changes the full name, but not the username", async () => {
    const sent = answer({ "GET /session": MANAGER, "PUT /me/name": {} });
    const { user } = open("/me");
    const name = await screen.findByRole("textbox", { name: "Full name" });
    expect(name).toHaveValue("Maria");
    expect(screen.getByText("maria", { selector: "p" })).toBeVisible();
    expect(screen.queryByRole("textbox", { name: "Username" })).not.toBeInTheDocument();
    await user.clear(name);
    await user.type(name, "Maria Svensson");
    expect(await save(user, sent)).toMatchObject({ path: "/me/name", body: { name: "Maria Svensson" } });
  });

  test("changes the email address with the current password", async () => {
    const sent = answer({ "GET /session": MANAGER, "PUT /me/email": {} });
    const { user } = open("/me/email");
    const email = await screen.findByRole("textbox", { name: "Email" });
    expect(email).toHaveValue("maria@example.com");
    await user.clear(email);
    await user.type(email, "maria@northern.example");
    await user.type(screen.getByLabelText(/^Current password/), "old secret");
    expect(await save(user, sent)).toMatchObject({
      path: "/me/email",
      body: { email: "maria@northern.example", current_password: "old secret" },
    });
    expect(screen.getByLabelText(/^Current password/)).toHaveValue("");
  });

  test("forgets the passwords once they are saved", async () => {
    const sent = answer({ "GET /session": MANAGER, "PUT /me/password": {} });
    const { user } = open("/me/password");
    const fields = [/^Current password/, /^New password/, /^Repeat password/];
    await screen.findByLabelText(fields[0] as RegExp);
    for (const [index, label] of fields.entries()) {
      await user.type(screen.getByLabelText(label), index === 0 ? "old secret" : "a long new secret");
    }
    expect(await save(user, sent)).toMatchObject({
      body: { current_password: "old secret", password: "a long new secret" },
    });
    for (const label of fields) expect(screen.getByLabelText(label)).toHaveValue("");
  });

  test("a new password is only sent if it was typed the same twice", async () => {
    const sent = answer({ "GET /session": MANAGER, "PUT /me/password": {} });
    const { user } = open("/me/password");
    const password = await screen.findByLabelText(/^New password \(at least 12 characters\)/);
    await user.type(screen.getByLabelText(/^Current password/), "old secret");
    await user.type(password, "a long new secret");
    await user.type(screen.getByLabelText(/^Repeat password/), "a long new secrte");
    await user.click(screen.getByRole("button", { name: "Save changes" }));
    expect(await screen.findByText("The passwords do not match")).toBeVisible();
    expect(screen.getByRole("alert")).toHaveTextContent("Please check the marked fields");
    expect(screen.getByLabelText(/^Repeat password/)).toHaveFocus();
    expect(sent.filter(({ method }) => method === "PUT")).toEqual([]);

    await user.clear(screen.getByLabelText(/^Repeat password/));
    await user.type(screen.getByLabelText(/^Repeat password/), "a long new secret");
    // The username is there for password managers.
    expect(document.querySelector('input[autocomplete="username"]')).toHaveValue("maria");
    expect(await save(user, sent)).toMatchObject({
      path: "/me/password",
      body: { current_password: "old secret", password: "a long new secret" },
    });
    expect(screen.queryByText("The passwords do not match")).not.toBeInTheDocument();
  });

  test("a password that the server refuses says why", async () => {
    answer({
      "GET /session": MANAGER,
      "PUT /me/password": refusal(422, "Please check the marked fields", { current_password: "Wrong password" }),
    });
    const { user } = open("/me/password");
    await user.type(await screen.findByLabelText(/^Current password/), "wrong");
    await user.type(screen.getByLabelText(/^New password \(at least 12 characters\)/), "a long new secret");
    await user.type(screen.getByLabelText(/^Repeat password/), "a long new secret");
    await user.click(screen.getByRole("button", { name: "Save changes" }));
    expect(await screen.findByText("Wrong password")).toBeVisible();
    expect(screen.getByLabelText(/^Current password/)).toHaveFocus();
  });
});
