import { screen, waitFor, within } from "@testing-library/react";
import { describe, expect, test } from "vitest";

import type { AccountUser } from "@/api/types/AccountUser";
import type { AdvertiserView } from "@/api/types/AdvertiserView";
import type { Current } from "@/api/types/Current";
import type { ManagerView } from "@/api/types/ManagerView";
import type { WebsiteView } from "@/api/types/WebsiteView";
import { answer, MANAGER, open, refusal } from "@/test/app";

const ADMIN: Current = {
  ...MANAGER,
  is_admin: true,
  account: { id: 1, kind: "admin", name: "Administrator account", entity_id: null, has_other_accounts: true },
};

const NORTH: ManagerView = {
  id: 1,
  account_id: 2,
  name: "Northern Media",
  status: "active",
  contact: "Nina",
  email: "nina@example.com",
  logout_url: "",
};

const SOUTH: ManagerView = { ...NORTH, id: 3, account_id: 6, name: "Southern Ads", status: "paused", contact: "" };

const ALPINE: AdvertiserView = {
  id: 4,
  account_id: 7,
  name: "Alpine Outfitters",
  contact: "",
  email: "",
  report: false,
  report_interval: 7,
  report_last_date: null,
  report_status_changes: false,
  one_campaign_per_page: false,
  comments: "",
};

const NEWS: WebsiteView = {
  id: 5,
  account_id: 8,
  name: "Daily News",
  url: "https://news.example",
  contact: "",
  email: "",
  comments: "",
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

/** The names in the first column, from top to bottom. */
function names(table: string) {
  return within(screen.getByRole("table", { name: table }))
    .getAllByRole("row")
    .slice(1)
    .map((row) => within(row).getAllByRole("cell")[1]?.textContent);
}

/** Says yes to the question that is open. */
async function agree(user: ReturnType<typeof open>["user"], action: string) {
  const dialog = await screen.findByRole("alertdialog");
  await user.click(within(dialog).getByRole("button", { name: action }));
}

/** What the frame of an administrator asks for. */
const AS_ADMIN = { "GET /session": ADMIN, "GET /session/accounts": [] };

describe("managers", () => {
  test("are sorted by each column and deleted together", async () => {
    let managers = [NORTH, SOUTH];
    const sent = answer({
      ...AS_ADMIN,
      "GET /managers": () => managers,
      "DELETE /managers/1": () => {
        managers = managers.filter(({ id }) => id !== 1);
        return {};
      },
      "DELETE /managers/3": () => {
        managers = managers.filter(({ id }) => id !== 3);
        return {};
      },
    });
    const { user } = open("/managers");
    expect(await screen.findByRole("heading", { level: 1, name: "Account management" })).toBeVisible();
    expect(await screen.findByRole("link", { name: "Northern Media" })).toHaveAttribute("href", "/managers/1");
    expect(names("Managers")).toEqual(["Northern Media", "Southern Ads"]);
    await user.click(screen.getByRole("button", { name: "Contact" }));
    expect(names("Managers")).toEqual(["Southern Ads", "Northern Media"]);
    await user.click(screen.getByRole("button", { name: "Status" }));
    expect(names("Managers")).toEqual(["Northern Media", "Southern Ads"]);
    expect(screen.getByText("Suspended")).toBeVisible();
    await user.click(screen.getByRole("checkbox", { name: "Select all managers" }));
    await user.click(within(screen.getByRole("group", { name: "Selection" })).getByRole("button", { name: "Delete" }));
    expect(await screen.findByRole("alertdialog")).toHaveTextContent("Delete 2 managers?");
    await agree(user, "Delete");
    expect(await screen.findByText("No managers")).toBeVisible();
    expect(sent.filter(({ method }) => method === "DELETE").map(({ path }) => path)).toEqual([
      "/managers/1",
      "/managers/3",
    ]);
  });

  test("a new one is saved and then gets its users", async () => {
    const sent = answer({
      ...AS_ADMIN,
      "GET /managers": [],
      "POST /managers": { id: 9 },
      "GET /managers/9": { ...NORTH, id: 9, account_id: 12, name: "Western Media" },
      "GET /accounts/12/users": { users: [], grantable: [] },
    });
    const { user, router } = open("/managers/new");
    await user.type(await screen.findByLabelText(/^Name/), "Western Media");
    await user.type(screen.getByLabelText("Logout URL"), "https://western.example");
    await user.click(screen.getByRole("button", { name: "Save changes" }));
    expect(await screen.findByText("No users")).toBeVisible();
    expect(router.state.location.pathname).toBe("/managers/9/users");
    expect(screen.getByRole("heading", { level: 1, name: "Western Media" })).toBeVisible();
    expect(sent.find(({ method }) => method === "POST")?.body).toEqual({
      name: "Western Media",
      status: "active",
      contact: "",
      email: "",
      logout_url: "https://western.example",
    });
  });

  test("one is changed and deleted on its page", async () => {
    let manager = NORTH;
    const sent = answer({
      ...AS_ADMIN,
      "GET /managers/1": () => manager,
      "PUT /managers/1": ({ body }) => {
        manager = { ...manager, ...(body as object) };
        return {};
      },
      "DELETE /managers/1": {},
      "GET /managers": [],
    });
    const { user, router } = open("/managers/1");
    await user.selectOptions(await screen.findByRole("combobox", { name: "Status" }), "Inactive");
    await user.click(screen.getByRole("button", { name: "Save changes" }));
    await screen.findByText("Saved");
    expect(sent.find(({ method }) => method === "PUT")?.body).toEqual({
      name: "Northern Media",
      status: "inactive",
      contact: "Nina",
      email: "nina@example.com",
      logout_url: "",
    });
    await user.click(screen.getByRole("button", { name: "Delete" }));
    expect(await screen.findByRole("alertdialog")).toHaveTextContent("Northern Media");
    await agree(user, "Delete");
    expect(await screen.findByText("No managers")).toBeVisible();
    expect(router.state.location.pathname).toBe("/managers");
  });

  test("an administrator switches to one from the list and starts on its first page", async () => {
    let current: Current = ADMIN;
    const sent = answer({
      "GET /session": () => current,
      "GET /session/accounts": [],
      "GET /managers": [NORTH, SOUTH],
      "PUT /session/account": () => (current = { ...MANAGER, is_admin: true }),
      "GET /dashboard": {
        days: [],
        previous_impressions: 0,
        previous_clicks: 0,
        has_campaigns: true,
        campaigns: [],
        changes: [],
      },
    });
    const { user, router } = open("/managers");
    const row = (await screen.findByRole("link", { name: "Southern Ads" })).closest("tr")!;
    await user.click(within(row).getByRole("button", { name: "Switch to" }));
    expect(await screen.findByRole("navigation", { name: "Shortcuts" })).toBeVisible();
    expect(router.state.location.pathname).toBe("/");
    expect(await screen.findByText("No recent activity")).toBeVisible();
    expect(sent.find(({ method }) => method === "PUT")).toMatchObject({
      path: "/session/account",
      body: { account_id: 6 },
    });
  });
});

describe("users of an account", () => {
  const USERS = {
    ...AS_ADMIN,
    "GET /managers/1": NORTH,
  };

  test("get the permissions that the account can give", async () => {
    let users = [person(5, "adam", { permissions: ["zone_add"] })];
    const sent = answer({
      ...USERS,
      "GET /accounts/2/users": () => ({ users, grantable: ["zone_add", "zone_edit"] }),
      "PUT /accounts/2/users/5": ({ body }) => {
        users = [{ ...users[0]!, ...(body as object) }];
        return {};
      },
    });
    const { user } = open("/managers/1/users");
    await user.click(await screen.findByRole("button", { name: "More actions for adam" }));
    await user.click(await screen.findByRole("menuitem", { name: "Permissions" }));
    const dialog = await screen.findByRole("dialog", { name: "Permissions of adam" });
    const add = within(dialog).getByRole("checkbox", { name: "Add zones" });
    const edit = within(dialog).getByRole("checkbox", { name: "Edit zones" });
    expect(add).toBeChecked();
    expect(edit).not.toBeChecked();
    await user.click(add);
    await user.click(edit);
    await user.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(sent.find(({ method }) => method === "PUT")?.body).toEqual({ permissions: ["zone_edit"] });
  });

  test("an administrator resets a second factor, and users are removed after asking", async () => {
    let users = [person(2, "maria"), person(5, "adam"), person(6, "eva", { has_second_factor: false })];
    const sent = answer({
      ...USERS,
      "GET /accounts/2/users": () => ({ users, grantable: [] }),
      "DELETE /accounts/2/users/5/second-factor": {},
      "DELETE /accounts/2/users/5": () => {
        users = users.filter(({ id }) => id !== 5);
        return {};
      },
    });
    const { user } = open("/managers/1/users");
    const actions = async (name: string) => {
      await user.click(await screen.findByRole("button", { name: `More actions for ${name}` }));
      return screen.findByRole("menu");
    };
    const own = await actions("maria");
    expect(within(own).getByRole("menuitem", { name: "Reset second factor" })).toHaveAttribute("aria-disabled", "true");
    expect(within(own).queryByRole("menuitem", { name: "Password link" })).not.toBeInTheDocument();
    expect(within(own).queryByRole("menuitem", { name: "Permissions" })).not.toBeInTheDocument();
    await user.keyboard("{Escape}");
    const without = await actions("eva");
    expect(within(without).getByRole("menuitem", { name: "Reset second factor" })).toHaveAttribute("aria-disabled", "true");
    await user.keyboard("{Escape}");
    await user.click(within(await actions("adam")).getByRole("menuitem", { name: "Reset second factor" }));
    expect(await screen.findByRole("alertdialog")).toHaveTextContent("Reset the second factor of adam?");
    await agree(user, "Reset");
    expect(await screen.findByText("Second factor reset")).toBeVisible();
    await user.click(within(await actions("adam")).getByRole("menuitem", { name: "Remove" }));
    expect(await screen.findByRole("alertdialog")).toHaveTextContent("Remove adam from this account?");
    await agree(user, "Remove");
    expect(await screen.findByText("User removed")).toBeVisible();
    await waitFor(() => expect(screen.queryByText("adam")).not.toBeInTheDocument());
    expect(sent.filter(({ method }) => method === "DELETE").map(({ path }) => path)).toEqual([
      "/accounts/2/users/5/second-factor",
      "/accounts/2/users/5",
    ]);
  });

  test("a user that exists is chosen from those that were found, and gets a link", async () => {
    const sent = answer({
      ...USERS,
      "GET /accounts/2/users": { users: [], grantable: ["zone_add"] },
      "GET /users": [
        { id: 5, username: "adam", name: "Adam" },
        { id: 6, username: "adele", name: "" },
      ],
      "POST /accounts/2/users": { password_link: "https://ads.example/password/y" },
    });
    const { user } = open("/managers/1/users");
    await user.click(await screen.findByRole("button", { name: "Add user" }));
    const dialog = await screen.findByRole("dialog", { name: "Add user" });
    await user.type(within(dialog).getByRole("textbox", { name: "Username" }), "ad");
    await user.click(await within(dialog).findByRole("button", { name: "adele" }));
    expect(within(dialog).getByRole("textbox", { name: "Username" })).toHaveValue("adele");
    await waitFor(() => expect(within(dialog).queryByRole("textbox", { name: "Email" })).not.toBeInTheDocument());
    await user.click(within(dialog).getByRole("checkbox", { name: "Add zones" }));
    await user.click(within(dialog).getByRole("button", { name: "Add user" }));
    expect(await screen.findByRole("textbox", { name: "Link" })).toHaveValue("https://ads.example/password/y");
    expect(sent.find(({ method }) => method === "POST")?.body).toEqual({
      username: "adele",
      name: "",
      email: "",
      permissions: ["zone_add"],
    });
  });

  test("the administrators have their own page", async () => {
    answer({ ...AS_ADMIN, "GET /accounts/1/users": { users: [], grantable: [] } });
    open("/access");
    expect(await screen.findByRole("heading", { level: 1, name: "Administrator access" })).toBeVisible();
    expect(await screen.findByText("No users")).toBeVisible();
  });
});

describe("advertisers", () => {
  const item = (id: number, name: string, campaigns: number, running: number, updated: string) => ({
    id,
    name,
    campaigns,
    running_campaigns: running,
    updated_at: updated,
  });

  test("are sorted by each column, and only those who may delete them can", async () => {
    let advertisers = [
      item(4, "Alpine Outfitters", 3, 0, "2026-12-01T10:00:00Z"),
      item(6, "Beach Wear", 1, 1, "2026-11-01T10:00:00Z"),
    ];
    answer({
      "GET /session": MANAGER,
      "GET /advertisers": () => advertisers,
      "DELETE /advertisers/4": () => {
        advertisers = advertisers.slice(1);
        return {};
      },
    });
    const { user } = open("/advertisers");
    expect(await screen.findByRole("link", { name: "Alpine Outfitters" })).toBeVisible();
    expect(screen.getByRole("link", { name: "3 campaigns" })).toHaveAttribute("href", "/advertisers/4/campaigns");
    await user.click(screen.getByRole("button", { name: "Campaigns" }));
    expect(names("Advertisers")).toEqual(["Beach Wear", "Alpine Outfitters"]);
    await user.click(screen.getByRole("button", { name: "Active campaigns" }));
    expect(names("Advertisers")).toEqual(["Alpine Outfitters", "Beach Wear"]);
    await user.click(screen.getByRole("button", { name: "Updated" }));
    expect(names("Advertisers")).toEqual(["Beach Wear", "Alpine Outfitters"]);
    await user.click(screen.getByRole("checkbox", { name: "Alpine Outfitters" }));
    await user.click(within(screen.getByRole("group", { name: "Selection" })).getByRole("button", { name: "Delete" }));
    await agree(user, "Delete");
    await waitFor(() => expect(screen.queryByRole("link", { name: "Alpine Outfitters" })).not.toBeInTheDocument());
  });

  test("without the permission to delete, nothing can be selected", async () => {
    answer({
      "GET /session": { ...MANAGER, permissions: [] },
      "GET /advertisers": [item(4, "Alpine Outfitters", 0, 0, "2026-12-01T10:00:00Z")],
    });
    open("/advertisers");
    expect(await screen.findByRole("link", { name: "Alpine Outfitters" })).toBeVisible();
    expect(screen.queryByRole("checkbox", { name: "Alpine Outfitters" })).not.toBeInTheDocument();
  });

  test("a new one needs an email address for reports, and then gets campaigns", async () => {
    const sent = answer({
      "GET /session": MANAGER,
      "POST /advertisers": { id: 9 },
      "GET /advertisers/9": { ...ALPINE, id: 9, name: "Coastal Gear" },
      "GET /campaigns": [],
    });
    const { user, router } = open("/advertisers/new");
    await user.type(await screen.findByLabelText(/^Name/), "Coastal Gear");
    const email = screen.getByRole("textbox", { name: /^Email/ });
    expect(email).not.toBeRequired();
    await user.click(screen.getByRole("checkbox", { name: "Email campaign delivery reports" }));
    expect(email).toBeRequired();
    await user.type(email, "ads@coastal.example");
    await user.click(screen.getByRole("button", { name: "Save changes" }));
    await waitFor(() => expect(router.state.location.pathname).toBe("/advertisers/9/campaigns"));
    expect(sent.find(({ method }) => method === "POST")?.body).toMatchObject({
      name: "Coastal Gear",
      email: "ads@coastal.example",
      report: true,
    });
  });

  test("one is deleted on its page, and has users of its own", async () => {
    answer({
      "GET /session": MANAGER,
      "GET /advertisers/4": ALPINE,
      "DELETE /advertisers/4": {},
      "GET /advertisers": [],
      "GET /accounts/7/users": { users: [person(8, "anna")], grantable: [] },
    });
    const { user, router } = open("/advertisers/4");
    const tabs = async () => within(await screen.findByRole("navigation", { name: "Alpine Outfitters" }));
    expect((await tabs()).getAllByRole("link").map(({ textContent }) => textContent)).toEqual([
      "Properties",
      "Campaigns",
      "Trackers",
      "User access",
    ]);
    await user.click((await tabs()).getByRole("link", { name: "User access" }));
    expect(await screen.findByText("anna")).toBeVisible();
    await user.click((await tabs()).getByRole("link", { name: "Properties" }));
    await user.click(await screen.findByRole("button", { name: "Delete" }));
    await agree(user, "Delete");
    expect(await screen.findByText("No advertisers")).toBeVisible();
    expect(router.state.location.pathname).toBe("/advertisers");
  });

  test("one is changed on its page", async () => {
    let advertiser = ALPINE;
    const sent = answer({
      "GET /session": MANAGER,
      "GET /advertisers/4": () => advertiser,
      "PUT /advertisers/4": ({ body }) => {
        advertiser = { ...advertiser, ...(body as object) };
        return {};
      },
    });
    const { user } = open("/advertisers/4");
    await user.type(await screen.findByRole("textbox", { name: "Contact" }), "Anna");
    const save = screen.getByRole("button", { name: "Save changes" });
    await user.click(save);
    expect(await screen.findByText("Saved")).toBeVisible();
    await waitFor(() => expect(save).toBeEnabled());
    expect(sent.find(({ method }) => method === "PUT")).toMatchObject({
      path: "/advertisers/4",
      body: {
        name: "Alpine Outfitters",
        contact: "Anna",
        email: "",
        report: false,
        report_interval: 7,
        report_status_changes: false,
        one_campaign_per_page: false,
        comments: "",
      },
    });
  });

  test("those who may not delete it are not offered to", async () => {
    answer({ "GET /session": { ...MANAGER, permissions: [] }, "GET /advertisers/4": ALPINE });
    open("/advertisers/4");
    expect(await screen.findByRole("heading", { level: 1, name: "Alpine Outfitters" })).toBeVisible();
    expect(screen.queryByRole("button", { name: "Delete" })).not.toBeInTheDocument();
  });
});

describe("websites", () => {
  const item = (id: number, name: string, url: string, zones: number, updated: string) => ({
    id,
    name,
    url,
    zones,
    updated_at: updated,
  });

  test("are sorted by each column and deleted together", async () => {
    let websites = [
      item(5, "Daily News", "https://news.example", 1, "2026-12-01T10:00:00Z"),
      item(6, "Weekly Sport", "https://a-sport.example", 4, "2026-11-01T10:00:00Z"),
    ];
    answer({
      "GET /session": MANAGER,
      "GET /websites": () => websites,
      "DELETE /websites/5": () => {
        websites = websites.slice(1);
        return {};
      },
    });
    const { user } = open("/websites");
    expect(await screen.findByRole("link", { name: "1 zone" })).toHaveAttribute("href", "/websites/5/zones");
    await user.click(screen.getByRole("button", { name: "Zones" }));
    expect(names("Websites")).toEqual(["Daily News", "Weekly Sport"]);
    await user.click(screen.getByRole("button", { name: "Address" }));
    expect(names("Websites")).toEqual(["Weekly Sport", "Daily News"]);
    await user.click(screen.getByRole("button", { name: "Updated" }));
    expect(names("Websites")).toEqual(["Weekly Sport", "Daily News"]);
    await user.click(screen.getByRole("checkbox", { name: "Daily News" }));
    await user.click(within(screen.getByRole("group", { name: "Selection" })).getByRole("button", { name: "Delete" }));
    await agree(user, "Delete");
    await waitFor(() => expect(screen.queryByRole("link", { name: "Daily News" })).not.toBeInTheDocument());
  });

  test("a new one is saved and then gets zones", async () => {
    const sent = answer({
      "GET /session": MANAGER,
      "POST /websites": { id: 9 },
      "GET /websites/9": { ...NEWS, id: 9 },
      "GET /zones": [],
    });
    const { user, router } = open("/websites/new");
    await user.type(await screen.findByLabelText(/^Website URL/), "https://news.example");
    await user.type(screen.getByLabelText(/^Name/), "Daily News");
    await user.click(screen.getByRole("button", { name: "Save changes" }));
    await waitFor(() => expect(router.state.location.pathname).toBe("/websites/9/zones"));
    expect(sent.find(({ method }) => method === "POST")?.body).toMatchObject({
      url: "https://news.example",
      name: "Daily News",
    });
  });

  test("one is duplicated, deleted, and has users of its own", async () => {
    const sent = answer({
      "GET /session": MANAGER,
      "GET /websites/5": NEWS,
      "POST /websites/5/copies": { id: 10 },
      "GET /websites/10": { ...NEWS, id: 10, name: "Daily News (copy)" },
      "DELETE /websites/10": {},
      "GET /websites": [],
      "GET /accounts/8/users": { users: [person(9, "otto")], grantable: [] },
    });
    const { user, router } = open("/websites/5");
    await screen.findByRole("heading", { level: 1, name: "Daily News" });
    expect(within(screen.getByRole("main")).getByRole("link", { name: "Delivery rule sets" })).toHaveAttribute(
      "href",
      "/rule-sets?website=5",
    );
    const tabs = async () => within(await screen.findByRole("navigation", { name: "Daily News" }));
    await user.click((await tabs()).getByRole("link", { name: "User access" }));
    expect(await screen.findByText("otto")).toBeVisible();
    await user.click((await tabs()).getByRole("link", { name: "Properties" }));
    await user.click(await screen.findByRole("button", { name: "Duplicate" }));
    expect(await screen.findByText("Duplicated")).toBeVisible();
    expect(await screen.findByRole("heading", { level: 1, name: "Daily News (copy)" })).toBeVisible();
    expect(router.state.location.pathname).toBe("/websites/10");
    await user.click(screen.getByRole("button", { name: "Delete" }));
    await agree(user, "Delete");
    expect(await screen.findByText("No websites")).toBeVisible();
    expect(sent.filter(({ method }) => method !== "GET").map(({ method, path }) => `${method} ${path}`)).toEqual([
      "POST /websites/5/copies",
      "DELETE /websites/10",
    ]);
  });

  test("without the permission to delete, nothing can be selected", async () => {
    answer({
      "GET /session": { ...MANAGER, permissions: [] },
      "GET /websites": [item(5, "Daily News", "https://news.example", 1, "2026-12-01T10:00:00Z")],
    });
    open("/websites");
    expect(await screen.findByRole("link", { name: "Daily News" })).toBeVisible();
    expect(screen.queryByRole("checkbox", { name: "Daily News" })).not.toBeInTheDocument();
  });

  test("one is changed on its page", async () => {
    let website = NEWS;
    const sent = answer({
      "GET /session": MANAGER,
      "GET /websites/5": () => website,
      "PUT /websites/5": ({ body }) => {
        website = { ...website, ...(body as object) };
        return {};
      },
    });
    const { user } = open("/websites/5");
    await user.type(await screen.findByRole("textbox", { name: "Contact" }), "Otto");
    const save = screen.getByRole("button", { name: "Save changes" });
    await user.click(save);
    expect(await screen.findByText("Saved")).toBeVisible();
    await waitFor(() => expect(save).toBeEnabled());
    expect(sent.find(({ method }) => method === "PUT")).toMatchObject({
      path: "/websites/5",
      body: { name: "Daily News", url: "https://news.example", contact: "Otto", email: "", comments: "" },
    });
  });

  test("a copy that fails says why, and stays on the website", async () => {
    answer({
      "GET /session": { ...MANAGER, permissions: [] },
      "GET /websites/5": NEWS,
      "POST /websites/5/copies": refusal(409, "Too many websites"),
    });
    const { user, router } = open("/websites/5");
    await user.click(await screen.findByRole("button", { name: "Duplicate" }));
    expect(await screen.findByText("Too many websites")).toBeVisible();
    expect(router.state.location.pathname).toBe("/websites/5");
    expect(screen.queryByRole("button", { name: "Delete" })).not.toBeInTheDocument();
  });
});
