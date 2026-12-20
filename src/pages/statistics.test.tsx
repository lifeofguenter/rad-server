import { screen, waitFor, within } from "@testing-library/react";
import { describe, expect, test, vi } from "vitest";

import type { Crumb } from "@/api/types/Crumb";
import type { Current } from "@/api/types/Current";
import type { Figures } from "@/api/types/Figures";
import type { Statistics } from "@/api/types/Statistics";
import type { StatisticsColumn } from "@/api/types/StatisticsColumn";
import type { StatisticsRow } from "@/api/types/StatisticsRow";
import { periodOf } from "@/components/period";
import { today } from "@/lib/format";
import { answer, MANAGER, open, refusal, type Sent } from "@/test/app";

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
  account: { id: 4, kind: "website", name: "Daily News", entity_id: 1, has_other_accounts: false },
};

const NOTHING: Figures = {
  requests: 0,
  impressions: 0,
  clicks: 0,
  ctr: 0,
  conversions: 0,
  pending_conversions: 0,
  impression_sr: 0,
  click_sr: 0,
  revenue: 0,
  basket_value: 0,
  items: 0,
  ecpm: 0,
  ecpc: 0,
  ecps: 0,
};

/** A row that has seen some traffic. */
const row = (key: string, name: string, figures: Partial<Figures> = {}): StatisticsRow => ({
  ...NOTHING,
  impressions: 100,
  clicks: 2,
  ctr: 0.02,
  ...figures,
  key,
  name,
});

/** A row without any traffic. */
const IDLE = { impressions: 0, clicks: 0, ctr: 0 };

const statistics = (rows: StatisticsRow[], more: Partial<Statistics> = {}): Statistics => ({
  from: "2026-12-01",
  to: "2026-12-19",
  path: [],
  columns: ["impressions", "clicks", "ctr"],
  rows,
  total: { ...NOTHING, impressions: 1000, clicks: 20, ctr: 0.02 },
  ...more,
});

const ALPINE: Crumb = { kind: "advertiser", id: 1, name: "Alpine Outfitters" };
const JACKETS: Crumb = { kind: "campaign", id: 7, name: "Winter jackets" };
const NEWS: Crumb = { kind: "website", id: 1, name: "Daily News" };

const NOW = today(MANAGER.preferences.timezone);
const MONTH = periodOf("this_month", NOW, MANAGER.preferences.week_start_day);
/** The days of this month in the address of a request. */
const THIS_MONTH = `from=${MONTH.from}&to=${MONTH.to}`;

/** The parameters of a request. */
const paramsOf = ({ path }: Sent) => Object.fromEntries(new URLSearchParams(path.split("?")[1]));

const paths = (sent: Sent[]) => sent.map(({ path }) => path);

/** What the address of the page says. */
const address = ({ state }: ReturnType<typeof open>["router"]) =>
  Object.fromEntries(new URLSearchParams(state.location.search));

/** The names in the first column of a table, from top to bottom. */
function names(table: string) {
  const [, body] = within(screen.getByRole("table", { name: table })).getAllByRole("rowgroup");
  return within(body!)
    .queryAllByRole("rowheader")
    .map(({ textContent }) => textContent);
}

/** The cells of the row with this name. */
const cells = (name: string | RegExp) => within(screen.getByRole("row", { name }));

/** Answers a promise only when the test says so. */
function later<T>() {
  let finish: (value: T) => void = () => {};
  const promise = new Promise<T>((resolve) => (finish = resolve));
  return { promise, finish };
}

/** The files the browser was asked to save. */
function saved() {
  const names: string[] = [];
  vi.spyOn(URL, "createObjectURL").mockReturnValue("blob:statistics");
  vi.spyOn(URL, "revokeObjectURL").mockReturnValue();
  vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(function (this: HTMLAnchorElement) {
    names.push(this.download);
  });
  return names;
}

const EXCEL = () => new Response("sheet", { headers: { "Content-Disposition": 'attachment; filename="statistics.xlsx"' } });

type User = ReturnType<typeof open>["user"];

/** Exports what the page shows, and waits until everything on it is loaded again. */
async function exportPage(user: User) {
  const button = within(screen.getByRole("main")).getByRole("button", { name: "Export to Excel" });
  await user.click(button);
  await waitFor(() => expect(button).not.toHaveAttribute("aria-busy"));
}

describe("statistics of everything", () => {
  test("a manager opens the campaigns of an advertiser and the banners of a campaign", async () => {
    const camping = later<Statistics>();
    const sent = answer({
      "GET /session": MANAGER,
      "GET /statistics": (call) => {
        const { by, advertiser, campaign } = paramsOf(call);
        if (by === "advertiser") {
          return statistics([row("1", "Alpine Outfitters"), row("2", "Bike World"), row("3", "Camp Gear")]);
        }
        if (by === "campaign" && advertiser === "1") return statistics([row("7", "Winter jackets")]);
        if (by === "campaign" && advertiser === "2") return refusal(403, "Not your advertiser");
        if (by === "campaign") return camping.promise;
        if (by === "banner" && campaign === "7") return statistics([row("11", "Jackets 300x250")]);
        return refusal(404, "Not part of this test");
      },
    });
    const { user } = open("/statistics");
    expect(await screen.findByRole("heading", { level: 1, name: "Advertisers & campaigns" })).toBeVisible();
    expect(await screen.findByRole("table", { name: "Advertisers" })).toBeVisible();
    expect(within(screen.getByLabelText("Level")).getAllByRole("option").map(({ textContent }) => textContent)).toEqual([
      "Advertisers",
      "Campaigns",
      "Banners",
    ]);
    expect(screen.getByRole("link", { name: "Alpine Outfitters" })).toHaveAttribute(
      "href",
      "/statistics/advertisers/1?period=today",
    );

    const alpine = screen.getByRole("button", { name: "Campaigns of Alpine Outfitters" });
    expect(alpine).toHaveAttribute("aria-expanded", "false");
    await user.click(alpine);
    expect(alpine).toHaveAttribute("aria-expanded", "true");
    expect(await screen.findByRole("link", { name: "Winter jackets" })).toHaveAttribute(
      "href",
      "/statistics/campaigns/7?period=today",
    );
    expect(paths(sent)).toContain(`/statistics?from=${NOW}&to=${NOW}&advertiser=1&by=campaign`);

    await user.click(screen.getByRole("button", { name: "Banners of Winter jackets" }));
    expect(await screen.findByRole("link", { name: "Jackets 300x250" })).toHaveAttribute(
      "href",
      "/statistics/banners/11?period=today",
    );
    expect(paths(sent)).toContain(`/statistics?from=${NOW}&to=${NOW}&advertiser=1&campaign=7&by=banner`);
    // Banners have nothing below them.
    expect(screen.queryByRole("button", { name: /of Jackets 300x250$/ })).not.toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Campaigns of Bike World" }));
    expect(await screen.findByText("Not your advertiser")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Campaigns of Camp Gear" }));
    expect(screen.getByText("Loading")).toBeVisible();
    camping.finish(statistics([]));
    expect(await screen.findByText("No campaigns")).toBeVisible();
    expect(names("Advertisers")).toEqual([
      "Alpine Outfitters",
      "Winter jackets",
      "Jackets 300x250",
      "Bike World",
      "Camp Gear",
    ]);

    await user.click(screen.getByRole("button", { name: "Collapse all" }));
    expect(names("Advertisers")).toEqual(["Alpine Outfitters", "Bike World", "Camp Gear"]);
    expect(screen.queryByText("No campaigns")).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Expand all" }));
    expect(names("Advertisers")).toEqual([
      "Alpine Outfitters",
      "Winter jackets",
      "Jackets 300x250",
      "Bike World",
      "Camp Gear",
    ]);
    // One row can still be closed by itself.
    await user.click(screen.getByRole("button", { name: "Banners of Winter jackets" }));
    expect(names("Advertisers")).toEqual(["Alpine Outfitters", "Winter jackets", "Bike World", "Camp Gear"]);
  });

  test("inactive rows can be hidden, also below others", async () => {
    answer({
      "GET /session": MANAGER,
      "GET /statistics": (call) =>
        paramsOf(call).by === "advertiser"
          ? statistics([row("1", "Alpine Outfitters"), row("2", "Bike World", IDLE)])
          : statistics([row("8", "Summer shirts", IDLE)]),
    });
    const { user } = open("/statistics");
    await screen.findByRole("link", { name: "Bike World" });
    expect(screen.queryByText("(1 hidden)")).not.toBeInTheDocument();
    await user.click(screen.getByRole("checkbox", { name: /^Hide inactive/ }));
    expect(screen.queryByRole("link", { name: "Bike World" })).not.toBeInTheDocument();
    expect(screen.getByText("(1 hidden)")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Campaigns of Alpine Outfitters" }));
    expect(await screen.findByText("No campaigns")).toBeVisible();
    await user.click(screen.getByRole("checkbox", { name: /^Hide inactive/ }));
    expect(screen.getByRole("link", { name: "Summer shirts" })).toBeVisible();
    expect(screen.getByRole("link", { name: "Bike World" })).toBeVisible();
  });

  test("an account that hides inactive rows begins without them", async () => {
    answer({
      "GET /session": { ...MANAGER, preferences: { ...MANAGER.preferences, hide_inactive: true } },
      "GET /statistics": statistics([row("2", "Bike World", IDLE)]),
    });
    const { user } = open("/statistics");
    expect(await screen.findByText("No statistics")).toBeVisible();
    expect(screen.getByRole("checkbox", { name: /^Hide inactive/ })).toBeChecked();
    await user.click(screen.getByRole("checkbox", { name: /^Hide inactive/ }));
    expect(screen.getByRole("link", { name: "Bike World" })).toBeVisible();
  });

  test("numbers are sorted from the highest first, names from A", async () => {
    answer({
      "GET /session": MANAGER,
      "GET /statistics": statistics([
        row("1", "Alpine Outfitters", { impressions: 100, clicks: 9 }),
        row("2", "Bike World", { impressions: 300, clicks: 1 }),
        row("3", "Camp Gear", { impressions: 200, clicks: 5 }),
      ]),
    });
    const { user } = open("/statistics");
    await screen.findByRole("table", { name: "Advertisers" });
    expect(names("Advertisers")).toEqual(["Alpine Outfitters", "Bike World", "Camp Gear"]);
    await user.click(screen.getByRole("button", { name: "Impr." }));
    expect(names("Advertisers")).toEqual(["Bike World", "Camp Gear", "Alpine Outfitters"]);
    expect(screen.getByRole("columnheader", { name: "Impr." })).toHaveAttribute("aria-sort", "descending");
    await user.click(screen.getByRole("button", { name: "Impr." }));
    expect(names("Advertisers")).toEqual(["Alpine Outfitters", "Camp Gear", "Bike World"]);
    await user.click(screen.getByRole("button", { name: "Clicks" }));
    expect(names("Advertisers")).toEqual(["Alpine Outfitters", "Camp Gear", "Bike World"]);
    expect(screen.getByRole("columnheader", { name: "Clicks" })).toHaveAttribute("aria-sort", "descending");
    await user.click(screen.getByRole("button", { name: "Name" }));
    expect(names("Advertisers")).toEqual(["Alpine Outfitters", "Bike World", "Camp Gear"]);
    await user.click(screen.getByRole("button", { name: "Name" }));
    expect(names("Advertisers")).toEqual(["Camp Gear", "Bike World", "Alpine Outfitters"]);
  });

  test("many rows are shown page by page", async () => {
    const rows = Array.from({ length: 30 }, (_, index) => row(String(index + 1), `Advertiser ${index + 1}`));
    answer({ "GET /session": MANAGER, "GET /statistics": statistics(rows) });
    const { user } = open("/statistics");
    await screen.findByRole("table", { name: "Advertisers" });
    expect(names("Advertisers")).toHaveLength(25);
    const pages = within(screen.getByRole("navigation", { name: "Pages" }));
    expect(pages.getByText("1 / 2")).toBeVisible();
    await user.click(pages.getByRole("button", { name: "Next" }));
    expect(names("Advertisers")).toEqual(["Advertiser 26", "Advertiser 27", "Advertiser 28", "Advertiser 29", "Advertiser 30"]);
    await user.selectOptions(screen.getByRole("combobox", { name: "Items per page" }), "10");
    expect(names("Advertisers")).toHaveLength(10);
    expect(pages.getByText("1 / 3")).toBeVisible();
  });

  test("a period that is over is compared with as many days before it", async () => {
    const sent = answer({
      "GET /session": MANAGER,
      "GET /statistics": (call) => {
        const { to } = paramsOf(call);
        const all = statistics([row("1", "Alpine Outfitters")], {
          columns: ["impressions", "clicks", "ctr", "conversions", "revenue", "ecpm"],
          total: { ...NOTHING, impressions: 1000, clicks: 20, ctr: 0.02, conversions: 4, revenue: 12.5 },
        });
        if (to === "2026-11-30") return { ...all, total: { ...NOTHING, impressions: 800, clicks: 25, ctr: 0.025 } };
        if (to === "2026-12-17") return { ...all, total: { ...NOTHING, impressions: 2000, clicks: 20, ctr: 0.02 } };
        return all;
      },
    });
    const { router } = open("/statistics?period=specific&from=2026-12-01&to=2026-12-19");
    const tiles = await screen.findAllByRole("definition");
    expect(screen.getAllByRole("term").map(({ textContent }) => textContent)).toEqual([
      "Impressions",
      "Clicks",
      "Click-through ratio",
      "Conversions",
      "Revenue",
    ]);
    expect(tiles[0]).toHaveTextContent("1,000");
    expect(await screen.findByText("+25.0%")).toBeVisible();
    expect(tiles[0]).toHaveTextContent("+25.0% vs previous 19 days");
    expect(tiles[1]).toHaveTextContent("20−20.0% vs previous 19 days");
    expect(tiles[2]).toHaveTextContent("2.00%−0.50 pt vs previous 19 days");
    // Nothing before is no measure.
    expect(tiles[3]).toHaveTextContent(/^4$/);
    expect(tiles[4]).toHaveTextContent(/^12\.50$/);
    expect(paths(sent)).toContain("/statistics?from=2026-11-12&to=2026-11-30&by=month");

    await router.navigate("/statistics?period=specific&from=2026-12-18&to=2026-12-18");
    expect(await screen.findByText("−50.0%")).toBeVisible();
    expect(screen.getAllByText(/vs the day before/)).toHaveLength(3);
    expect(paths(sent)).toContain("/statistics?from=2026-12-17&to=2026-12-17&by=month");
  });

  test("statistics without the main measures have no summary", async () => {
    answer({
      "GET /session": MANAGER,
      "GET /statistics": statistics([row("1", "Alpine Outfitters", { requests: 40 })], { columns: ["requests"] }),
    });
    open("/statistics");
    expect(await screen.findByRole("table", { name: "Advertisers" })).toBeVisible();
    expect(cells(/Alpine Outfitters/).getByRole("cell")).toHaveTextContent("40");
    expect(screen.queryByRole("term")).not.toBeInTheDocument();
  });

  test("the number of conversions leads to them", async () => {
    answer({
      "GET /session": MANAGER,
      "GET /statistics": statistics(
        [
          row("1", "Alpine Outfitters", { conversions: 3, pending_conversions: 2 }),
          row("2", "Bike World", { conversions: 0, pending_conversions: 0 }),
        ],
        {
          columns: ["impressions", "conversions", "pending_conversions"],
          total: { ...NOTHING, impressions: 200, conversions: 3, pending_conversions: 2 },
        },
      ),
    });
    open("/statistics?period=specific&from=2026-12-01&to=2026-12-19");
    await screen.findByRole("link", { name: "Alpine Outfitters" });
    const alpine = cells(/Alpine Outfitters/);
    expect(alpine.getByRole("link", { name: "3" })).toHaveAttribute(
      "href",
      "/statistics/conversions?period=specific&from=2026-12-01&to=2026-12-19&advertiser=1&status=approved",
    );
    expect(alpine.getByRole("link", { name: "2" })).toHaveAttribute(
      "href",
      "/statistics/conversions?period=specific&from=2026-12-01&to=2026-12-19&advertiser=1&status=pending",
    );
    expect(alpine.queryByRole("link", { name: "100" })).not.toBeInTheDocument();
    // Nothing leads to no conversions, and the sum leads nowhere.
    expect(cells(/Bike World/).getAllByRole("link")).toHaveLength(1);
    expect(cells(/^Total/).queryAllByRole("link")).toHaveLength(0);
  });

  test("the level to begin with can be chosen, and is exported", async () => {
    const names = saved();
    const sent = answer({
      "GET /session": MANAGER,
      "GET /statistics": (call) =>
        paramsOf(call).by === "banner" ? statistics([row("11", "Jackets 300x250")]) : statistics([row("1", "Alpine Outfitters")]),
      "GET /statistics/export": EXCEL,
    });
    const { user, router } = open("/statistics?level=zone");
    // A level of another page is no level here.
    expect(await screen.findByRole("table", { name: "Advertisers" })).toBeVisible();
    await user.selectOptions(screen.getByLabelText("Level"), "Banners");
    expect(await screen.findByRole("table", { name: "Banners" })).toBeVisible();
    expect(address(router)).toEqual({ level: "banner" });
    // Banners have nothing to open.
    expect(screen.queryByRole("button", { name: "Expand all" })).not.toBeInTheDocument();
    await exportPage(user);
    expect(names).toEqual(["statistics.xlsx"]);
    expect(paths(sent).filter((path) => path.startsWith("/statistics/export"))).toEqual([
      `/statistics/export?from=${NOW}&to=${NOW}&by=banner`,
    ]);
  });

  test("the administrator sees the managers, without links to conversions", async () => {
    answer({
      "GET /session": ADMIN,
      "GET /session/accounts": [],
      "GET /statistics": statistics([row("2", "Northern Media", { conversions: 5 })], {
        columns: ["impressions", "conversions"],
      }),
    });
    open("/statistics");
    expect(await screen.findByRole("heading", { level: 1, name: "Managers" })).toBeVisible();
    expect(await screen.findByRole("link", { name: "Northern Media" })).toHaveAttribute(
      "href",
      "/statistics/managers/2?period=today",
    );
    expect(cells(/Northern Media/).getAllByRole("link")).toHaveLength(1);
    expect(screen.queryByLabelText("Level")).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Expand all" })).not.toBeInTheDocument();
  });

  test("an advertiser begins with campaigns", async () => {
    const sent = answer({ "GET /session": ADVERTISER, "GET /statistics": statistics([row("7", "Winter jackets")]) });
    open("/statistics");
    expect(await screen.findByRole("heading", { level: 1, name: "Campaigns" })).toBeVisible();
    expect(await screen.findByRole("button", { name: "Banners of Winter jackets" })).toBeVisible();
    expect(within(screen.getByLabelText("Level")).getAllByRole("option").map(({ textContent }) => textContent)).toEqual([
      "Campaigns",
      "Banners",
    ]);
    expect(paths(sent)).toContain(`/statistics?from=${NOW}&to=${NOW}&by=campaign`);
  });

  test("a website begins with zones, which have their ids", async () => {
    const sent = answer({
      "GET /session": { ...WEBSITE, preferences: { ...WEBSITE.preferences, show_entity_id: true } },
      "GET /statistics": statistics([row("5", "Top banner"), row("0", "Direct selection")]),
    });
    open("/statistics");
    expect(await screen.findByRole("heading", { level: 1, name: "Zones" })).toBeVisible();
    await screen.findByRole("table", { name: "Zones" });
    expect(names("Zones")).toEqual(["Direct selection", "Top bannerID 5"]);
    expect(screen.queryByRole("link", { name: "Direct selection" })).not.toBeInTheDocument();
    expect(screen.queryByLabelText("Level")).not.toBeInTheDocument();
    expect(paths(sent)).toContain(`/statistics?from=${NOW}&to=${NOW}&by=zone`);
  });

  test("the inventory of a manager are websites and zones", async () => {
    answer({
      "GET /session": MANAGER,
      "GET /statistics": statistics([row("1", "Daily News"), row("-1", "Deleted websites", { conversions: 2 })], {
        columns: ["impressions", "conversions"],
      }),
    });
    open("/statistics/inventory");
    expect(await screen.findByRole("heading", { level: 1, name: "Websites & zones" })).toBeVisible();
    expect(await screen.findByRole("button", { name: "Zones of Daily News" })).toBeVisible();
    // What is gone cannot be opened, and its conversions cannot be listed.
    expect(screen.getByText("Deleted websites")).toBeVisible();
    expect(screen.queryByRole("button", { name: "Zones of Deleted websites" })).not.toBeInTheDocument();
    expect(cells(/Deleted websites/).queryAllByRole("link")).toHaveLength(0);
    expect(within(screen.getByLabelText("Level")).getAllByRole("option").map(({ textContent }) => textContent)).toEqual([
      "Websites",
      "Zones",
    ]);
  });

  test("an advertiser sees where their campaigns were shown, and a website what it showed", async () => {
    answer({ "GET /session": ADVERTISER, "GET /statistics": statistics([row("1", "Daily News")]) });
    const { unmount } = open("/statistics/inventory");
    expect(await screen.findByRole("heading", { level: 1, name: "Website distribution" })).toBeVisible();
    expect(await screen.findByRole("table", { name: "Websites" })).toBeVisible();
    unmount();
    answer({ "GET /session": WEBSITE, "GET /statistics": statistics([row("7", "Winter jackets")]) });
    open("/statistics/distribution");
    expect(await screen.findByRole("heading", { level: 1, name: "Campaign distribution" })).toBeVisible();
    expect(await screen.findByRole("table", { name: "Campaigns" })).toBeVisible();
  });
});

describe("history", () => {
  const DAYS = ["2026-12-17", "2026-12-18", "2026-12-19"].map((day, index) =>
    row(day, day, { impressions: 100 * (index + 1), clicks: 3 - index, conversions: index }),
  );
  /** Rows of every breakdown of the period that was asked for, as the server sends them. */
  const history = (call: Sent) => {
    const { by, from = "2026-12-01", to = "2026-12-19" } = paramsOf(call);
    const units: Record<string, StatisticsRow[]> = {
      day: DAYS,
      week: [row("2026-11-30", "Week 49"), row("2026-12-07", "Week 50"), row("2026-12-14", "Week 51")],
      month: [...(from < "2026-12-01" ? [row("2026-11", "Nov 2026")] : []), row("2026-12", "Dec 2026")],
      hour: [row("0", "00:00", { conversions: 1 }), row("9", "09:00")],
      weekday: [row("1", "Monday", { conversions: 1 }), row("2", "Tuesday")],
    };
    return statistics(units[by!] ?? [], { from, to, columns: ["impressions", "clicks", "ctr", "conversions"] });
  };

  test("is told by day, the latest first, and a day leads to its hours", async () => {
    const sent = answer({ "GET /session": MANAGER, "GET /statistics": history });
    const { user, router } = open("/statistics/history?period=specific&from=2026-12-01&to=2026-12-19");
    expect(await screen.findByRole("heading", { level: 1, name: "Global history" })).toBeVisible();
    await screen.findByRole("table", { name: "History" });
    expect(paths(sent)).toContain("/statistics?from=2026-12-01&to=2026-12-19&by=day");
    expect(names("History")).toEqual(["2026-12-19", "2026-12-18", "2026-12-17"]);
    expect(screen.getByRole("columnheader", { name: "Date" })).toHaveAttribute("aria-sort", "descending");
    expect(screen.getByRole("heading", { level: 2, name: "Impressions by day" })).toBeVisible();
    expect(await screen.findByRole("img", { name: "Impressions: average 333, highest 300 (2026-12-19)" })).toBeVisible();
    expect(cells(/^2026-12-18/).getByRole("link", { name: "1" })).toHaveAttribute(
      "href",
      "/statistics/conversions?period=specific&from=2026-12-18&to=2026-12-18&status=approved",
    );
    // The sums, and what a day has on average.
    expect(cells(/^Total/).getAllByRole("cell").map(({ textContent }) => textContent)).toEqual(["1,000", "20", "2.00%", "0"]);
    expect(cells(/^Average/).getAllByRole("cell").map(({ textContent }) => textContent)).toEqual(["333", "7", "2.00%", "0"]);

    await user.click(within(screen.getByRole("table", { name: "History" })).getByRole("button", { name: "Impr." }));
    expect(names("History")).toEqual(["2026-12-17", "2026-12-18", "2026-12-19"]);

    await user.click(screen.getByRole("link", { name: "2026-12-19" }));
    expect(await screen.findByRole("columnheader", { name: "Hour" })).toBeVisible();
    expect(address(router)).toEqual({ by: "hour", period: "specific", from: "2026-12-19", to: "2026-12-19" });
    expect(paths(sent)).toContain("/statistics?from=2026-12-19&to=2026-12-19&by=hour");
    expect(screen.getByLabelText("Breakdown")).toHaveDisplayValue("By hour of the day");
  });

  test("weeks and months lead to the days of the period that they have", async () => {
    const sent = answer({ "GET /session": MANAGER, "GET /statistics": history });
    const { user, router } = open("/statistics/history?by=week&period=specific&from=2026-12-01&to=2026-12-19");
    await screen.findByRole("table", { name: "History" });
    expect(names("History")).toEqual(["Week 51", "Week 50", "Week 49"]);
    const link = (name: string) => screen.getByRole("link", { name }).getAttribute("href");
    expect(link("Week 49")).toBe("/statistics/history?by=day&period=specific&from=2026-12-01&to=2026-12-06");
    expect(link("Week 50")).toBe("/statistics/history?by=day&period=specific&from=2026-12-07&to=2026-12-13");
    expect(link("Week 51")).toBe("/statistics/history?by=day&period=specific&from=2026-12-14&to=2026-12-19");
    expect(screen.getByRole("heading", { level: 2, name: "Impressions by week" })).toBeVisible();

    await user.selectOptions(screen.getByLabelText("Breakdown"), "By month");
    await screen.findByRole("link", { name: "Dec 2026" });
    expect(address(router)).toEqual({ by: "month", period: "specific", from: "2026-12-01", to: "2026-12-19" });
    expect(paths(sent)).toContain("/statistics?from=2026-12-01&to=2026-12-19&by=month");
    expect(screen.getByRole("heading", { level: 2, name: "Impressions by month" })).toBeVisible();
    expect(link("Dec 2026")).toBe("/statistics/history?by=day&period=specific&from=2026-12-01&to=2026-12-19");

    await router.navigate("/statistics/history?by=month&period=specific&from=2026-11-15&to=2026-12-10");
    await screen.findByRole("link", { name: "Nov 2026" });
    expect(link("Nov 2026")).toBe("/statistics/history?by=day&period=specific&from=2026-11-15&to=2026-11-30");
    expect(link("Dec 2026")).toBe("/statistics/history?by=day&period=specific&from=2026-12-01&to=2026-12-10");
  });

  test("hours and days of the week keep their own order", async () => {
    answer({ "GET /session": MANAGER, "GET /statistics": history });
    const { user } = open("/statistics/history?by=hour&period=specific&from=2026-12-01&to=2026-12-19");
    await screen.findByRole("table", { name: "History" });
    expect(names("History")).toEqual(["00:00", "09:00"]);
    expect(screen.getByRole("columnheader", { name: "Hour" })).toHaveAttribute("aria-sort", "ascending");
    expect(screen.queryByRole("link", { name: "00:00" })).not.toBeInTheDocument();
    // The conversions of an hour are those of all days of the period.
    expect(cells(/^00:00/).getByRole("link", { name: "1" })).toHaveAttribute(
      "href",
      "/statistics/conversions?period=specific&from=2026-12-01&to=2026-12-19&hour=0&status=approved",
    );
    expect(screen.getByRole("heading", { level: 2, name: "Impressions by hour of the day" })).toBeVisible();

    await user.selectOptions(screen.getByLabelText("Breakdown"), "By day of the week");
    await screen.findByRole("columnheader", { name: "Day" });
    expect(names("History")).toEqual(["Monday", "Tuesday"]);
    expect(screen.queryByRole("link", { name: "Monday" })).not.toBeInTheDocument();
    expect(cells(/^Monday/).queryAllByRole("link")).toHaveLength(0);
  });

  test("an unknown breakdown is by day, and an advertiser has no global history", async () => {
    const sent = answer({ "GET /session": ADVERTISER, "GET /statistics": history });
    open("/statistics/history?by=year");
    expect(await screen.findByRole("heading", { level: 1, name: "History" })).toBeVisible();
    await screen.findByRole("table", { name: "History" });
    expect(screen.getByLabelText("Breakdown")).toHaveDisplayValue("By day");
    expect(paths(sent)).toContain(`/statistics?${THIS_MONTH}&by=day`);
  });

  test("the chart shows one measure, which is chosen above it", async () => {
    answer({
      "GET /session": MANAGER,
      "GET /statistics": statistics(DAYS, {
        columns: ["impressions", "ctr", "revenue"],
        total: { ...NOTHING, impressions: 600, ctr: 0.0125, revenue: 37.05 },
      }),
    });
    const { user, router } = open("/statistics/history");
    await screen.findByRole("table", { name: "History" });
    const shown = within(screen.getByRole("group", { name: "Shown in the chart" }));
    expect(shown.getByRole("button", { name: "Impr." })).toHaveAttribute("aria-pressed", "true");
    await user.click(shown.getByRole("button", { name: "CTR" }));
    expect(await screen.findByRole("heading", { level: 2, name: "Click-through ratio by day" })).toBeVisible();
    expect(address(router)).toMatchObject({ show: "ctr" });
    expect(await screen.findByRole("img", { name: "Click-through ratio: average 1.25%, highest 2.00% (2026-12-17)" })).toBeVisible();
    await user.click(shown.getByRole("button", { name: "Rev." }));
    expect(await screen.findByRole("img", { name: "Revenue: average 12.35, highest 0.00 (-)" })).toBeVisible();
  });

  test("the chart of many measures has a list of them", async () => {
    const columns: StatisticsColumn[] = ["requests", "impressions", "clicks", "ctr", "conversions", "revenue", "ecpm", "ecpc"];
    answer({ "GET /session": MANAGER, "GET /statistics": statistics(DAYS, { columns }) });
    const { user, router } = open("/statistics/history?show=basket_value");
    await screen.findByRole("table", { name: "History" });
    // A measure that is not there gives way to the first one.
    expect(screen.getByRole("heading", { level: 2, name: "Requests by day" })).toBeVisible();
    const shown = screen.getByRole("combobox", { name: "Shown in the chart" });
    expect(within(shown).getAllByRole("option")).toHaveLength(8);
    await user.selectOptions(shown, "Effective cost per mille");
    expect(await screen.findByRole("heading", { level: 2, name: "Effective cost per mille by day" })).toBeVisible();
    expect(address(router)).toEqual({ show: "ecpm" });
  });

  test("history without measures is of impressions", async () => {
    answer({ "GET /session": MANAGER, "GET /statistics": statistics(DAYS, { columns: [] }) });
    open("/statistics/history");
    expect(await screen.findByRole("heading", { level: 2, name: "Impressions by day" })).toBeVisible();
    expect(screen.queryByRole("term")).not.toBeInTheDocument();
    expect(screen.getAllByRole("columnheader").map(({ textContent }) => textContent)).toEqual(["Date"]);
  });

  test("the axis of the chart is short, and ratios are percentages", async () => {
    // jsdom lays nothing out. The chart gets the room it would have on a page.
    vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockImplementation(function (this: HTMLElement) {
      return this.classList.contains("recharts-responsive-container") ? 600 : 0;
    });
    const many = DAYS.map((day, index) => ({ ...day, impressions: 1_500_000 * (index + 1), ctr: 0.02 * (index + 1) }));
    answer({ "GET /session": MANAGER, "GET /statistics": statistics(many, { columns: ["impressions", "ctr"] }) });
    const { user } = open("/statistics/history");
    expect(await screen.findAllByText(/^\d(\.\d)?M$/)).not.toHaveLength(0);
    await user.click(within(screen.getByRole("group", { name: "Shown in the chart" })).getByRole("button", { name: "CTR" }));
    expect(await screen.findAllByText(/^\d\.\d%$/)).not.toHaveLength(0);
  });

  test("long histories are shown page by page, which the address keeps", async () => {
    const days = Array.from({ length: 20 }, (_, index) => {
      const day = `2026-12-${String(index + 1).padStart(2, "0")}`;
      return row(day, day);
    });
    answer({ "GET /session": MANAGER, "GET /statistics": statistics(days, { columns: ["impressions", "clicks"] }) });
    const { user, router } = open("/statistics/history?page=9");
    await screen.findByRole("table", { name: "History" });
    // There are not as many pages any more.
    const pages = within(screen.getByRole("navigation", { name: "Pages" }));
    expect(pages.getByText("2 / 2")).toBeVisible();
    expect(names("History")).toEqual(["2026-12-05", "2026-12-04", "2026-12-03", "2026-12-02", "2026-12-01"]);
    await user.click(pages.getByRole("button", { name: "Previous" }));
    expect(address(router)).toEqual({ per_page: "15" });
    expect(names("History")).toHaveLength(15);
    await user.click(pages.getByRole("button", { name: "Next" }));
    expect(address(router)).toEqual({ page: "2", per_page: "15" });
    // Another measure in the chart keeps the page.
    await user.click(within(screen.getByRole("group", { name: "Shown in the chart" })).getByRole("button", { name: "Clicks" }));
    expect(address(router)).toEqual({ page: "2", per_page: "15", show: "clicks" });
    await user.selectOptions(screen.getByRole("combobox", { name: "Items per page" }), "30");
    expect(address(router)).toEqual({ per_page: "30", show: "clicks" });
    expect(names("History")).toHaveLength(20);
  });
});

describe("statistics of one object", () => {
  /** Statistics of campaign 7 and what is below it or where it was shown. */
  const campaign = (call: Sent) => {
    const { by, website } = paramsOf(call);
    const path = [ALPINE, JACKETS];
    if (by === "banner") return statistics([row("11", "Jackets 300x250")], { path });
    if (by === "website") return statistics([row("1", "Daily News")], { path });
    if (by === "zone" && website === "1") return statistics([row("3", "Top banner")], { path: [...path, NEWS] });
    return statistics([row("2026-12-19", "2026-12-19")], { path });
  };

  test("a campaign has its history, its banners and the websites it was shown on", async () => {
    saved();
    const sent = answer({ "GET /session": MANAGER, "GET /statistics": campaign, "GET /statistics/export": EXCEL });
    const { user } = open("/statistics/campaigns/7");
    expect(await screen.findByRole("heading", { level: 1, name: "Winter jackets" })).toBeVisible();
    const tabs = within(screen.getByRole("navigation", { name: "Winter jackets" }));
    expect(tabs.getAllByRole("link").map((link) => [link.textContent, link.getAttribute("href")])).toEqual([
      ["History", "/statistics/campaigns/7?period=this_month"],
      ["Banners", "/statistics/campaigns/7/breakdown?period=this_month"],
      ["Website distribution", "/statistics/campaigns/7/distribution?period=this_month"],
    ]);
    const main = within(screen.getByRole("main"));
    expect(main.getByRole("link", { name: "Properties" })).toHaveAttribute("href", "/campaigns/7");
    await screen.findByRole("table", { name: "History" });
    await exportPage(user);

    await user.click(tabs.getByRole("link", { name: "Banners" }));
    expect(await screen.findByRole("link", { name: "Jackets 300x250" })).toHaveAttribute(
      "href",
      "/statistics/banners/11?period=this_month",
    );
    await exportPage(user);

    await user.click(within(screen.getByRole("navigation", { name: "Winter jackets" })).getByRole("link", { name: "Website distribution" }));
    expect(await screen.findByRole("link", { name: "Daily News" })).toHaveAttribute(
      "href",
      "/statistics/websites/1?period=this_month&campaign=7",
    );
    await user.click(screen.getByRole("button", { name: "Zones of Daily News" }));
    // Deeper down, everything is still about the campaign.
    expect(await screen.findByRole("link", { name: "Top banner" })).toHaveAttribute(
      "href",
      "/statistics/zones/3?period=this_month&campaign=7",
    );
    expect(paths(sent)).toContain(`/statistics?campaign=7&${THIS_MONTH}&website=1&by=zone`);
    await exportPage(user);
    expect(paths(sent).filter((path) => path.startsWith("/statistics/export"))).toEqual([
      `/statistics/export?campaign=7&${THIS_MONTH}&by=day`,
      `/statistics/export?campaign=7&${THIS_MONTH}&by=banner`,
      `/statistics/export?campaign=7&${THIS_MONTH}&by=website`,
    ]);
  });

  test("a website together with a campaign is all about the two", async () => {
    const sent = answer({
      "GET /session": MANAGER,
      "GET /statistics": statistics([row("2026-12-19", "2026-12-19", { conversions: 2 })], {
        path: [ALPINE, JACKETS, NEWS],
        columns: ["impressions", "conversions"],
      }),
    });
    open("/statistics/websites/1?period=yesterday&campaign=7&zone=4");
    expect(await screen.findByRole("heading", { level: 1, name: "Daily News" })).toBeVisible();
    const crumbs = within(screen.getByRole("navigation", { name: "Breadcrumbs" }));
    expect(crumbs.getByRole("link", { name: "Winter jackets" })).toHaveAttribute(
      "href",
      "/statistics/campaigns/7?period=yesterday",
    );
    expect(crumbs.queryByRole("link", { name: "Alpine Outfitters" })).not.toBeInTheDocument();
    const tabs = within(screen.getByRole("navigation", { name: "Daily News" }));
    expect(tabs.getAllByRole("link").map(({ textContent }) => textContent)).toEqual(["History", "Zones"]);
    expect(tabs.getByRole("link", { name: "Zones" })).toHaveAttribute(
      "href",
      "/statistics/websites/1/breakdown?period=yesterday&campaign=7",
    );
    await screen.findByRole("table", { name: "History" });
    expect(screen.getByRole("link", { name: "2026-12-19" })).toHaveAttribute(
      "href",
      "/statistics/websites/1?by=hour&period=specific&from=2026-12-19&to=2026-12-19&campaign=7",
    );
    expect(cells(/^2026-12-19/).getByRole("link", { name: "2" })).toHaveAttribute(
      "href",
      "/statistics/conversions?period=specific&website=1&campaign=7&from=2026-12-19&to=2026-12-19&status=approved",
    );
    const yesterday = periodOf("yesterday", NOW, MANAGER.preferences.week_start_day).from;
    for (const path of paths(sent).filter((path) => path.startsWith("/statistics?"))) {
      expect(path).toMatch(/^\/statistics\?website=1&campaign=7&/);
    }
    expect(paths(sent)).toContain(`/statistics?website=1&campaign=7&from=${yesterday}&to=${yesterday}&by=day`);
  });

  test("an advertiser has the properties of their campaigns, which show their banners", async () => {
    answer({
      "GET /session": ADVERTISER,
      "GET /statistics": (call) =>
        paramsOf(call).campaign ? campaign(call) : statistics([row("2026-12-19", "2026-12-19")], { path: [ALPINE] }),
    });
    const { router } = open("/statistics/campaigns/7");
    expect(await screen.findByRole("heading", { level: 1, name: "Winter jackets" })).toBeVisible();
    expect(within(screen.getByRole("main")).getByRole("link", { name: "Properties" })).toHaveAttribute(
      "href",
      "/campaigns/7/banners",
    );
    await screen.findByRole("table", { name: "History" });
    await router.navigate("/statistics/advertisers/1");
    expect(await screen.findByRole("heading", { level: 1, name: "Alpine Outfitters" })).toBeVisible();
    await waitFor(() => expect(within(screen.getByRole("navigation", { name: "Alpine Outfitters" })).getAllByRole("link")).toHaveLength(3));
    expect(within(screen.getByRole("main")).queryByRole("link", { name: "Properties" })).not.toBeInTheDocument();
    await screen.findByRole("table", { name: "History" });
  });

  test("a website account has the properties of its zones only", async () => {
    const zone: Crumb = { kind: "zone", id: 3, name: "Top banner" };
    answer({
      "GET /session": WEBSITE,
      "GET /statistics": (call) =>
        statistics([row("2026-12-19", "2026-12-19")], { path: paramsOf(call).zone ? [NEWS, zone] : [NEWS] }),
    });
    const { router } = open("/statistics/zones/3");
    expect(await screen.findByRole("heading", { level: 1, name: "Top banner" })).toBeVisible();
    expect(within(screen.getByRole("main")).getByRole("link", { name: "Properties" })).toHaveAttribute("href", "/zones/3");
    const tabs = within(screen.getByRole("navigation", { name: "Top banner" }));
    expect(tabs.getAllByRole("link").map(({ textContent }) => textContent)).toEqual(["History", "Campaign distribution"]);
    await screen.findByRole("table", { name: "History" });
    await router.navigate("/statistics/websites/1");
    expect(await screen.findByRole("heading", { level: 1, name: "Daily News" })).toBeVisible();
    await screen.findByRole("table", { name: "History" });
    expect(within(screen.getByRole("main")).queryByRole("link", { name: "Properties" })).not.toBeInTheDocument();
  });

  test("a banner has nothing below it, and is named by its kind without a name", async () => {
    const sent = answer({ "GET /session": MANAGER, "GET /statistics": statistics([row("2026-12-19", "2026-12-19")]) });
    open("/statistics/banners/11/breakdown");
    expect(await screen.findByRole("heading", { level: 1, name: "Banner" })).toBeVisible();
    const tabs = within(screen.getByRole("navigation", { name: "Banner" }));
    expect(tabs.getAllByRole("link").map(({ textContent }) => textContent)).toEqual(["History", "Website distribution"]);
    expect(await screen.findByRole("table", { name: "History" })).toBeVisible();
    expect(screen.getByLabelText("Breakdown")).toHaveDisplayValue("By day");
    expect(paths(sent).filter((path) => path.startsWith("/statistics"))).toEqual([`/statistics?banner=11&${THIS_MONTH}&by=day`]);
  });

  test("an unknown kind of object leads to all statistics", async () => {
    answer({ "GET /session": MANAGER, "GET /statistics": statistics([row("1", "Alpine Outfitters")]) });
    const { router } = open("/statistics/things/1");
    expect(await screen.findByRole("heading", { level: 1, name: "Advertisers & campaigns" })).toBeVisible();
    expect(router.state.location.pathname).toBe("/statistics");
    await screen.findByRole("table", { name: "Advertisers" });
  });

  test("an object without access says so", async () => {
    answer({ "GET /session": MANAGER, "GET /statistics": refusal(403, "Not your campaign") });
    open("/statistics/campaigns/9");
    expect(await screen.findByRole("heading", { level: 1, name: "No access" })).toBeVisible();
    expect(screen.getByText("Not your campaign")).toBeVisible();
  });

  test("the title stays while another period loads, but not for another object", async () => {
    const everything = later<Statistics>();
    const other = later<Statistics>();
    answer({
      "GET /session": MANAGER,
      "GET /statistics": (call) => {
        const { campaign: id, from } = paramsOf(call);
        if (id === "8") return other.promise;
        return from ? campaign(call) : everything.promise;
      },
    });
    const { user, router } = open("/statistics/campaigns/7");
    expect(await screen.findByRole("heading", { level: 1, name: "Winter jackets" })).toBeVisible();
    await screen.findByRole("table", { name: "History" });
    await user.click(within(screen.getByRole("group", { name: "Period" })).getByRole("button", { name: "Custom" }));
    await user.click(await screen.findByRole("button", { name: "All statistics" }));
    await waitFor(() => expect(address(router)).toEqual({ period: "all" }));
    expect(screen.getByText("Loading")).toBeInTheDocument();
    expect(screen.getByRole("heading", { level: 1, name: "Winter jackets" })).toBeVisible();
    everything.finish(statistics([row("2026-12-19", "2026-12-19")], { path: [ALPINE, JACKETS] }));
    await screen.findByRole("table", { name: "History" });

    await router.navigate("/statistics/campaigns/8?period=all");
    await waitFor(() => expect(screen.queryByRole("heading", { level: 1, name: "Winter jackets" })).not.toBeInTheDocument());
    expect(screen.getByText("Loading")).toBeInTheDocument();
    other.finish(statistics([row("2026-12-19", "2026-12-19")], { path: [ALPINE, { ...JACKETS, id: 8, name: "Summer shirts" }] }));
    expect(await screen.findByRole("heading", { level: 1, name: "Summer shirts" })).toBeVisible();
    await screen.findByRole("table", { name: "History" });
  });
});
