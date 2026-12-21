import { screen, waitFor, within } from "@testing-library/react";
import { describe, expect, test, vi } from "vitest";

import type { AdvertiserItem } from "@/api/types/AdvertiserItem";
import type { Current } from "@/api/types/Current";
import type { WebsiteItem } from "@/api/types/WebsiteItem";
import { periodOf } from "@/components/period";
import { today } from "@/lib/format";
import { answer, CAMPAIGN, MANAGER, open, refusal } from "@/test/app";

const ADMIN: Current = {
  ...MANAGER,
  is_admin: true,
  account: { id: 1, kind: "admin", name: "Administrator account", entity_id: null, has_other_accounts: true },
};
const ADVERTISER: Current = {
  ...MANAGER,
  account: { id: 3, kind: "advertiser", name: "Alpine Outfitters", entity_id: 1, has_other_accounts: false },
};
const WEBSITE: Current = {
  ...MANAGER,
  account: { id: 4, kind: "website", name: "Daily News", entity_id: 5, has_other_accounts: false },
};

const ADVERTISERS: AdvertiserItem[] = [
  { id: 1, name: "Alpine Outfitters", campaigns: 1, running_campaigns: 1, updated_at: "2026-12-01T10:00:00Z" },
];
const WEBSITES: WebsiteItem[] = [
  { id: 5, name: "Daily News", url: "https://news.example", zones: 2, updated_at: "2026-12-01T10:00:00Z" },
];
const CAMPAIGNS = [CAMPAIGN, { ...CAMPAIGN, id: 8, advertiser_id: 2, advertiser: "Bike World", name: "Summer shirts" }];

const NOW = today(MANAGER.preferences.timezone);
const LAST_MONTH = periodOf("last_month", NOW, MANAGER.preferences.week_start_day);

/** A report as the server sends it. */
const sheet = (name: string) =>
  new Response("report", { headers: { "Content-Disposition": `attachment; filename="${name}.xlsx"` } });

/** The names of the files the browser was asked to save. */
function saved() {
  const names: string[] = [];
  vi.spyOn(URL, "createObjectURL").mockReturnValue("blob:report");
  vi.spyOn(URL, "revokeObjectURL").mockReturnValue();
  vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(function (this: HTMLAnchorElement) {
    names.push(this.download);
  });
  return names;
}

/** What was asked for the reports, in order. */
const reportsAsked = (sent: ReturnType<typeof answer>) =>
  sent.filter(({ path }) => path.startsWith("/reports/")).map(({ path }) => path);

type User = ReturnType<typeof open>["user"];

/** Generates the report and waits until everything on the screen is loaded again. */
async function generate(user: User) {
  const button = screen.getByRole("button", { name: "Generate report" });
  await user.click(button);
  await waitFor(() => expect(button).not.toHaveAttribute("aria-busy"));
}

async function choose(user: User, combobox: string, option: string) {
  await user.click(screen.getByRole("button", { name: combobox }));
  await user.click(await screen.findByRole("option", { name: option }));
}

describe("advanced reports", () => {
  test("a manager limits a report to an advertiser and to worksheets", async () => {
    const names = saved();
    const sent = answer({
      "GET /session": MANAGER,
      "GET /advertisers": ADVERTISERS,
      "GET /websites": WEBSITES,
      "GET /reports/advertising-analysis": () => sheet("advertising-analysis"),
    });
    const { user } = open("/reports");
    const report = await screen.findByRole("combobox", { name: "Report" });
    expect(within(report).getAllByRole("option").map(({ textContent }) => textContent)).toEqual([
      "Advertising analysis report",
      "Campaign analysis report",
      "Campaign delivery report",
      "Conversion tracking report",
    ]);
    expect(screen.getByRole("heading", { level: 2, name: "Advertising analysis report" })).toBeVisible();
    expect(within(screen.getByRole("group", { name: "Period" })).getByRole("button", { name: "Last month" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    expect(await screen.findByRole("button", { name: "Website: All websites" })).toBeVisible();
    await choose(user, "Advertiser: All advertisers", "Alpine Outfitters");
    expect(screen.getByRole("button", { name: "Advertiser: Alpine Outfitters" })).toBeVisible();
    await user.click(screen.getByRole("checkbox", { name: "Zone breakdown" }));
    await generate(user);
    expect(names).toEqual(["advertising-analysis.xlsx"]);

    // Everything again is no limit.
    await choose(user, "Advertiser: Alpine Outfitters", "All advertisers");
    await user.click(screen.getByRole("checkbox", { name: "Daily breakdown" }));
    await user.click(screen.getByRole("checkbox", { name: "Zone breakdown" }));
    await generate(user);
    const { from, to } = LAST_MONTH;
    expect(reportsAsked(sent)).toEqual([
      `/reports/advertising-analysis?from=${from}&to=${to}&advertiser=1&sheets=daily%2Ccampaign`,
      `/reports/advertising-analysis?from=${from}&to=${to}&sheets=campaign%2Czone`,
    ]);
  });

  test("a campaign analysis needs a campaign", async () => {
    saved();
    const sent = answer({
      "GET /session": MANAGER,
      "GET /advertisers": ADVERTISERS,
      "GET /websites": WEBSITES,
      "GET /campaigns": CAMPAIGNS,
      "GET /reports/campaign-analysis": () => sheet("campaign-analysis"),
    });
    const { user } = open("/reports");
    await user.selectOptions(await screen.findByRole("combobox", { name: "Report" }), "Campaign analysis report");
    expect(screen.getByRole("heading", { level: 2, name: "Campaign analysis report" })).toBeVisible();
    expect(screen.queryByRole("button", { name: /^Advertiser/ })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Generate report" })).toBeDisabled();
    await user.click(screen.getByRole("button", { name: "Campaign" }));
    const list = within(await screen.findByRole("listbox"));
    // Campaigns are listed by their advertiser, and there is no report of all of them.
    expect(await list.findByRole("group", { name: "Alpine Outfitters" })).toBeVisible();
    expect(list.getByRole("group", { name: "Bike World" })).toBeVisible();
    expect(list.getAllByRole("option").map(({ textContent }) => textContent)).toEqual(["Winter jackets", "Summer shirts"]);
    await user.click(list.getByRole("option", { name: "Summer shirts" }));
    expect(screen.getByRole("button", { name: "Campaign: Summer shirts" })).toBeVisible();
    await generate(user);
    const { from, to } = LAST_MONTH;
    expect(reportsAsked(sent)).toEqual([
      `/reports/campaign-analysis?from=${from}&to=${to}&campaign=8&sheets=daily%2Cbanner%2Czone`,
    ]);
  });

  test("a report covers the chosen period", async () => {
    saved();
    const sent = answer({
      "GET /session": MANAGER,
      "GET /advertisers": ADVERTISERS,
      "GET /websites": WEBSITES,
      "GET /reports/campaign-delivery": () => sheet("campaign-delivery"),
    });
    const { user } = open("/reports");
    await user.selectOptions(await screen.findByRole("combobox", { name: "Report" }), "Campaign delivery report");
    expect(screen.queryByText("Worksheets")).not.toBeInTheDocument();
    const period = within(screen.getByRole("group", { name: "Period" }));
    await user.click(period.getByRole("button", { name: "Last month" }));
    const from = await screen.findByRole("textbox", { name: "From" });
    await user.clear(from);
    await user.type(from, "2026-11-02");
    await user.clear(screen.getByRole("textbox", { name: "To" }));
    await user.type(screen.getByRole("textbox", { name: "To" }), "2026-11-08");
    await user.keyboard("{Escape}");
    expect(period.getByRole("button", { name: "2 to 8 Nov 2026" })).toHaveAttribute("aria-pressed", "true");
    await generate(user);
    await user.click(period.getByRole("button", { name: "Today" }));
    await generate(user);
    expect(reportsAsked(sent)).toEqual([
      "/reports/campaign-delivery?from=2026-11-02&to=2026-11-08",
      `/reports/campaign-delivery?from=${NOW}&to=${NOW}`,
    ]);
  });

  test("problems with a report are shown above it", async () => {
    const names = saved();
    answer({
      "GET /session": MANAGER,
      "GET /advertisers": ADVERTISERS,
      "GET /websites": WEBSITES,
      "GET /reports/advertising-analysis": refusal(422, "Please check the marked fields", {
        sheets: "Choose at least one worksheet",
      }),
    });
    const { user } = open("/reports");
    await screen.findByRole("button", { name: "Website: All websites" });
    for (const name of ["Daily breakdown", "Campaign breakdown", "Zone breakdown"]) {
      await user.click(screen.getByRole("checkbox", { name }));
    }
    await user.click(screen.getByRole("button", { name: "Generate report" }));
    const problem = within(await screen.findByRole("alert"));
    expect(problem.getByText("Please check the marked fields")).toBeVisible();
    expect(problem.getByText("sheets: Choose at least one worksheet")).toBeVisible();
    // Said once, not in a message as well.
    expect(screen.getAllByText("Please check the marked fields")).toHaveLength(1);
    expect(screen.getByRole("button", { name: "Generate report" })).toBeEnabled();
    expect(names).toEqual([]);
  });

  test("a report that the browser cannot save is a problem too", async () => {
    vi.spyOn(URL, "createObjectURL").mockImplementation(() => {
      throw new Error("No room left");
    });
    answer({
      "GET /session": MANAGER,
      "GET /advertisers": ADVERTISERS,
      "GET /websites": WEBSITES,
      "GET /reports/advertising-analysis": () => sheet("advertising-analysis"),
    });
    const { user } = open("/reports");
    await screen.findByRole("button", { name: "Website: All websites" });
    await user.click(screen.getByRole("button", { name: "Generate report" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("The file could not be saved");
    expect(screen.getByRole("button", { name: "Generate report" })).toBeEnabled();
  });

  test("an advertiser chooses among their campaigns only", async () => {
    saved();
    const sent = answer({
      "GET /session": ADVERTISER,
      "GET /campaigns": CAMPAIGNS.slice(0, 1),
      "GET /reports/campaign-delivery": () => sheet("campaign-delivery"),
    });
    const { user } = open("/reports");
    const report = await screen.findByRole("combobox", { name: "Report" });
    expect(within(report).getAllByRole("option").map(({ textContent }) => textContent)).toEqual([
      "Campaign analysis report",
      "Campaign delivery report",
      "Conversion tracking report",
    ]);
    expect(await screen.findByRole("button", { name: "Campaign" })).toBeVisible();
    await user.selectOptions(report, "Campaign delivery report");
    expect(screen.queryByRole("button", { name: /^(Advertiser|Website|Campaign)/ })).not.toBeInTheDocument();
    await generate(user);
    const { from, to } = LAST_MONTH;
    expect(reportsAsked(sent)).toEqual([`/reports/campaign-delivery?from=${from}&to=${to}`]);
  });

  test("a website limits nothing, and has no conversion report without conversions", async () => {
    saved();
    const sent = answer({
      "GET /session": { ...WEBSITE, features: { ...WEBSITE.features, conversions: false } },
      "GET /reports/advertising-analysis": () => sheet("advertising-analysis"),
    });
    const { user } = open("/reports");
    expect(await screen.findByRole("heading", { level: 2, name: "Advertising analysis report" })).toBeVisible();
    expect(screen.queryByRole("combobox", { name: "Report" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /^(Advertiser|Website)/ })).not.toBeInTheDocument();
    await generate(user);
    const { from, to } = LAST_MONTH;
    expect(reportsAsked(sent)).toEqual([
      `/reports/advertising-analysis?from=${from}&to=${to}&sheets=daily%2Ccampaign%2Czone`,
    ]);
  });

  test("a website with conversions can track them", async () => {
    answer({ "GET /session": WEBSITE });
    const { user } = open("/reports");
    const report = await screen.findByRole("combobox", { name: "Report" });
    expect(within(report).getAllByRole("option").map(({ textContent }) => textContent)).toEqual([
      "Advertising analysis report",
      "Conversion tracking report",
    ]);
    await user.selectOptions(report, "Conversion tracking report");
    expect(screen.getByRole("heading", { level: 2, name: "Conversion tracking report" })).toBeVisible();
    expect(screen.getAllByRole("checkbox").map((box) => box.closest("label")?.textContent)).toEqual([
      "Performance by day",
      "Conversions by day",
      "Variables by day",
      "Variables by value",
      "Conversion detail",
    ]);
  });

  test("the administrator breaks down the accounts", async () => {
    saved();
    const sent = answer({
      "GET /session": ADMIN,
      "GET /session/accounts": [],
      "GET /reports/account-breakdown": () => sheet("account-breakdown"),
    });
    const { user } = open("/reports");
    expect(await screen.findByRole("heading", { level: 2, name: "Account breakdown" })).toBeVisible();
    expect(screen.queryByRole("combobox", { name: "Report" })).not.toBeInTheDocument();
    expect(screen.queryByRole("checkbox")).not.toBeInTheDocument();
    await generate(user);
    const { from, to } = LAST_MONTH;
    expect(reportsAsked(sent)).toEqual([`/reports/account-breakdown?from=${from}&to=${to}`]);
  });

  test("a report that is no longer offered gives way to the first one", async () => {
    saved();
    let session = MANAGER;
    const sent = answer({
      "GET /session": () => session,
      "GET /advertisers": ADVERTISERS,
      "GET /websites": WEBSITES,
      "GET /campaigns": CAMPAIGNS,
      "GET /reports/conversion-tracking": () => {
        // Conversions are switched off in the meantime.
        session = { ...MANAGER, features: { ...MANAGER.features, conversions: false } };
        return sheet("conversion-tracking");
      },
    });
    const { user } = open("/reports");
    await user.selectOptions(await screen.findByRole("combobox", { name: "Report" }), "Conversion tracking report");
    expect(await screen.findByRole("button", { name: "Campaign: All campaigns" })).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Generate report" }));
    expect(await screen.findByRole("heading", { level: 2, name: "Advertising analysis report" })).toBeVisible();
    const report = within(screen.getByRole("combobox", { name: "Report" }));
    expect(report.queryByRole("option", { name: "Conversion tracking report" })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Website: All websites" })).toBeVisible();
    // Everything that was on the screen has been loaded again.
    const times = (path: string) => sent.filter((call) => call.path === path).length;
    await waitFor(() => expect(["/session", "/advertisers", "/campaigns", "/websites"].map(times)).toEqual([2, 2, 2, 2]));
  });
});
