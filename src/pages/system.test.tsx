import { screen, waitFor, within } from "@testing-library/react";
import { describe, expect, test } from "vitest";

import type { AuditEntry } from "@/api/types/AuditEntry";
import type { Current } from "@/api/types/Current";
import type { EventView } from "@/api/types/EventView";
import type { MaintenanceRunView } from "@/api/types/MaintenanceRunView";
import type { SearchResult } from "@/api/types/SearchResult";
import { answer, MANAGER, open, refusal, type Sent } from "@/test/app";

const ADMIN: Current = {
  ...MANAGER,
  is_admin: true,
  account: { id: 1, kind: "admin", name: "Administrator account", entity_id: null, has_other_accounts: true },
};

/** What the frame of an administrator asks for. */
const AS_ADMIN = { "GET /session": ADMIN, "GET /session/accounts": [] };

const entry = (id: number, more: Partial<AuditEntry>): AuditEntry => ({
  id,
  at: "2026-12-18T09:30:00Z",
  username: "maria",
  action: "update",
  context: "campaign",
  context_id: 7,
  parent_id: 1,
  name: "Winter jackets",
  fields: {},
  ...more,
});

const ADDED = entry(1, {
  action: "create",
  fields: { name: "Winter jackets", weight: 0, comments: "", target: null, caps: { total: 3 } },
});
const CHANGED = entry(2, {
  context: "zone",
  context_id: 4,
  name: null,
  fields: {
    name: { from: "", to: "Top" },
    width: { from: null, to: 300 },
    size: { to: { width: 300 } },
    height: { from: 250, to: "" },
  },
});
const DELETED = entry(3, { action: "delete", context: "banner", context_id: 3, name: "Jackets" });
const PERSON = entry(4, { context: "user", context_id: 9, name: "anna" });

/** The paths of the requests for one part of the API, in the order they were sent. */
const pathsOf = (sent: Sent[], start: string) =>
  sent.filter(({ method, path }) => method === "GET" && path.startsWith(start)).map(({ path }) => path);

/** The texts of the rows of a table without a name: the details of an entry. */
function details() {
  const table = screen.getByRole("columnheader", { name: "Field" }).closest("table")!;
  return within(table)
    .getAllByRole("row")
    .map((row) => [...row.children].map((cell) => cell.textContent));
}

describe("the audit trail", () => {
  test("shows what was added, changed and deleted, with links to what is still there", async () => {
    answer({ ...AS_ADMIN, "GET /audit": { rows: [ADDED, CHANGED, DELETED, PERSON], total: 4 } });
    const { user } = open("/audit");
    const table = await screen.findByRole("table", { name: "Audit trail" });
    // An administrator sees everything, so there is nothing to narrow it down by.
    expect(screen.queryByRole("button", { name: /^Advertiser/ })).not.toBeInTheDocument();
    const trail = within(table);
    expect(trail.getByRole("link", { name: "Campaign: Winter jackets" })).toHaveAttribute("href", "/campaigns/7");
    expect(trail.getByRole("link", { name: "Zone: #4" })).toHaveAttribute("href", "/zones/4");
    expect(trail.getByText("Banner: Jackets")).toBeVisible();
    expect(trail.queryByRole("link", { name: "Banner: Jackets" })).not.toBeInTheDocument();
    expect(trail.getByText("User: anna")).toBeVisible();
    expect(trail.queryByRole("link", { name: "User: anna" })).not.toBeInTheDocument();
    expect(trail.getByText("Added")).toBeVisible();
    expect(trail.getAllByText("Changed")).toHaveLength(2);
    expect(trail.getByText("Deleted")).toBeVisible();
    expect(trail.getAllByText("2026-12-18 10:30")).toHaveLength(4);

    const added = trail.getByRole("button", { name: "Details of Campaign: Winter jackets" });
    expect(added).toHaveAttribute("aria-expanded", "false");
    await user.click(added);
    expect(added).toHaveAttribute("aria-expanded", "true");
    // Empty values are left out.
    expect(details()).toEqual([
      ["Field", "Value"],
      ["name", "Winter jackets"],
      ["weight", "0"],
      ["caps", '{"total":3}'],
    ]);
    await user.click(added);
    expect(added).toHaveAttribute("aria-expanded", "false");
    expect(screen.queryByRole("columnheader", { name: "Field" })).not.toBeInTheDocument();

    await user.click(trail.getByRole("button", { name: "Details of Zone: #4" }));
    expect(details()).toEqual([
      ["Field", "Old value", "New value"],
      ["name", "-", "Top"],
      ["width", "-", "300"],
      ["size", "-", '{"width":300}'],
      ["height", "250", "-"],
    ]);
  });

  test("is sorted by date and turned page by page", async () => {
    const sent = answer({ ...AS_ADMIN, "GET /audit": { rows: [ADDED], total: 60 } });
    const { user, router } = open("/audit");
    await screen.findByRole("table", { name: "Audit trail" });
    expect(screen.getByRole("columnheader", { name: "Date" })).toHaveAttribute("aria-sort", "descending");
    await user.click(screen.getByRole("button", { name: "Date" }));
    expect(await screen.findByRole("columnheader", { name: "Date" })).toHaveAttribute("aria-sort", "ascending");
    expect(router.state.location.search).toBe("?oldest=1");
    await user.click(screen.getByRole("button", { name: "Date" }));
    expect(await screen.findByRole("columnheader", { name: "Date" })).toHaveAttribute("aria-sort", "descending");
    expect(router.state.location.search).toBe("");

    await user.click(screen.getByRole("button", { name: "Next" }));
    expect(await screen.findByText("2 / 3")).toBeVisible();
    expect(router.state.location.search).toBe("?per_page=25&page=2");
    await user.selectOptions(screen.getByRole("combobox", { name: "Items per page" }), "50");
    expect(await screen.findByText("1 / 2")).toBeVisible();
    expect(router.state.location.search).toBe("?per_page=50");
    expect(pathsOf(sent, "/audit")).toEqual([
      "/audit?page=1&per_page=25",
      "/audit?oldest_first=true&page=1&per_page=25",
      "/audit?page=2&per_page=25",
      "/audit?page=1&per_page=50",
    ]);
  });

  test("a page and its size can be given in the address", async () => {
    const sent = answer({ ...AS_ADMIN, "GET /audit": { rows: [ADDED], total: 60 } });
    open("/audit?page=3&per_page=10&oldest=1");
    expect(await screen.findByText("3 / 6")).toBeVisible();
    expect(pathsOf(sent, "/audit")).toEqual(["/audit?oldest_first=true&page=3&per_page=10"]);
  });

  test("a manager narrows it down to an advertiser, a campaign, a website and a zone", async () => {
    const sent = answer({
      "GET /session": MANAGER,
      "GET /advertisers": [{ id: 1, name: "Alpine Outfitters" }],
      "GET /campaigns": [{ id: 7, name: "Winter jackets" }],
      "GET /websites": [{ id: 5, name: "Daily News" }],
      "GET /zones": [{ id: 4, name: "Top" }],
      "GET /audit": { rows: [], total: 0 },
    });
    const { user } = open("/audit");
    expect(await screen.findByText("No entries")).toBeVisible();
    const choose = async (box: string, option: string) => {
      await user.click(await screen.findByRole("button", { name: box }));
      await user.click(await screen.findByRole("option", { name: option }));
      expect(await screen.findByText("No entries")).toBeVisible();
    };
    // Campaigns and zones can only be chosen from those of an advertiser and a website.
    expect(screen.queryByRole("button", { name: /^Campaign/ })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /^Zone/ })).not.toBeInTheDocument();
    await choose("Advertiser: All advertisers", "Alpine Outfitters");
    await choose("Campaign: All campaigns", "Winter jackets");
    await choose("Website: All websites", "Daily News");
    await choose("Zone: All zones", "Top");
    // Another advertiser has other campaigns.
    await choose("Advertiser: Alpine Outfitters", "All advertisers");
    expect(screen.queryByRole("button", { name: /^Campaign/ })).not.toBeInTheDocument();
    await choose("Zone: Top", "All zones");
    await choose("Website: Daily News", "All websites");
    expect(screen.queryByRole("button", { name: /^Zone/ })).not.toBeInTheDocument();
    expect(pathsOf(sent, "/audit")).toEqual([
      "/audit?page=1&per_page=25",
      "/audit?advertiser=1&page=1&per_page=25",
      "/audit?advertiser=1&campaign=7&page=1&per_page=25",
      "/audit?advertiser=1&campaign=7&website=5&page=1&per_page=25",
      "/audit?advertiser=1&campaign=7&website=5&zone=4&page=1&per_page=25",
      "/audit?website=5&zone=4&page=1&per_page=25",
      "/audit?website=5&page=1&per_page=25",
    ]);
    expect(pathsOf(sent, "/campaigns")).toEqual(["/campaigns?advertiser_id=1"]);
    expect(pathsOf(sent, "/zones")).toEqual(["/zones?website_id=5"]);
  });
});

describe("the event log", () => {
  const event = (id: number, more: Partial<EventView> = {}): EventView => ({
    id,
    at: "2026-12-18T09:30:00Z",
    kind: "maintenance_failed",
    object_id: null,
    details: "The database could not be reached\nIt is tried again",
    ...more,
  });

  test("lists what the server did, page by page", async () => {
    const sent = answer({
      ...AS_ADMIN,
      "GET /events": ({ path }) => ({
        rows: /[?&]page=2/.test(path) ? [event(2, { kind: "priorities" })] : [event(1)],
        total: 30,
      }),
    });
    const { user } = open("/events");
    expect(await screen.findByText("maintenance failed")).toBeVisible();
    expect(screen.getByText(/The database could not be reached/)).toHaveTextContent(
      "The database could not be reached It is tried again",
    );
    await user.click(screen.getByRole("button", { name: "Next" }));
    expect(await screen.findByText("priorities")).toBeVisible();
    expect(screen.getByText("2 / 2")).toBeVisible();
    await user.selectOptions(screen.getByRole("combobox", { name: "Items per page" }), "50");
    expect(await screen.findByText("maintenance failed")).toBeVisible();
    expect(pathsOf(sent, "/events")).toEqual([
      "/events?page=1&per_page=25",
      "/events?page=2&per_page=25",
      "/events?page=1&per_page=50",
    ]);
  });

  test("says when there is nothing", async () => {
    answer({ ...AS_ADMIN, "GET /events": { rows: [], total: 0 } });
    open("/events");
    expect(await screen.findByText("No entries")).toBeVisible();
  });
});

describe("maintenance", () => {
  const run = (id: number, more: Partial<MaintenanceRunView>): MaintenanceRunView => ({
    id,
    kind: "statistics",
    started_at: "2026-12-18T09:00:00Z",
    ended_at: "2026-12-18T09:01:00Z",
    updated_to: "2026-12-18T09:00:00Z",
    error: "",
    ...more,
  });

  test("shows the latest runs and how they ended", async () => {
    answer({
      ...AS_ADMIN,
      "GET /maintenance": [
        run(1, {}),
        run(2, { kind: "priority", ended_at: null, updated_to: null }),
        run(3, { error: "The database could not be reached" }),
      ],
    });
    open("/maintenance");
    const runs = within(await screen.findByRole("table", { name: "Runs" }));
    const rows = runs.getAllByRole("row").slice(1);
    expect(rows.map((row) => within(row).getAllByRole("cell")[0]?.textContent)).toEqual([
      "Statistics",
      "Priorities",
      "Statistics",
    ]);
    expect(within(rows[0]!).getByText("Done")).toBeVisible();
    expect(within(rows[1]!).getByText("Running")).toBeVisible();
    expect(within(rows[1]!).getAllByText("-")).toHaveLength(2);
    expect(within(rows[2]!).getByText("The database could not be reached")).toHaveAttribute(
      "title",
      "The database could not be reached",
    );
  });

  test("says when it never ran", async () => {
    answer({ ...AS_ADMIN, "GET /maintenance": [] });
    open("/maintenance");
    expect(await screen.findByText("No runs")).toBeVisible();
  });

  test("priorities and the delivery cache are renewed by hand", async () => {
    const sent = answer({
      ...AS_ADMIN,
      "GET /maintenance": [],
      "POST /maintenance/priorities": {},
      "POST /maintenance/cache": {},
    });
    const { user } = open("/maintenance");
    await screen.findByText("No runs");
    const reloads = () => pathsOf(sent, "/maintenance").length;
    const press = async (name: string, done: string) => {
      const before = reloads();
      const button = screen.getByRole("button", { name });
      await user.click(button);
      expect(await screen.findByText(done)).toBeVisible();
      // Everything on the screen is loaded again afterwards.
      await waitFor(() => expect(reloads()).toBe(before + 1));
      await waitFor(() => expect(button).toBeEnabled());
    };
    await press("Recalculate priorities", "The priorities are being recalculated");
    await press("Rebuild the delivery cache", "The servers are reloading");
    expect(sent.filter(({ method }) => method === "POST").map(({ path, body }) => [path, body])).toEqual([
      ["/maintenance/priorities", {}],
      ["/maintenance/cache", {}],
    ]);
  });
});

describe("the search", () => {
  const FOUND: SearchResult[] = [
    { kind: "campaign", id: 7, name: "Winter jackets", parent: "Alpine Outfitters", manager: "Northern Media" },
    { kind: "rule_set", id: 1, name: "Winter weekdays", parent: "Daily News", manager: "Northern Media" },
  ];

  /** The form of the page, not the one in the band. */
  const form = () => within(screen.getByRole("search", { name: "Name or id" }));

  test("is typed on the page, and narrowed to a type and back", async () => {
    const sent = answer({ ...AS_ADMIN, "GET /search": FOUND });
    const { user, router } = open("/search");
    await screen.findByRole("search", { name: "Name or id" });
    const field = form().getByRole("searchbox", { name: "Name or id" });
    expect(field).toHaveFocus();
    expect(screen.queryByText("Nothing found")).not.toBeInTheDocument();
    await user.type(field, "winter");
    await user.click(form().getByRole("button", { name: "Search" }));
    expect(await screen.findByText("2 results")).toBeVisible();
    // An administrator also sees whose it is.
    const results = within(screen.getByText("2 results").closest("section")!);
    expect(results.getAllByRole("listitem").map(({ textContent }) => textContent)).toEqual([
      "Winter jacketsCampaign · Alpine Outfitters · Northern MediaStatistics",
      "Winter weekdaysDelivery rule set · Daily News · Northern Media",
    ]);
    await user.selectOptions(form().getByRole("combobox", { name: "Type" }), "Delivery rule sets");
    expect(await screen.findByText("1 result")).toBeVisible();
    expect(router.state.location.search).toBe("?query=winter&kind=rule_set");
    // A new search keeps the type.
    const again = form().getByRole("searchbox", { name: "Name or id" });
    await user.clear(again);
    await user.type(again, "weekdays");
    await user.click(form().getByRole("button", { name: "Search" }));
    await waitFor(() => expect(router.state.location.search).toBe("?query=weekdays&kind=rule_set"));
    expect(await screen.findByText("1 result")).toBeVisible();
    await user.selectOptions(form().getByRole("combobox", { name: "Type" }), "All types");
    expect(await screen.findByText("2 results")).toBeVisible();
    expect(router.state.location.search).toBe("?query=weekdays");
    expect(pathsOf(sent, "/search")).toEqual(["/search?query=winter", "/search?query=weekdays"]);
  });

  test("a result opens what was found, as the account it belongs to", async () => {
    const SET = {
      id: 1,
      website_id: 5,
      website: "Daily News",
      name: "Winter weekdays",
      description: "",
      comments: "",
      rules: [],
      used_by: 0,
    };
    const sent = answer({
      "GET /session": MANAGER,
      "GET /search": FOUND,
      "PUT /session/object": MANAGER,
      "GET /rule-sets/1": SET,
    });
    const { user, router } = open("/search?query=winter");
    expect(await screen.findByText("2 results")).toBeVisible();
    // A manager knows whose it is.
    expect(screen.getByText("Campaign · Alpine Outfitters")).toBeVisible();
    // There are no statistics of delivery rule sets.
    expect(screen.getAllByRole("button", { name: /^Statistics of/ }).map((button) => button.getAttribute("aria-label"))).toEqual([
      "Statistics of Winter jackets",
    ]);
    await user.click(screen.getByRole("button", { name: /^Winter weekdays/ }));
    await waitFor(() => expect(router.state.location.pathname).toBe("/rule-sets/1"));
    expect(await screen.findByRole("heading", { level: 1, name: "Winter weekdays" })).toBeVisible();
    expect(sent.find(({ method }) => method === "PUT")?.body).toEqual({ kind: "rule_set", id: 1 });
  });

  test("the statistics of a result are one click away", async () => {
    const sent = answer({
      "GET /session": MANAGER,
      "GET /search": FOUND,
      "PUT /session/object": MANAGER,
      "GET /statistics": refusal(403, "Not part of this test"),
    });
    const { user, router } = open("/search?query=winter");
    await user.click(await screen.findByRole("button", { name: "Statistics of Winter jackets" }));
    await waitFor(() => expect(router.state.location.pathname).toBe("/statistics/campaigns/7"));
    expect(await screen.findByRole("heading", { level: 1, name: "No access" })).toBeVisible();
    expect(sent.find(({ method }) => method === "PUT")?.body).toEqual({ kind: "campaign", id: 7 });
  });

  test("says when nothing is found", async () => {
    answer({ "GET /session": MANAGER, "GET /search": [] });
    open("/search?query=nothing");
    expect(await screen.findByText("Nothing found")).toBeVisible();
    expect(screen.queryByRole("combobox", { name: "Type" })).not.toBeInTheDocument();
    expect(screen.queryByText(/results?$/)).not.toBeInTheDocument();
  });
});
