import { screen, within } from "@testing-library/react";
import { describe, expect, test, vi } from "vitest";

import type { AuditEntry } from "@/api/types/AuditEntry";
import type { Current } from "@/api/types/Current";
import type { Dashboard } from "@/api/types/Dashboard";
import { answer, MANAGER, open, refusal } from "@/test/app";

const ADMIN: Current = {
  ...MANAGER,
  is_admin: true,
  account: { id: 1, kind: "admin", name: "Administrator account", entity_id: null, has_other_accounts: true },
};

const NOTHING: Dashboard = {
  days: [],
  previous_impressions: 0,
  previous_clicks: 0,
  has_campaigns: false,
  campaigns: [],
  changes: [],
};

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

const status = (from: string, to: string) => ({ status: { from, to } });

/** The texts of the entries of a part of the page. */
const entries = (title: string) =>
  within(screen.getByRole("region", { name: title }))
    .getAllByRole("listitem")
    .map(({ textContent }) => textContent);

describe("the first page", () => {
  test("shows the last seven days against the seven before", async () => {
    const impressions = [100, 200, 0, 300, 400, 500, 600];
    const days = impressions.map((count, index) => ({
      day: `2026-12-${14 + index}`,
      impressions: count,
      clicks: count / 100,
    }));
    answer({
      "GET /session": MANAGER,
      "GET /dashboard": { ...NOTHING, days, previous_impressions: 1000, previous_clicks: 30 },
    });
    const { user } = open("/");
    expect(await screen.findByRole("img", { name: "Impressions: average 300, highest 600 (Today)" })).toBeVisible();
    const figures = screen.getAllByRole("definition").map(({ textContent }) => textContent);
    expect(figures).toEqual([
      "2,100+110.0% vs previous 7 days",
      "21−30.0% vs previous 7 days",
      "1.00%−2.00 pt vs previous 7 days",
    ]);
    const shown = within(screen.getByRole("group", { name: "Shown in the chart" }));
    await user.click(shown.getByRole("button", { name: "Clicks" }));
    expect(screen.getByRole("heading", { name: "Clicks per day" })).toBeVisible();
    expect(await screen.findByRole("img", { name: "Clicks: average 3, highest 6 (Today)" })).toBeVisible();
    await user.click(shown.getByRole("button", { name: "CTR" }));
    expect(screen.getByRole("heading", { name: "CTR per day" })).toBeVisible();
    // Days without impressions have no rate. The first of the highest is named.
    expect(await screen.findByRole("img", { name: "CTR: average 1.00%, highest 1.00% (Mon 14)" })).toBeVisible();
  });

  test("the axis of the chart is in the unit of what is shown", async () => {
    // jsdom has no layout, so the chart is given room of its own.
    vi.spyOn(Element.prototype, "clientWidth", "get").mockReturnValue(640);
    vi.spyOn(Element.prototype, "clientHeight", "get").mockReturnValue(240);
    const days = [0, 1500, 3000].map((impressions, index) => ({
      day: `2026-12-${18 + index}`,
      impressions,
      clicks: impressions / 100,
    }));
    answer({ "GET /session": MANAGER, "GET /dashboard": { ...NOTHING, days } });
    const { user } = open("/");
    const chart = await screen.findByRole("img", { name: /^Impressions/ });
    expect(await within(chart).findByText("3K")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "CTR" }));
    expect(await within(screen.getByRole("img", { name: /^CTR/ })).findByText("1.0%")).toBeInTheDocument();
  });

  test("tells what happened to campaigns and what else was changed", async () => {
    const campaigns = [
      entry(1, { action: "create" }),
      entry(2, { fields: status("paused", "running") }),
      entry(3, { fields: status("running", "paused") }),
      entry(4, { fields: status("running", "expired") }),
      entry(5, { context_id: 8, name: null, fields: { weight: { from: 1, to: 2 } } }),
      entry(6, { action: "delete", name: "Summer shirts" }),
    ];
    const changes = [
      entry(7, { context: "zone", context_id: 4, name: "Top" }),
      entry(8, { username: "anna", action: "delete", context: "banner", context_id: 3, name: "Jackets" }),
      entry(9, { action: "create", context: "user", context_id: 9, name: "eva" }),
    ];
    answer({ "GET /session": MANAGER, "GET /dashboard": { ...NOTHING, has_campaigns: true, campaigns, changes } });
    open("/");
    await screen.findByRole("region", { name: "Campaign activity" });
    const at = "2026-12-18 10:30";
    expect(entries("Campaign activity")).toEqual([
      `Winter jacketsAdded${at}`,
      `Winter jacketsStarted${at}`,
      `Winter jacketsPaused${at}`,
      `Winter jacketsCompleted${at}`,
      `#8Changed${at}`,
      `Summer shirtsDeleted${at}`,
    ]);
    const activity = within(screen.getByRole("region", { name: "Campaign activity" }));
    expect(activity.getByRole("link", { name: "#8" })).toHaveAttribute("href", "/campaigns/8");
    expect(activity.queryByRole("link", { name: "Summer shirts" })).not.toBeInTheDocument();
    expect(entries("Recent changes")).toEqual([
      `maria changed zone Top${at}`,
      `anna deleted banner Jackets${at}`,
      `maria added user eva${at}`,
    ]);
    const recent = within(screen.getByRole("region", { name: "Recent changes" }));
    expect(recent.getByRole("link", { name: "Top" })).toHaveAttribute("href", "/zones/4");
    expect(recent.queryByRole("link", { name: "Jackets" })).not.toBeInTheDocument();
    expect(recent.queryByRole("link", { name: "eva" })).not.toBeInTheDocument();
    expect(recent.getByRole("link", { name: "Audit trail" })).toHaveAttribute("href", "/audit");
  });

  test("a new manager is asked for a first campaign", async () => {
    answer({ "GET /session": { ...MANAGER, permissions: [] }, "GET /dashboard": NOTHING });
    open("/");
    expect(await screen.findByText("No campaigns")).toBeVisible();
    const activity = within(screen.getByRole("region", { name: "Campaign activity" }));
    expect(activity.getByRole("link", { name: "Add campaign" })).toHaveAttribute("href", "/campaigns/new");
    expect(screen.getByText("No recent changes")).toBeVisible();
    // Only somebody who may read the audit trail is led there.
    expect(screen.queryByRole("link", { name: "Audit trail" })).not.toBeInTheDocument();
    const shortcuts = within(screen.getByRole("navigation", { name: "Shortcuts" }));
    expect(shortcuts.getAllByRole("link").map((link) => [link.textContent, link.getAttribute("href")])).toEqual([
      ["Add advertiser", "/advertisers/new"],
      ["Add campaign", "/campaigns/new"],
      ["Add banner", "/banners/new"],
      ["Add website", "/websites/new"],
    ]);
  });

  test("campaigns that were quiet for a week have no activity", async () => {
    answer({ "GET /session": MANAGER, "GET /dashboard": { ...NOTHING, has_campaigns: true } });
    open("/");
    expect(await screen.findByText("No recent activity")).toBeVisible();
    const activity = within(screen.getByRole("region", { name: "Campaign activity" }));
    expect(activity.queryByRole("link", { name: "Add campaign" })).not.toBeInTheDocument();
  });

  test("an administrator gets the managers instead of shortcuts", async () => {
    answer({ "GET /session": ADMIN, "GET /session/accounts": [], "GET /managers": [], "GET /dashboard": NOTHING });
    open("/");
    expect(await screen.findByText("No managers")).toBeVisible();
    expect(await screen.findByText("No campaigns")).toBeVisible();
    // Campaigns are added by managers.
    expect(screen.queryByRole("link", { name: "Add campaign" })).not.toBeInTheDocument();
    expect(screen.queryByRole("navigation", { name: "Shortcuts" })).not.toBeInTheDocument();
    expect(within(screen.getByRole("main")).getByRole("link", { name: "Add manager" })).toHaveAttribute(
      "href",
      "/managers/new",
    );
  });

  test("an advertiser has no dashboard and starts with the statistics", async () => {
    const sent = answer({
      "GET /session": {
        ...MANAGER,
        account: { id: 5, kind: "advertiser", name: "Alpine Outfitters", entity_id: 1, has_other_accounts: false },
        permissions: [],
      },
      "GET /statistics": refusal(403, "Not part of this test"),
    });
    const { router } = open("/");
    expect(await screen.findByText("Not part of this test")).toBeVisible();
    expect(router.state.location.pathname).toBe("/statistics");
    expect(sent.some(({ path }) => path === "/dashboard")).toBe(false);
  });
});
