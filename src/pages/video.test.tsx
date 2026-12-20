import { screen, waitFor, within } from "@testing-library/react";
import { describe, expect, test } from "vitest";

import type { Current } from "@/api/types/Current";
import type { VideoRow } from "@/api/types/VideoRow";
import type { VideoStatistics } from "@/api/types/VideoStatistics";
import { answer, MANAGER, open } from "@/test/app";

const figures = (rows: VideoRow[], total: Record<string, number>, more: Partial<VideoStatistics> = {}): VideoStatistics => ({
  from: "2026-12-01",
  to: "2026-12-19",
  path: [],
  rows,
  total,
  ...more,
});

/** The statistics that were asked for. */
const asked = (sent: ReturnType<typeof answer>) => sent.map(({ path }) => path).filter((path) => path.startsWith("/statistics"));

/** The texts of the cells of a row, from its name on. */
const cells = (row: HTMLElement) => [within(row).getByRole("rowheader"), ...within(row).getAllByRole("cell")].map(({ textContent }) => textContent);

describe("video statistics", () => {
  test("are shown per day, with how many of the started videos were completed", async () => {
    const sent = answer({
      "GET /session": MANAGER,
      "GET /statistics/video": figures(
        [
          { key: "2026-12-18", name: "18 Dec 2026", impressions: 1000, events: { start: 800, firstquartile: 600, complete: 200 } },
          { key: "2026-12-19", name: "19 Dec 2026", impressions: 10, events: {} },
        ],
        { start: 800, firstquartile: 600 },
      ),
    });
    open("/statistics/video?period=all&by=nonsense");
    const table = within(await screen.findByRole("table", { name: "Video" }));
    expect(asked(sent)).toEqual(["/statistics/video?by=day"]);
    expect(screen.getByRole("combobox", { name: "Breakdown" })).toHaveDisplayValue("By day");
    expect(cells(table.getByRole("row", { name: /18 Dec 2026/ }))).toEqual([
      "18 Dec 2026",
      "1,000",
      "800",
      "600",
      "0",
      "0",
      "200",
      "0",
      "0",
      "0",
      "0",
      "0",
      "0",
      "0",
      "0",
      "25.00%",
    ]);
    expect(table.getByRole("row", { name: /19 Dec 2026/ })).toHaveTextContent(/0\.00%$/);
    expect(table.queryByRole("link")).not.toBeInTheDocument();
    const total = table.getByRole("row", { name: /Total/ });
    expect(cells(total).slice(0, 4)).toEqual(["Total", "1,010", "800", "600"]);
    expect(total).toHaveTextContent(/0\.00%$/);
  });

  test("by campaign lead into each campaign, by day", async () => {
    const sent = answer({
      "GET /session": MANAGER,
      "GET /statistics/video": ({ path }) =>
        path.includes("campaign=7")
          ? figures([], {}, { path: [{ kind: "campaign", id: 7, name: "Winter jackets" }] })
          : figures(
              [
                { key: "7", name: "Winter jackets", impressions: 5, events: { start: 4, complete: 4 } },
                { key: "0", name: "Deleted campaigns", impressions: 1, events: {} },
              ],
              { start: 4, complete: 4 },
            ),
    });
    const { user, router } = open("/statistics/video?period=all&by=campaign");
    await screen.findByRole("table", { name: "Video" });
    const main = within(screen.getByRole("main"));
    const winter = main.getByRole("link", { name: "Winter jackets" });
    expect(main.queryByRole("link", { name: "Deleted campaigns" })).not.toBeInTheDocument();
    expect(main.getByRole("row", { name: /Total/ })).toHaveTextContent(/100\.00%$/);
    await user.click(winter);
    expect(await screen.findByText("No statistics")).toBeVisible();
    expect(router.state.location.search).toBe("?period=all&by=day&campaign=7");
    expect(within(screen.getByRole("navigation", { name: "Breadcrumbs" })).getByText("Winter jackets")).toBeVisible();
    await user.selectOptions(screen.getByRole("combobox", { name: "Breakdown" }), "By hour of the day");
    await waitFor(() => expect(sent.at(-1)?.path).toBe("/statistics/video?campaign=7&by=hour"));
    await screen.findByText("No statistics");
    expect(asked(sent)).toEqual([
      "/statistics/video?by=campaign",
      "/statistics/video?campaign=7&by=day",
      "/statistics/video?campaign=7&by=hour",
    ]);
  });

  test("of a website are not broken down by website", async () => {
    const website: Current = {
      ...MANAGER,
      account: { id: 8, kind: "website", name: "Daily News", entity_id: 5, has_other_accounts: false },
      permissions: [],
    };
    answer({ "GET /session": website, "GET /statistics/video": figures([], {}) });
    open("/statistics/video?period=all");
    expect(await screen.findByText("No statistics")).toBeVisible();
    const breakdown = screen.getByRole("combobox", { name: "Breakdown" });
    expect(within(breakdown).getAllByRole("option").map(({ textContent }) => textContent)).toEqual([
      "By day",
      "By hour of the day",
      "By week",
      "By month",
      "By campaign",
      "By banner",
      "By zone",
    ]);
  });
});
