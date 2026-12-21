import { screen, waitFor, within } from "@testing-library/react";
import { describe, expect, test } from "vitest";

import type { AccountUser } from "@/api/types/AccountUser";
import type { AccountUsers } from "@/api/types/AccountUsers";
import type { Current } from "@/api/types/Current";
import type { Permission } from "@/api/types/Permission";
import { answer, MANAGER, open, type Sent } from "@/test/app";

const ADMIN: Current = {
  ...MANAGER,
  is_admin: true,
  account: { id: 1, kind: "admin", name: "Administrator account", entity_id: null, has_other_accounts: true },
};

const person = (id: number, username: string, more: Partial<AccountUser> = {}): AccountUser => ({
  id,
  username,
  name: "",
  email: `${username}@example.com`,
  has_password: true,
  has_second_factor: true,
  permissions: [],
  linked_at: "2026-12-01T10:00:00Z",
  last_login_at: null,
  ...more,
});

const usersOf = (users: AccountUser[], grantable: Permission[] = []): AccountUsers => ({
  account: "Northern Media",
  kind: "manager",
  users,
  grantable,
});

type User = ReturnType<typeof open>["user"];

/** The usernames in the list, from top to bottom. */
function usernames() {
  return within(screen.getByRole("table", { name: "Users" }))
    .getAllByRole("row")
    .slice(1)
    .map((row) => within(row).getAllByRole("cell")[0]?.querySelector("[title]")?.textContent);
}

/** Opens the menu of a user. */
async function actions(user: User, name: string) {
  await user.click(await screen.findByRole("button", { name: `More actions for ${name}` }));
  return within(await screen.findByRole("menu"));
}

/** Answers the question that is open. */
async function reply(user: User, button: string) {
  const dialog = await screen.findByRole("alertdialog");
  await user.click(within(dialog).getByRole("button", { name: button }));
  await waitFor(() => expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument());
}

const pathsOf = (sent: Sent[], method: string) =>
  sent.filter((call) => call.method === method).map(({ path }) => path);

describe("the users of the own account", () => {
  test("are listed by username, email and last login", async () => {
    answer({
      "GET /session": MANAGER,
      "GET /accounts/2/users": usersOf([
        person(5, "eva", { name: "Eva", last_login_at: "2026-12-18T09:30:00Z" }),
        person(2, "maria", { email: "a@example.com" }),
        person(6, "adam"),
      ]),
    });
    const { user } = open("/access");
    expect(await screen.findByRole("heading", { level: 1, name: "User access" })).toBeVisible();
    await screen.findByRole("table", { name: "Users" });
    expect(usernames()).toEqual(["adam", "eva", "maria"]);
    const table = within(screen.getByRole("table", { name: "Users" }));
    expect(table.getByText("Eva")).toBeVisible();
    await user.click(table.getByRole("button", { name: "Email" }));
    expect(usernames()).toEqual(["maria", "adam", "eva"]);
    await user.click(table.getByRole("button", { name: "Last logged in" }));
    expect(usernames()).toEqual(["maria", "adam", "eva"]);
    await user.click(table.getByRole("button", { name: "Last logged in" }));
    expect(usernames()).toEqual(["eva", "maria", "adam"]);
    expect(table.getAllByText("-")).toHaveLength(2);
  });

  test("of an administrator have their own title", async () => {
    answer({ "GET /session": ADMIN, "GET /session/accounts": [], "GET /accounts/1/users": usersOf([]) });
    open("/access");
    expect(await screen.findByRole("heading", { level: 1, name: "Administrator access" })).toBeVisible();
    expect(await screen.findByText("No users")).toBeVisible();
  });
});

describe("adding a user", () => {
  test("somebody new needs a name and an email address", async () => {
    let users = [person(2, "maria")];
    const sent = answer({
      "GET /session": MANAGER,
      "GET /accounts/2/users": () => usersOf(users),
      "GET /users": [],
      "POST /accounts/2/users": ({ body }) => {
        users = [...users, person(7, (body as { username: string }).username)];
        return { id: 7, is_new: true, password_link: null };
      },
    });
    const { user } = open("/access");
    await user.click(await screen.findByRole("button", { name: "Add user" }));
    const dialog = within(await screen.findByRole("dialog", { name: "Add user" }));
    const username = dialog.getByRole("textbox", { name: "Username" });
    // One letter is not enough to look for somebody.
    await user.type(username, "n");
    expect(pathsOf(sent, "GET").filter((path) => path.startsWith("/users"))).toEqual([]);
    await user.type(username, "ina");
    await waitFor(() => expect(pathsOf(sent, "GET")).toContain("/users?query=nina"));
    expect(dialog.queryByText("Existing users")).not.toBeInTheDocument();
    // There is nothing to give.
    expect(dialog.queryByText("Permissions")).not.toBeInTheDocument();
    await user.type(dialog.getByRole("textbox", { name: "Name" }), "Nina");
    await user.type(dialog.getByRole("textbox", { name: "Email" }), "nina@example.com");
    await user.click(dialog.getByRole("button", { name: "Add user" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(screen.getByText("User added")).toBeVisible();
    expect(usernames()).toEqual(["maria", "nina"]);
    // An email was sent, so there is no link to show.
    expect(screen.queryByRole("textbox", { name: "Link" })).not.toBeInTheDocument();
    expect(sent.find(({ method }) => method === "POST")?.body).toEqual({
      username: "nina",
      name: "Nina",
      email: "nina@example.com",
      permissions: [],
    });
  });

  test("somebody who has a user already is chosen by name, and gets permissions", async () => {
    const sent = answer({
      "GET /session": MANAGER,
      "GET /accounts/2/users": usersOf([], ["zone_add", "zone_edit"]),
      "GET /users": [
        { id: 5, username: "adam", name: "Adam" },
        { id: 6, username: "adele", name: "" },
      ],
      "POST /accounts/2/users": { id: 5, is_new: false, password_link: null },
    });
    const { user } = open("/access");
    await user.click(await screen.findByRole("button", { name: "Add user" }));
    const dialog = within(await screen.findByRole("dialog", { name: "Add user" }));
    await user.type(dialog.getByRole("textbox", { name: "Username" }), "ad");
    expect(await dialog.findByRole("button", { name: "adam (Adam)" })).toBeVisible();
    await user.click(dialog.getByRole("button", { name: "adele" }));
    // Somebody without a name is known by the username.
    expect(await dialog.findByText("adele", { selector: "p" })).toBeVisible();
    expect(dialog.queryByRole("button", { name: "adam (Adam)" })).not.toBeInTheDocument();
    const username = dialog.getByRole("textbox", { name: "Username" });
    await user.clear(username);
    await user.type(username, "adam");
    expect(await dialog.findByText("Adam", { selector: "p" })).toBeVisible();
    expect(dialog.queryByRole("textbox", { name: "Email" })).not.toBeInTheDocument();
    await user.click(dialog.getByRole("checkbox", { name: "Add zones" }));
    await user.click(dialog.getByRole("checkbox", { name: "Edit zones" }));
    await user.click(dialog.getByRole("checkbox", { name: "Add zones" }));
    await user.click(dialog.getByRole("button", { name: "Add user" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(sent.find(({ method }) => method === "POST")?.body).toEqual({
      username: "adam",
      name: "",
      email: "",
      permissions: ["zone_edit"],
    });
  });

  test("a link to set a password is shown if no email could be sent, until it is closed", async () => {
    answer({
      "GET /session": MANAGER,
      "GET /accounts/2/users": usersOf([]),
      "GET /users": [],
      "POST /accounts/2/users": { id: 7, is_new: true, password_link: "https://ads.example/password/x" },
    });
    const { user } = open("/access");
    await user.click(await screen.findByRole("button", { name: "Add user" }));
    const dialog = within(await screen.findByRole("dialog", { name: "Add user" }));
    await user.type(dialog.getByRole("textbox", { name: "Username" }), "x");
    await user.type(dialog.getByRole("textbox", { name: "Name" }), "Xavier");
    await user.type(dialog.getByRole("textbox", { name: "Email" }), "x@example.com");
    await user.click(dialog.getByRole("button", { name: "Add user" }));
    const link = within(await screen.findByRole("dialog", { name: "Link to set a password" }));
    expect(link.getByRole("textbox", { name: "Link" })).toHaveValue("https://ads.example/password/x");
    await user.click(link.getByRole("button", { name: "Close" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
  });
});

describe("a user of the account", () => {
  test("gets other permissions, unless the dialog is closed without saving", async () => {
    let users = [person(5, "adam", { permissions: ["zone_add"] })];
    const sent = answer({
      "GET /session": MANAGER,
      "GET /accounts/2/users": () => usersOf(users, ["zone_add", "zone_edit"]),
      "PUT /accounts/2/users/5": ({ body }) => {
        users = [{ ...users[0]!, ...(body as object) }];
        return {};
      },
    });
    const { user } = open("/access");
    await user.click((await actions(user, "adam")).getByRole("menuitem", { name: "Permissions" }));
    let dialog = within(await screen.findByRole("dialog", { name: "Permissions of adam" }));
    await user.click(dialog.getByRole("checkbox", { name: "Edit zones" }));
    await user.click(dialog.getByRole("button", { name: "Close" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(pathsOf(sent, "PUT")).toEqual([]);

    await user.click((await actions(user, "adam")).getByRole("menuitem", { name: "Permissions" }));
    dialog = within(await screen.findByRole("dialog", { name: "Permissions of adam" }));
    // What was not saved is gone.
    expect(dialog.getByRole("checkbox", { name: "Edit zones" })).not.toBeChecked();
    await user.click(dialog.getByRole("checkbox", { name: "Edit zones" }));
    await user.click(dialog.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(screen.getByText("Saved")).toBeVisible();
    expect(sent.find(({ method }) => method === "PUT")?.body).toEqual({ permissions: ["zone_add", "zone_edit"] });
  });

  test("gets a link to set a password, by email if there is one", async () => {
    const sent = answer({
      "GET /session": MANAGER,
      "GET /accounts/2/users": usersOf([person(2, "maria"), person(5, "adam"), person(6, "eva")]),
      "POST /accounts/2/users/5/password-links": { password_link: null },
      "POST /accounts/2/users/6/password-links": { password_link: "https://ads.example/password/x" },
    });
    const { user } = open("/access");
    // Nobody sends a link to themselves, and there is nothing to give.
    const own = await actions(user, "maria");
    expect(own.queryByRole("menuitem", { name: "Password link" })).not.toBeInTheDocument();
    expect(own.queryByRole("menuitem", { name: "Permissions" })).not.toBeInTheDocument();
    // Only administrators reset a second factor.
    expect(own.queryByRole("menuitem", { name: "Reset second factor" })).not.toBeInTheDocument();
    await user.keyboard("{Escape}");
    await user.click((await actions(user, "adam")).getByRole("menuitem", { name: "Password link" }));
    expect(await screen.findByText("Email sent")).toBeVisible();
    await user.click((await actions(user, "eva")).getByRole("menuitem", { name: "Password link" }));
    expect(await screen.findByRole("textbox", { name: "Link" })).toHaveValue("https://ads.example/password/x");
    expect(pathsOf(sent, "POST")).toEqual([
      "/accounts/2/users/5/password-links",
      "/accounts/2/users/6/password-links",
    ]);
  });

  test("is only changed by an administrator after asking", async () => {
    let users = [person(2, "maria"), person(5, "adam"), person(6, "eva", { has_second_factor: false })];
    const sent = answer({
      "GET /session": ADMIN,
      "GET /session/accounts": [],
      "GET /accounts/1/users": () => usersOf(users),
      "DELETE /accounts/1/users/5/second-factor": () => {
        users = users.map((other) => (other.id === 5 ? { ...other, has_second_factor: false } : other));
        return {};
      },
      "DELETE /accounts/1/users/5": () => {
        users = users.filter(({ id }) => id !== 5);
        return {};
      },
    });
    const { user } = open("/access");
    const own = await actions(user, "maria");
    expect(own.getByRole("menuitem", { name: "Reset second factor" })).toHaveAttribute("aria-disabled", "true");
    await user.keyboard("{Escape}");
    const without = await actions(user, "eva");
    expect(without.getByRole("menuitem", { name: "Reset second factor" })).toHaveAttribute("aria-disabled", "true");
    await user.keyboard("{Escape}");

    await user.click((await actions(user, "adam")).getByRole("menuitem", { name: "Reset second factor" }));
    expect(await screen.findByRole("alertdialog")).toHaveTextContent("Reset the second factor of adam?");
    await reply(user, "Cancel");
    await user.click((await actions(user, "adam")).getByRole("menuitem", { name: "Remove" }));
    expect(await screen.findByRole("alertdialog")).toHaveTextContent("Remove adam from this account?");
    await reply(user, "Cancel");
    expect(pathsOf(sent, "DELETE")).toEqual([]);

    await user.click((await actions(user, "adam")).getByRole("menuitem", { name: "Reset second factor" }));
    await reply(user, "Reset");
    expect(await screen.findByText("Second factor reset")).toBeVisible();
    // The open menu follows the list once it has been loaded again.
    const reset = (await actions(user, "adam")).getByRole("menuitem", { name: "Reset second factor" });
    await waitFor(() => expect(reset).toHaveAttribute("aria-disabled", "true"));
    await user.click(screen.getByRole("menuitem", { name: "Remove" }));
    await reply(user, "Remove");
    expect(await screen.findByText("User removed")).toBeVisible();
    await waitFor(() => expect(usernames()).toEqual(["eva", "maria"]));
    expect(pathsOf(sent, "DELETE")).toEqual(["/accounts/1/users/5/second-factor", "/accounts/1/users/5"]);
  });
});
