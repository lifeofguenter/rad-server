import { act, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, test } from "vitest";

import type { AdvertiserItem } from "@/api/types/AdvertiserItem";
import type { AdvertiserView } from "@/api/types/AdvertiserView";
import type { CampaignView } from "@/api/types/CampaignView";
import type { Current } from "@/api/types/Current";
import { answer, CAMPAIGN, MANAGER, open, refusal } from "@/test/app";

const SUMMER: CampaignView = {
  ...CAMPAIGN,
  id: 8,
  advertiser_id: 2,
  advertiser: "Beach Wear",
  name: "Summer shirts",
  status: "paused",
  banners: 1,
  priority: -1,
  weight: 3,
  target_impressions: null,
  ends_on: null,
  updated_at: "2026-12-10T09:30:00Z",
};

const COFFEE: CampaignView = {
  ...CAMPAIGN,
  id: 9,
  name: "Nordic coffee",
  status: "awaiting",
  priority: 0,
  weight: 1,
  target_impressions: null,
  target_clicks: 10,
  delivered_clicks: 9,
  ends_on: "2027-03-01",
  updated_at: "2026-12-19T09:30:00Z",
};

const advertiser = (id: number, name: string): AdvertiserItem => ({
  id,
  name,
  campaigns: 1,
  running_campaigns: 1,
  updated_at: "2026-12-01T10:00:00Z",
});

const ADVERTISERS = [advertiser(1, "Alpine Outfitters"), advertiser(2, "Beach Wear")];

const ALPINE: AdvertiserView = {
  id: 1,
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

const ADVERTISER: Current = {
  ...MANAGER,
  account: { id: 5, kind: "advertiser", name: "Alpine Outfitters", entity_id: 1, has_other_accounts: false },
  permissions: [],
};

/** What the form of a campaign sends when nothing is changed. */
const FORM = {
  name: "Winter jackets",
  priority: 5,
  weight: 0,
  target_impressions: 1000,
  target_clicks: null,
  target_conversions: null,
  daily_target: null,
  revenue: "4.5",
  revenue_type: "cpm",
  updated_at: "2026-12-18T09:30:00Z",
  starts_on: null,
  ends_on: "2027-01-31",
  show_capped_without_cookie: false,
  companion: false,
  anonymous: false,
  comments: "",
  total_cap: 0,
  session_cap: 0,
  block_seconds: 0,
};

/** Waits until a form is saved and everything on the page has been loaded again. */
async function saved(button = "Save changes") {
  await screen.findByText("Saved");
  await waitFor(() => expect(screen.getByRole("button", { name: button })).not.toHaveAttribute("aria-busy"));
}

/** The names in the first column, from top to bottom. */
const names = () =>
  within(screen.getByRole("table", { name: "Campaigns" }))
    .getAllByRole("row")
    .slice(1)
    .map((row) => within(row).getAllByRole("link")[0]?.textContent);

/** What was sent last with this method. */
const last = (sent: ReturnType<typeof answer>, method: string) => sent.findLast((call) => call.method === method)?.body;


describe("campaigns", () => {
  test("are sorted by each column, and say what belongs to them", async () => {
    answer({ "GET /session": MANAGER, "GET /campaigns": [CAMPAIGN, SUMMER, COFFEE], "GET /advertisers": ADVERTISERS });
    const { user } = open("/campaigns");
    await screen.findByRole("table", { name: "Campaigns" });
    expect(names()).toEqual(["Nordic coffee", "Summer shirts", "Winter jackets"]);
    const summer = within(screen.getByRole("row", { name: /Summer shirts/ }));
    expect(summer.getByRole("link", { name: "Summer shirts" })).toHaveAttribute("href", "/campaigns/8");
    expect(summer.getByRole("link", { name: "1 banner" })).toHaveAttribute("href", "/campaigns/8/banners");
    expect(screen.getByRole("row", { name: /Summer shirts/ })).toHaveTextContent("Summer shirts1 banner · Beach Wear");
    expect(summer.getByText("No target")).toBeVisible();
    expect(screen.getByRole("link", { name: "Add campaign" })).toHaveAttribute("href", "/campaigns/new");
    const order = async (column: string) => {
      await user.click(screen.getByRole("button", { name: column }));
      return names();
    };
    expect(await order("Status")).toEqual(["Winter jackets", "Nordic coffee", "Summer shirts"]);
    expect(await order("Runs")).toEqual(["Winter jackets", "Nordic coffee", "Summer shirts"]);
    expect(await order("Priority")).toEqual(["Summer shirts", "Nordic coffee", "Winter jackets"]);
    expect(await order("Delivered")).toEqual(["Summer shirts", "Winter jackets", "Nordic coffee"]);
    expect(await order("Updated")).toEqual(["Summer shirts", "Winter jackets", "Nordic coffee"]);
    expect(await order("Updated")).toEqual(["Nordic coffee", "Winter jackets", "Summer shirts"]);
    await user.click(screen.getByRole("button", { name: "More actions for Winter jackets" }));
    const menu = within(await screen.findByRole("menu"));
    expect(menu.getAllByRole("menuitem").map((item) => [item.textContent, item.getAttribute("href")])).toEqual([
      ["Banners", "/campaigns/7/banners"],
      ["Add banner", "/banners/new?campaign=7"],
      ["Linked zones", "/campaigns/7/zones"],
      ["Statistics", "/statistics/campaigns/7"],
    ]);
  });

  test("are found by advertiser and name", async () => {
    answer({ "GET /session": MANAGER, "GET /campaigns": [CAMPAIGN, SUMMER], "GET /advertisers": ADVERTISERS });
    const { user, router } = open("/campaigns");
    await screen.findByRole("table", { name: "Campaigns" });
    await user.click(screen.getByRole("button", { name: "Advertiser: All advertisers" }));
    await user.click(await screen.findByRole("option", { name: "Beach Wear" }));
    await waitFor(() => expect(names()).toEqual(["Summer shirts"]));
    expect(router.state.location.search).toBe("?advertiser=2");
    expect(screen.getByRole("link", { name: "Add campaign" })).toHaveAttribute("href", "/campaigns/new?advertiser=2");
    await user.type(screen.getByRole("searchbox", { name: "Search" }), "winter");
    expect(screen.getByText("No matching campaigns")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Advertiser: Beach Wear" }));
    await user.click(await screen.findByRole("option", { name: "All advertisers" }));
    await waitFor(() => expect(names()).toEqual(["Winter jackets"]));
    expect(router.state.location.search).toBe("");
  });

  test("are activated, paused and deleted together", async () => {
    let campaigns = [CAMPAIGN, SUMMER];
    const sent = answer({
      "GET /session": MANAGER,
      "GET /campaigns": () => campaigns,
      "GET /advertisers": ADVERTISERS,
      "PUT /campaigns/status": {},
      "DELETE /campaigns/8": () => {
        campaigns = [CAMPAIGN];
        return {};
      },
    });
    const { user } = open("/campaigns");
    const selection = async (name: string, action: string) => {
      await user.click(await screen.findByRole("checkbox", { name }));
      await user.click(within(screen.getByRole("group", { name: "Selection" })).getByRole("button", { name: action }));
    };
    await selection("Summer shirts", "Activate");
    await waitFor(() => expect(screen.queryByRole("group", { name: "Selection" })).not.toBeInTheDocument());
    await selection("Winter jackets", "Pause");
    await waitFor(() => expect(screen.queryByRole("group", { name: "Selection" })).not.toBeInTheDocument());
    await selection("Summer shirts", "Delete");
    const confirm = within(await screen.findByRole("alertdialog", { name: "Delete campaign?" }));
    await user.click(confirm.getByRole("button", { name: "Delete" }));
    await waitFor(() => expect(screen.queryByRole("link", { name: "Summer shirts" })).not.toBeInTheDocument());
    await waitFor(() => expect(screen.queryByRole("group", { name: "Selection" })).not.toBeInTheDocument());
    expect(sent.filter(({ method }) => method !== "GET").map(({ method, path, body }) => [method, path, body])).toEqual([
      ["PUT", "/campaigns/status", { ids: [8], active: true }],
      ["PUT", "/campaigns/status", { ids: [7], active: false }],
      ["DELETE", "/campaigns/8", ""],
    ]);
  });

  test("cannot be deleted without the permission", async () => {
    answer({
      "GET /session": { ...MANAGER, permissions: [] },
      "GET /campaigns": [CAMPAIGN],
      "GET /advertisers": ADVERTISERS,
    });
    const { user } = open("/campaigns");
    await user.click(await screen.findByRole("checkbox", { name: "Winter jackets" }));
    const actions = within(screen.getByRole("group", { name: "Selection" }));
    expect(actions.getAllByRole("button").map(({ textContent }) => textContent)).toEqual(["Activate", "Pause", "Cancel"]);
  });

  test("of an advertiser lead to their banners, and are not changed there", async () => {
    answer({ "GET /session": ADVERTISER, "GET /campaigns": [CAMPAIGN] });
    const { user } = open("/campaigns");
    expect(await screen.findByRole("link", { name: "Winter jackets" })).toHaveAttribute("href", "/campaigns/7/banners");
    expect(screen.queryByRole("checkbox", { name: "Winter jackets" })).not.toBeInTheDocument();
    expect(screen.queryByRole("link", { name: "Add campaign" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /^Advertiser/ })).not.toBeInTheDocument();
    expect(screen.queryByText("Alpine Outfitters", { selector: "main *" })).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "More actions for Winter jackets" }));
    const menu = within(await screen.findByRole("menu"));
    expect(menu.getAllByRole("menuitem").map(({ textContent }) => textContent)).toEqual(["Banners", "Statistics"]);
  });

  test("of one advertiser are on its page", async () => {
    answer({ "GET /session": MANAGER, "GET /advertisers/1": ALPINE, "GET /campaigns": [CAMPAIGN, SUMMER] });
    open("/advertisers/1/campaigns");
    await screen.findByRole("table", { name: "Campaigns" });
    expect(names()).toEqual(["Winter jackets"]);
    expect(screen.queryByText("Alpine Outfitters", { selector: "td *" })).not.toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Add campaign" })).toHaveAttribute("href", "/campaigns/new?advertiser=1");
    const tabs = within(screen.getByRole("navigation", { name: "Alpine Outfitters" }));
    expect(tabs.getAllByRole("link").map(({ textContent }) => textContent)).toEqual([
      "Properties",
      "Campaigns",
      "Trackers",
      "User access",
    ]);
  });

  test("say so when there are none", async () => {
    answer({ "GET /session": MANAGER, "GET /advertisers/2": { ...ALPINE, id: 2, name: "Beach Wear" }, "GET /campaigns": [CAMPAIGN] });
    open("/advertisers/2/campaigns");
    expect(await screen.findByText("No campaigns")).toBeVisible();
  });
});

describe("a new campaign", () => {
  test("needs an advertiser first", async () => {
    answer({ "GET /session": MANAGER, "GET /advertisers": [] });
    open("/campaigns/new");
    expect(await screen.findByRole("link", { name: "Add an advertiser" })).toHaveAttribute("href", "/advertisers/new");
    expect(screen.queryByRole("button", { name: "Add campaign" })).not.toBeInTheDocument();
  });

  test("is a contract of the chosen advertiser, and gets banners next", async () => {
    const sent = answer({
      "GET /session": MANAGER,
      "GET /advertisers": ADVERTISERS,
      "POST /campaigns": { id: 9 },
      "GET /campaigns": [COFFEE],
    });
    const { user, router } = open("/campaigns/new");
    await user.type(await screen.findByRole("textbox", { name: /^Name/ }), "Nordic coffee");
    await user.click(screen.getByRole("button", { name: "Add campaign" }));
    expect(await screen.findByText("Please choose an advertiser")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Advertiser" }));
    await user.click(await screen.findByRole("option", { name: "Beach Wear" }));
    expect(screen.getByRole("radio", { name: "Remnant" })).toBeChecked();
    await user.click(screen.getByRole("radio", { name: "Contract" }));
    const level = screen.getByRole("combobox", { name: "Priority level" });
    expect(level).toHaveDisplayValue("5");
    expect(within(level).getAllByRole("option").map(({ textContent }) => textContent)).toEqual([
      "10 (highest)",
      "9",
      "8",
      "7",
      "6",
      "5",
      "4",
      "3",
      "2",
      "1 (lowest)",
    ]);
    await user.selectOptions(level, "10 (highest)");
    await user.type(screen.getByRole("textbox", { name: "Target per day" }), "100");
    await user.selectOptions(screen.getByRole("combobox", { name: "Pricing model" }), "CPA");
    expect(within(screen.getByRole("combobox", { name: "Counted" })).getAllByRole("option").map(({ textContent }) => textContent)).toEqual([
      "Impressions",
      "Clicks",
      "Conversions",
    ]);
    await user.selectOptions(screen.getByRole("combobox", { name: "Counted" }), "Clicks");
    const booked = screen.getByRole("textbox", { name: "Booked conversions" });
    expect(booked.parentElement).not.toHaveTextContent("Remaining");
    await user.type(booked, "20");
    await user.type(screen.getByRole("textbox", { name: "Rate / price" }), " 2,5 ");
    expect(screen.queryByText("eCPM")).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Add campaign" }));
    expect(await screen.findByRole("heading", { level: 1, name: "Add banner" })).toBeVisible();
    expect(router.state.location.pathname + router.state.location.search).toBe("/banners/new?campaign=9");
    expect(last(sent, "POST")).toEqual({
      advertiser_id: 2,
      name: "Nordic coffee",
      priority: 10,
      weight: 0,
      target_impressions: null,
      target_clicks: null,
      target_conversions: 20,
      daily_target: { action: "clicks", count: 100 },
      revenue: "2.5",
      revenue_type: "cpa",
      starts_on: null,
      ends_on: null,
      show_capped_without_cookie: false,
      companion: false,
      anonymous: false,
      comments: "",
      total_cap: 0,
      session_cap: 0,
      block_seconds: 0,
    });
  });

  test("that is added after somebody has gone elsewhere leaves them there", async () => {
    let finish = () => {};
    const sent = answer({
      "GET /session": MANAGER,
      "GET /advertisers": ADVERTISERS,
      "GET /campaigns": [COFFEE],
      "POST /campaigns": () => new Promise((resolve) => (finish = () => resolve({ id: 9 }))),
    });
    const { user, router, client } = open("/campaigns/new");
    await user.type(await screen.findByRole("textbox", { name: /^Name/ }), "Nordic coffee");
    await user.click(screen.getByRole("button", { name: "Advertiser" }));
    await user.click(await screen.findByRole("option", { name: "Beach Wear" }));
    await user.click(screen.getByRole("button", { name: "Add campaign" }));
    await waitFor(() => expect(last(sent, "POST")).toBeDefined());
    await act(() => router.navigate("/me"));
    expect(await screen.findByRole("textbox", { name: "Full name" })).toBeVisible();
    finish();
    expect(await screen.findByText("Saved")).toBeVisible();
    // Everything has been loaded again, which is when it would go on.
    await waitFor(() => expect(client.isFetching()).toBe(0));
    expect(router.state.navigation.state).toBe("idle");
    expect(router.state.location.pathname).toBe("/me");
  });

  test("of an advertiser can override all others, by weight", async () => {
    const sent = answer({
      "GET /session": MANAGER,
      "GET /advertisers": ADVERTISERS,
      "POST /campaigns": { id: 9 },
      "GET /campaigns": [COFFEE],
    });
    const { user } = open("/campaigns/new?advertiser=1");
    expect(await screen.findByRole("button", { name: "Advertiser: Alpine Outfitters" })).toBeVisible();
    await user.type(screen.getByRole("textbox", { name: /^Name/ }), "Fallback");
    await user.click(screen.getByRole("radio", { name: "Override" }));
    expect(screen.queryByRole("combobox", { name: "Priority level" })).not.toBeInTheDocument();
    const weight = screen.getByRole("textbox", { name: "Campaign weight" });
    expect(weight).toHaveValue("1");
    await user.clear(weight);
    await user.type(weight, "3");
    await user.type(screen.getByRole("textbox", { name: "Booked impressions" }), "500");
    await user.click(screen.getByRole("button", { name: "Add campaign" }));
    expect(await screen.findByRole("heading", { level: 1, name: "Add banner" })).toBeVisible();
    expect(last(sent, "POST")).toMatchObject({
      advertiser_id: 1,
      name: "Fallback",
      priority: -1,
      weight: 3,
      target_impressions: 500,
      daily_target: null,
      revenue: null,
    });
  });

  test("counts no conversions where there are none", async () => {
    answer({
      "GET /session": { ...MANAGER, features: { ...MANAGER.features, conversions: false } },
      "GET /advertisers": [advertiser(1, "Alpine Outfitters")],
    });
    const { user } = open("/campaigns/new");
    await user.click(await screen.findByRole("radio", { name: "Contract" }));
    await user.selectOptions(screen.getByRole("combobox", { name: "Pricing model" }), "CPA");
    expect(screen.getByRole("textbox", { name: "Booked clicks" })).toBeVisible();
    expect(screen.queryByRole("textbox", { name: "Booked conversions" })).not.toBeInTheDocument();
    expect(within(screen.getByRole("combobox", { name: "Counted" })).getAllByRole("option").map(({ textContent }) => textContent)).toEqual([
      "Impressions",
      "Clicks",
    ]);
  });
});

describe("a campaign", () => {
  const PAGE = { "GET /session": MANAGER, "GET /campaigns/7": CAMPAIGN, "GET /campaigns": [CAMPAIGN, SUMMER] };

  test("says what remains of what is booked, and what it is worth", async () => {
    const sent = answer({ ...PAGE, "PUT /campaigns/7": {} });
    const { user } = open("/campaigns/7");
    const impressions = await screen.findByRole("textbox", { name: "Booked impressions" });
    expect(impressions).toHaveValue("1000");
    expect(screen.getByText("Remaining: 600")).toBeVisible();
    expect(screen.getByText("4.50")).toBeVisible();
    expect(screen.queryByRole("textbox", { name: "Booked clicks" })).not.toBeInTheDocument();
    // With an end and a total, the server works out what is needed per day.
    expect(screen.queryByRole("textbox", { name: "Target per day" })).not.toBeInTheDocument();
    await user.selectOptions(screen.getByRole("combobox", { name: "Pricing model" }), "CPC");
    const clicks = screen.getByRole("textbox", { name: "Booked clicks" });
    expect(clicks.parentElement).not.toHaveTextContent("Remaining");
    await user.type(clicks, "2");
    expect(screen.getByText("Remaining: 0")).toBeVisible();
    const revenue = screen.getByRole("textbox", { name: "Rate / price" });
    await user.clear(revenue);
    await user.type(revenue, "a lot");
    // An override that ends books nothing.
    await user.click(screen.getByRole("radio", { name: "Override" }));
    expect(screen.queryByRole("textbox", { name: "Booked impressions" })).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Save changes" }));
    await saved();
    expect(last(sent, "PUT")).toEqual({
      ...FORM,
      priority: -1,
      target_clicks: 2,
      revenue: "a lot",
      revenue_type: "cpc",
    });
  });

  test("with an end before its start is marked at the end date", async () => {
    answer({
      ...PAGE,
      "PUT /campaigns/7": refusal(422, "Please check the marked fields", { ends_on: "Must not be before the start date" }),
    });
    const { user } = open("/campaigns/7");
    const end = await screen.findByRole("textbox", { name: "End date" });
    await user.click(screen.getByRole("button", { name: "Save changes" }));
    await waitFor(() => expect(end).toHaveAttribute("aria-invalid", "true"));
    expect(end).toHaveAccessibleDescription("Must not be before the start date");
  });

  test("without an end has a target per day", async () => {
    const sent = answer({
      ...PAGE,
      "GET /campaigns/7": { ...CAMPAIGN, priority: 1, ends_on: null, daily_target: { action: "clicks", count: 50 } },
      "PUT /campaigns/7": {},
    });
    const { user } = open("/campaigns/7");
    const target = await screen.findByRole("textbox", { name: "Target per day" });
    expect(target).toHaveValue("50");
    expect(screen.getByRole("combobox", { name: "Counted" })).toHaveDisplayValue("Clicks");
    expect(screen.getByRole("combobox", { name: "Priority level" })).toHaveDisplayValue("1 (lowest)");
    await user.clear(target);
    await user.click(screen.getByRole("button", { name: "Save changes" }));
    await saved();
    expect(last(sent, "PUT")).toEqual({ ...FORM, priority: 1, ends_on: null, daily_target: null });
  });

  test("of the other types keeps its type and weight", async () => {
    const sent = answer({ ...PAGE, "GET /campaigns/7": { ...CAMPAIGN, priority: -2, weight: 4 }, "PUT /campaigns/7": {} });
    const { user, unmount } = open("/campaigns/7");
    expect(await screen.findByRole("radio", { name: "Remnant, ordered by eCPM" })).toBeChecked();
    expect(screen.getByRole("textbox", { name: "Campaign weight" })).toHaveValue("4");
    await user.click(screen.getByRole("button", { name: "Save changes" }));
    await saved();
    expect(last(sent, "PUT")).toMatchObject({ priority: -2, weight: 4, daily_target: null });
    unmount();
    for (const [priority, kind] of [
      [-1, "Override"],
      [0, "Remnant"],
    ] as const) {
      answer({ ...PAGE, "GET /campaigns/7": { ...CAMPAIGN, priority } });
      const shown = open("/campaigns/7");
      expect(await screen.findByRole("radio", { name: kind })).toBeChecked();
      shown.unmount();
    }
  });

  test("is paused, activated, duplicated, moved and deleted", async () => {
    let campaign: CampaignView = { ...CAMPAIGN, inactive_reasons: [] };
    const sent = answer({
      ...PAGE,
      "GET /campaigns/7": () => campaign,
      "GET /campaigns/9": { ...CAMPAIGN, id: 9, name: "Winter jackets (copy)" },
      "GET /advertisers": ADVERTISERS,
      "GET /advertisers/1": ALPINE,
      "PUT /campaigns/status": ({ body }) => {
        const { active } = body as { active: boolean };
        campaign = { ...campaign, status: active ? "running" : "paused", inactive_reasons: active ? [] : ["no_weight", "ended"] };
        return {};
      },
      "POST /campaigns/7/copies": { id: 9 },
      "PUT /campaigns/7/advertiser": {},
      "DELETE /campaigns/7": {},
    });
    const { user, router } = open("/campaigns/7");
    await screen.findByRole("heading", { level: 1, name: "Winter jackets" });
    const main = within(screen.getByRole("main"));
    expect(main.getByRole("link", { name: "Statistics" })).toHaveAttribute("href", "/statistics/campaigns/7");
    expect(within(screen.getByRole("navigation", { name: "Breadcrumbs" })).getByRole("link", { name: "Alpine Outfitters" })).toHaveAttribute(
      "href",
      "/advertisers/1/campaigns",
    );
    const tabs = within(screen.getByRole("navigation", { name: "Winter jackets" }));
    expect(tabs.getAllByRole("link").map(({ textContent }) => textContent)).toEqual([
      "Properties",
      "Banners",
      "Linked zones",
      "Linked trackers",
    ]);
    await user.click(await screen.findByRole("button", { name: "Instead of Winter jackets" }));
    expect(await screen.findByRole("menuitem", { name: "Summer shirts" })).toHaveAttribute("href", "/campaigns/8");
    await user.keyboard("{Escape}");

    await user.click(screen.getByRole("button", { name: "Pause" }));
    expect(await screen.findByText("Its weight is 0.")).toBeVisible();
    expect(screen.getByText("The expiration date has been reached.")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Activate" }));
    await waitFor(() => expect(screen.queryByText("Its weight is 0.")).not.toBeInTheDocument());
    await screen.findByRole("button", { name: "Pause" });

    const actions = async (name: string) => {
      await user.click(screen.getByRole("button", { name: "Actions" }));
      return screen.findByRole("menuitem", { name });
    };
    expect(await actions("Add banner")).toHaveAttribute("href", "/banners/new?campaign=7");
    await user.keyboard("{Escape}");
    await user.click(await actions("Move to another advertiser"));
    const cancelled = await screen.findByRole("dialog", { name: "Move to another advertiser" });
    await user.click(within(cancelled).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    await user.click(await actions("Move to another advertiser"));
    const dialog = within(await screen.findByRole("dialog", { name: "Move to another advertiser" }));
    await user.click(dialog.getByRole("button", { name: "Advertiser" }));
    await user.click(await screen.findByRole("option", { name: "Beach Wear" }));
    await user.click(dialog.getByRole("button", { name: "Move" }));
    expect(await screen.findByText("Moved")).toBeVisible();
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());

    await user.click(await actions("Duplicate"));
    expect(await screen.findByRole("heading", { level: 1, name: "Winter jackets (copy)" })).toBeVisible();
    expect(router.state.location.pathname).toBe("/campaigns/9");
    await router.navigate("/campaigns/7");
    await screen.findByRole("heading", { level: 1, name: "Winter jackets" });
    await user.click(await actions("Delete"));
    await user.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: "Delete" }));
    await waitFor(() => expect(router.state.location.pathname).toBe("/advertisers/1/campaigns"));
    expect(await screen.findByRole("heading", { level: 1, name: "Alpine Outfitters" })).toBeVisible();
    await screen.findByRole("table", { name: "Campaigns" });
    expect(sent.filter(({ method }) => method !== "GET").map(({ method, path, body }) => [method, path, body])).toEqual([
      ["PUT", "/campaigns/status", { ids: [7], active: false }],
      ["PUT", "/campaigns/status", { ids: [7], active: true }],
      ["PUT", "/campaigns/7/advertiser", { advertiser_id: 2 }],
      ["POST", "/campaigns/7/copies", {}],
      ["DELETE", "/campaigns/7", ""],
    ]);
  });

  test("that is duplicated after somebody has gone to another one leaves them there", async () => {
    let finish = () => {};
    const sent = answer({
      ...PAGE,
      "GET /campaigns/8": SUMMER,
      "POST /campaigns/7/copies": () => new Promise((resolve) => (finish = () => resolve({ id: 9 }))),
    });
    const { user, router, client } = open("/campaigns/7");
    await screen.findByRole("heading", { level: 1, name: "Winter jackets" });
    await user.click(screen.getByRole("button", { name: "Actions" }));
    await user.click(await screen.findByRole("menuitem", { name: "Duplicate" }));
    await waitFor(() => expect(last(sent, "POST")).toBeDefined());
    await act(() => router.navigate("/campaigns/8"));
    expect(await screen.findByRole("heading", { level: 1, name: "Summer shirts" })).toBeVisible();
    finish();
    // Done, including what follows it.
    await waitFor(() => expect(client.getMutationCache().findAll({ status: "success" })).toHaveLength(1));
    expect(router.state.navigation.state).toBe("idle");
    expect(router.state.location.pathname).toBe("/campaigns/8");
  });

  test("cannot be deleted without the permission, and links no trackers without conversions", async () => {
    answer({
      ...PAGE,
      "GET /session": { ...MANAGER, permissions: [], features: { ...MANAGER.features, conversions: false } },
    });
    const { user } = open("/campaigns/7");
    await screen.findByRole("heading", { level: 1, name: "Winter jackets" });
    const tabs = within(screen.getByRole("navigation", { name: "Winter jackets" }));
    expect(tabs.getAllByRole("link").map(({ textContent }) => textContent)).toEqual(["Properties", "Banners", "Linked zones"]);
    await user.click(screen.getByRole("button", { name: "Actions" }));
    const menu = within(await screen.findByRole("menu"));
    expect(menu.getAllByRole("menuitem").map(({ textContent }) => textContent)).toEqual([
      "Add banner",
      "Duplicate",
      "Move to another advertiser",
    ]);
  });

  test("is only looked at by its advertiser, from its banners", async () => {
    answer({
      ...PAGE,
      "GET /session": ADVERTISER,
      "GET /campaigns/7": { ...CAMPAIGN, inactive_reasons: ["no_weight"] },
      "GET /banners": [],
    });
    const { user, router } = open("/campaigns/7");
    expect(await screen.findByText("No banners")).toBeVisible();
    expect(router.state.location.pathname).toBe("/campaigns/7/banners");
    expect(screen.queryByRole("button", { name: "Actions" })).not.toBeInTheDocument();
    expect(screen.queryByRole("link", { name: "Add banner" })).not.toBeInTheDocument();
    expect(screen.queryByText("Its weight is 0.")).not.toBeInTheDocument();
    expect(screen.queryByRole("navigation", { name: "Winter jackets" })).not.toBeInTheDocument();
    await user.click(await screen.findByRole("button", { name: "Instead of Winter jackets" }));
    expect(await screen.findByRole("menuitem", { name: "Summer shirts" })).toHaveAttribute("href", "/campaigns/8/banners");
  });

  test("links trackers within the conversion windows", async () => {
    const sent = answer({
      ...PAGE,
      "GET /campaigns/7/trackers": {
        view_window: 3600,
        click_window: 86_400,
        trackers: [
          { id: 1, name: "Checkout", linked: true, status: "approved" },
          { id: 2, name: "Newsletter", linked: false, status: "pending" },
        ],
      },
      "PUT /campaigns/7/trackers": {},
    });
    const { user } = open("/campaigns/7/trackers");
    expect(await screen.findByRole("link", { name: "Checkout" })).toHaveAttribute("href", "/trackers/1");
    const views = within(screen.getByRole("group", { name: "Count views as a conversion within" }));
    expect(views.getByRole("textbox", { name: "hours" })).toHaveValue("1");
    await user.click(screen.getByRole("checkbox", { name: "Newsletter" }));
    await user.click(screen.getByRole("checkbox", { name: "Checkout" }));
    await user.click(screen.getByRole("button", { name: "Save changes" }));
    await saved();
    expect(last(sent, "PUT")).toEqual({ view_window: 3600, click_window: 86_400, links: [{ id: 2, status: "pending" }] });
  });
});
