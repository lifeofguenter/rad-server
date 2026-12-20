import { screen, waitFor, within } from "@testing-library/react";
import { describe, expect, test, vi } from "vitest";

import type { BannerRules } from "@/api/types/BannerRules";
import type { Current } from "@/api/types/Current";
import type { ZoneItem } from "@/api/types/ZoneItem";
import { answer, CAMPAIGN, MANAGER, open, refusal } from "@/test/app";

describe("session", () => {
  test("somebody logs in and sees the page they wanted", async () => {
    let current: Current | null = null;
    const sent = answer({
      "GET /session": () => current ?? refusal(401, "Log in first"),
      "POST /session": {
        username: "maria",
        is_new: false,
        has_passkey: false,
        has_app: true,
        passkey_host: null,
      },
      "POST /session/second-factor": () => (current = MANAGER),
      "GET /campaigns": [CAMPAIGN],
    });
    const { user } = open("/campaigns");
    await user.type(await screen.findByLabelText("Username"), "maria");
    await user.type(screen.getByLabelText("Password"), "a long password");
    await user.click(screen.getByRole("button", { name: "Log in" }));
    await user.type(await screen.findByLabelText("Code of the authenticator app"), "123456");
    await user.click(screen.getByRole("button", { name: "Log in" }));
    expect(await screen.findByRole("link", { name: "Winter jackets" })).toBeVisible();
    expect(sent.find(({ method }) => method === "POST")?.body).toEqual({
      username: "maria",
      password: "a long password",
    });
  });

  test("a refused login says so and keeps the name", async () => {
    answer({
      "GET /session": refusal(401, "Log in first"),
      "POST /session": refusal(401, "Wrong username or password"),
    });
    const { user } = open("/");
    await user.type(await screen.findByLabelText("Username"), "maria");
    await user.type(screen.getByLabelText("Password"), "wrong");
    await user.click(screen.getByRole("button", { name: "Log in" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Wrong username or password");
    expect(screen.getByLabelText("Username")).toHaveValue("maria");
  });

  test("a session that has ended leads to the login page", async () => {
    answer({ "GET /session": MANAGER, "GET /campaigns": refusal(401, "Log in first") });
    open("/campaigns");
    expect(await screen.findByRole("button", { name: "Log in" })).toBeVisible();
  });

  test("an object of another account switches to that account", async () => {
    const other = { ...MANAGER.account, id: 9, name: "Southern Media" };
    let current = { ...MANAGER, account: { ...MANAGER.account, has_other_accounts: true } };
    const sent = answer({
      "GET /session": () => current,
      "GET /campaigns/7": () => (current.account.id === 9 ? CAMPAIGN : refusal(404, "Not found")),
      "GET /campaigns": [CAMPAIGN],
      "GET /session/accounts": [],
      "PUT /session/object": () => (current = { ...current, account: { ...other, has_other_accounts: true } }),
    });
    const titles = new Set<string | null | undefined>();
    const observer = new MutationObserver(() => titles.add(document.querySelector("h1")?.textContent));
    observer.observe(document.body, { childList: true, subtree: true });
    open("/campaigns/7");
    expect(await screen.findByRole("heading", { level: 1, name: "Winter jackets" })).toBeVisible();
    expect(sent.find(({ path }) => path === "/session/object")?.body).toEqual({ kind: "campaign", id: 7 });
    expect(screen.getAllByText("Southern Media")).not.toHaveLength(0);
    observer.disconnect();
    // It does not look as if the page was missing in between.
    expect([...titles]).toEqual([undefined, "Winter jackets"]);
  });

  test("the page that is left asks for nothing in the name of the new account", async () => {
    const manager = { ...MANAGER, account: { ...MANAGER.account, has_other_accounts: true } };
    const website: Current = {
      ...manager,
      account: { id: 4, kind: "website", name: "Daily News", entity_id: 1, has_other_accounts: true },
    };
    let current = manager;
    const sent = answer({
      "GET /session": () => current,
      "GET /session/accounts": [MANAGER.account, website.account],
      "GET /campaigns": [CAMPAIGN],
      "PUT /session/account": () => (current = website),
      "GET /statistics": refusal(500, "Not part of this test"),
    });
    const { user, router } = open("/campaigns");
    await screen.findByRole("link", { name: "Winter jackets" });
    await user.click(screen.getByRole("button", { name: "Working as: Northern Media" }));
    await user.click(await screen.findByRole("option", { name: "Daily News" }));
    await waitFor(() => expect(router.state.location.pathname).toBe("/statistics"));
    // The new page has asked for what it needs, so whatever the old one wanted would be here too.
    await waitFor(() => expect(sent.some(({ path }) => path.startsWith("/statistics"))).toBe(true));
    const change = sent.findIndex(({ method }) => method === "PUT");
    expect(sent.slice(change).filter(({ path }) => /^\/(campaigns|advertisers)/.test(path))).toEqual([]);
  });

  test("an object nobody has is not looked for forever", async () => {
    const sent = answer({
      "GET /session": { ...MANAGER, account: { ...MANAGER.account, has_other_accounts: true } },
      "GET /session/accounts": [],
      "GET /campaigns/7": refusal(404, "Not found"),
      "PUT /session/object": refusal(404, "Not found"),
    });
    open("/campaigns/7");
    expect(await screen.findByRole("heading", { level: 1, name: "Page not found" })).toBeVisible();
    expect(sent.filter(({ path }) => path === "/session/object")).toHaveLength(1);
  });

  test("an object the account has but may not open stays closed", async () => {
    const current = { ...MANAGER, account: { ...MANAGER.account, has_other_accounts: true } };
    const sent = answer({
      "GET /session": current,
      "GET /session/accounts": [],
      "GET /campaigns/7": refusal(403, "You do not have access to this"),
      "PUT /session/object": current,
    });
    open("/campaigns/7");
    expect(await screen.findByRole("heading", { level: 1, name: "No access" })).toBeVisible();
    expect(sent.filter(({ path }) => path === "/session/object")).toHaveLength(1);
  });
});

describe("forms", () => {
  test("a campaign is saved as the server expects it", async () => {
    const sent = answer({
      "GET /session": MANAGER,
      "GET /campaigns/7": CAMPAIGN,
      "GET /campaigns": [CAMPAIGN],
      "PUT /campaigns/7": {},
    });
    const { user } = open("/campaigns/7");
    const booked = await screen.findByLabelText("Booked impressions");
    expect(screen.getByText("Remaining: 600")).toBeVisible();
    await user.clear(booked);
    await user.type(booked, "2,500");
    await user.selectOptions(screen.getByLabelText("Priority level"), "9");
    await user.click(screen.getByRole("button", { name: "Save changes" }));
    await screen.findByText("Saved");
    expect(sent.find(({ method }) => method === "PUT")?.body).toMatchObject({
      target_impressions: 2500,
      priority: 9,
      weight: 0,
      ends_on: "2027-01-31",
    });
  });

  test("a request that keeps failing does not hold up what was saved", async () => {
    answer({
      "GET /session": MANAGER,
      "GET /campaigns/7": CAMPAIGN,
      "GET /campaigns": () => refusal(503, "Try again later"),
      "PUT /campaigns/7": {},
    });
    const { user } = open("/campaigns/7");
    const save = await screen.findByRole("button", { name: "Save changes" });
    await user.click(save);
    await screen.findByText("Saved");
    await waitFor(() => expect(save).toBeEnabled());
  });

  test("an unlimited target is not the same as a target of 0", async () => {
    const sent = answer({
      "GET /session": MANAGER,
      "GET /campaigns/7": CAMPAIGN,
      "GET /campaigns": [CAMPAIGN],
      "PUT /campaigns/7": {},
    });
    const { user } = open("/campaigns/7");
    await user.clear(await screen.findByLabelText("Booked impressions"));
    const [cap] = screen.getAllByLabelText("Limit views to");
    await user.clear(cap!);
    await user.click(screen.getByRole("button", { name: "Save changes" }));
    await screen.findByText("Saved");
    const body = sent.find(({ method }) => method === "PUT")?.body;
    expect(body).toMatchObject({ target_impressions: null, total_cap: 0 });
  });

  test("a problem is shown at its field", async () => {
    answer({
      "GET /session": MANAGER,
      "GET /campaigns/7": CAMPAIGN,
      "GET /campaigns": [CAMPAIGN],
      "PUT /campaigns/7": refusal(422, "Please check the marked fields", { name: "Required" }),
    });
    const { user } = open("/campaigns/7");
    const name = await screen.findByLabelText(/^Name/);
    await user.clear(name);
    await user.click(screen.getByRole("button", { name: "Save changes" }));
    await waitFor(() => expect(name).toHaveAccessibleDescription("Required"));
    expect(name).toBeInvalid();
    expect(name).toHaveFocus();
    expect(screen.getByRole("alert")).toHaveTextContent("Please check the marked fields");
  });

  test("rules are added, joined and removed", async () => {
    const rules: BannerRules = { rules: [], total_cap: 0, session_cap: 0, block_seconds: 0 };
    const banner = {
      id: 3,
      campaign_id: 7,
      campaign: "Winter jackets",
      advertiser_id: 1,
      advertiser: "Alpine Outfitters",
      kind: "html",
      status: "running",
      file_url: null,
      form: { name: "Jackets" },
      prepend: "",
      append: "",
    };
    const sent = answer({
      "GET /session": MANAGER,
      "GET /banners/3": banner,
      "GET /banners": [],
      "GET /banners/3/rules": rules,
      "PUT /banners/3/rules": {},
    });
    const { user } = open("/banners/3/rules");
    const add = await screen.findByLabelText("Add a rule");
    await user.selectOptions(add, "Source");
    await user.type(screen.getByRole("textbox", { name: "Source" }), "news");
    await user.selectOptions(add, "Day of the week");
    await user.click(screen.getByRole("checkbox", { name: "Sunday" }));
    await user.click(screen.getByRole("checkbox", { name: "Monday" }));
    await user.selectOptions(screen.getByLabelText("Joined to the rules above by"), "or");
    await user.selectOptions(add, "Browser and version");
    await user.click(screen.getByRole("button", { name: "Remove Browser and version" }));
    await user.click(screen.getByRole("button", { name: "Save changes" }));
    await screen.findByText("Saved");
    expect(sent.find(({ method }) => method === "PUT")?.body).toMatchObject({
      rules: [
        { logical: "and", type: "source", op: "is", value: "news" },
        { logical: "or", type: "day", op: "any_of", values: [0, 1], timezone: "Europe/Stockholm" },
      ],
    });
  });
});

describe("lists", () => {
  const zone = (id: number, name: string): ZoneItem => ({
    id,
    website_id: 1,
    website: "Daily News",
    name,
    description: "",
    kind: "banner",
    width: 468,
    height: 60,
    banners: 1,
    updated_at: "2026-12-18T09:30:00Z",
  });

  test("deleting zones warns about the campaigns that need them", async () => {
    let zones = [zone(1, "Top"), zone(2, "Bottom")];
    const sent = answer({
      "GET /session": MANAGER,
      "GET /zones": () => zones,
      "GET /zones/1/usage": { campaigns: 2 },
      "DELETE /zones/1": () => {
        zones = zones.slice(1);
        return {};
      },
    });
    const { user } = open("/zones");
    await user.click(await screen.findByRole("checkbox", { name: "Top" }));
    await user.click(screen.getByRole("button", { name: "Delete" }));
    const dialog = await screen.findByRole("alertdialog");
    expect(dialog).toHaveTextContent("Campaigns that have not ended and are linked: 2");
    expect(sent.some(({ method }) => method === "DELETE")).toBe(false);
    await user.click(within(dialog).getByRole("button", { name: "Delete" }));
    await waitFor(() => expect(screen.queryByRole("link", { name: "Top" })).not.toBeInTheDocument());
    expect(screen.getByRole("link", { name: "Bottom" })).toBeVisible();
  });

  test("what was deleted before a problem is gone from the list", async () => {
    let zones = [zone(1, "Top"), zone(2, "Bottom")];
    answer({
      "GET /session": MANAGER,
      "GET /zones": () => zones,
      "GET /zones/1/usage": { campaigns: 0 },
      "GET /zones/2/usage": { campaigns: 0 },
      "DELETE /zones/1": () => {
        zones = zones.slice(1);
        return {};
      },
      "DELETE /zones/2": refusal(409, "Still in use"),
    });
    const { user } = open("/zones");
    await user.click(await screen.findByRole("checkbox", { name: "Top" }));
    await user.click(screen.getByRole("checkbox", { name: "Bottom" }));
    await user.click(screen.getByRole("button", { name: "Delete" }));
    await user.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: "Delete" }));
    expect(await screen.findByText("Still in use")).toBeVisible();
    await waitFor(() => expect(screen.queryByRole("link", { name: "Top" })).not.toBeInTheDocument());
    expect(screen.getByRole("link", { name: "Bottom" })).toBeVisible();
  });

  test("long lists are sorted as a whole before they are cut into pages", async () => {
    const zones = Array.from({ length: 30 }, (_, index) => zone(index + 1, `Zone ${index + 1}`));
    answer({ "GET /session": MANAGER, "GET /zones": zones });
    const { user } = open("/zones");
    expect(await screen.findByRole("link", { name: "Zone 1" })).toBeVisible();
    expect(screen.queryByRole("link", { name: "Zone 30" })).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Zone" }));
    expect(screen.getByRole("link", { name: "Zone 30" })).toBeVisible();
    expect(screen.getByRole("columnheader", { name: "Zone" })).toHaveAttribute("aria-sort", "descending");
    await user.click(screen.getByRole("button", { name: "Next" }));
    expect(screen.getByRole("link", { name: "Zone 1" })).toBeVisible();
  });
});

describe("problems", () => {
  test("an address that leads nowhere says so, and leads home", async () => {
    answer({ "GET /session": MANAGER, "GET /dashboard": refusal(404, "Not part of this test") });
    const { user, router } = open("/nowhere");
    expect(await screen.findByRole("heading", { level: 1, name: "Page not found" })).toBeVisible();
    await user.click(within(screen.getByRole("main")).getByRole("link", { name: "Home" }));
    await waitFor(() => expect(router.state.location.pathname).toBe("/"));
    expect(await screen.findByText("Not part of this test")).toBeVisible();
  });

  test("a session that cannot be loaded says why, and can be loaded again", async () => {
    let calls = 0;
    answer({
      "GET /session": () => (++calls === 1 ? refusal(403, "Blocked by the firewall") : MANAGER),
      "GET /zones": [],
    });
    const { user } = open("/zones");
    expect(await screen.findByRole("alert")).toHaveTextContent("Blocked by the firewall");
    await user.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByText("No zones")).toBeVisible();
    expect(calls).toBe(2);
  });

  test("a page that breaks is replaced by a way to load the interface again", async () => {
    const logged = vi.spyOn(console, "error").mockImplementation(() => {});
    const reload = vi.fn();
    vi.spyOn(window, "location", "get").mockReturnValue({ ...window.location, reload });
    // Not a list, which no page can show.
    answer({ "GET /session": MANAGER, "GET /zones": { zones: [] } });
    const { user } = open("/zones");
    expect(await screen.findByRole("alert")).toHaveTextContent("This page could not be shown");
    // The menu is still there.
    expect(screen.getByRole("navigation", { name: "Main" })).toBeVisible();
    expect(logged).toHaveBeenCalledWith(expect.any(TypeError));
    await user.click(screen.getByRole("button", { name: "Reload" }));
    expect(reload).toHaveBeenCalledTimes(1);
  });
});

describe("accounts", () => {
  test("a website sees its zones, but nothing it may not do", async () => {
    answer({
      "GET /session": {
        ...MANAGER,
        account: { id: 4, kind: "website", name: "Daily News", entity_id: 1, has_other_accounts: false },
        permissions: ["zone_invocation"],
      },
      "GET /zones": [],
    });
    open("/zones");
    expect(await screen.findByText("No zones")).toBeVisible();
    expect(screen.queryByRole("link", { name: "Add zone" })).not.toBeInTheDocument();
    const menu = screen.getByRole("navigation", { name: "Inventory" });
    expect(within(menu).getAllByRole("link").map(({ textContent }) => textContent)).toEqual([
      "Zones",
      "Invocation codes",
    ]);
  });
});
