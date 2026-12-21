import { screen, waitFor, within } from "@testing-library/react";
import { describe, expect, test } from "vitest";

import type { Figures } from "@/api/types/Figures";
import type { Statistics } from "@/api/types/Statistics";
import { periodOf } from "@/components/period";
import { today } from "@/lib/format";
import { answer, MANAGER, open } from "@/test/app";

const FIGURES: Figures = {
  requests: 0,
  impressions: 120,
  clicks: 3,
  ctr: 0.025,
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

const ALPINE: Statistics = {
  from: "2026-12-01",
  to: "2026-12-19",
  path: [],
  columns: ["impressions", "clicks"],
  rows: [{ key: "1", name: "Alpine Outfitters", ...FIGURES }],
  total: FIGURES,
};

const NOW = today(MANAGER.preferences.timezone);
const { week_start_day: WEEK_START } = MANAGER.preferences;

/** The days of the last request for the advertisers. */
const daysAsked = (sent: ReturnType<typeof answer>) =>
  sent.findLast(({ path }) => path.includes("by=advertiser"))?.path;

/** What the address says. */
const address = ({ state }: ReturnType<typeof open>["router"]) =>
  Object.fromEntries(new URLSearchParams(state.location.search));

const asked = (from: string, to: string) => `/statistics?from=${from}&to=${to}&by=advertiser`;

describe("presets", () => {
  // A Saturday.
  const now = "2026-12-19";

  test("today and yesterday are one day each", () => {
    expect(periodOf("today", now, 1)).toEqual({ from: now, to: now });
    expect(periodOf("yesterday", now, 1)).toEqual({ from: "2026-12-18", to: "2026-12-18" });
  });

  test("this month goes on until today", () => {
    expect(periodOf("this_month", now, 1)).toEqual({ from: "2026-12-01", to: now });
    expect(periodOf("this_month", "2027-01-01", 1)).toEqual({ from: "2027-01-01", to: "2027-01-01" });
  });

  test("specific dates have no days of their own", () => {
    expect(periodOf("specific", now, 1)).toEqual({});
  });
});

describe("the period of a page", () => {
  test("is one of the common ones, or another one that closes the choice", async () => {
    const sent = answer({ "GET /session": MANAGER, "GET /statistics": ALPINE });
    const { user, router } = open("/statistics");
    await screen.findByRole("link", { name: "Alpine Outfitters" });
    const period = within(screen.getByRole("group", { name: "Period" }));
    expect(period.getByRole("button", { name: "Today" })).toHaveAttribute("aria-pressed", "true");
    expect(daysAsked(sent)).toBe(asked(NOW, NOW));

    await user.click(period.getByRole("button", { name: "Last 7 days" }));
    const week = periodOf("last_7_days", NOW, WEEK_START);
    await waitFor(() => expect(daysAsked(sent)).toBe(asked(week.from!, week.to!)));
    expect(router.state.location.search).toBe("?period=last_7_days");

    await user.click(period.getByRole("button", { name: "Custom" }));
    const others = within(await screen.findByRole("group", { name: "Other periods" }));
    expect(others.getByRole("button", { name: "All statistics" })).toHaveAttribute("aria-pressed", "false");
    await user.click(others.getByRole("button", { name: "Last week" }));
    await waitFor(() => expect(screen.queryByRole("group", { name: "Other periods" })).not.toBeInTheDocument());
    const last = periodOf("last_week", NOW, WEEK_START);
    await waitFor(() => expect(daysAsked(sent)).toBe(asked(last.from!, last.to!)));
    // What is chosen stays visible without opening anything.
    expect(period.getByRole("button", { name: "Last week" })).toHaveAttribute("aria-pressed", "true");
    expect(period.getByRole("button", { name: "Today" })).toHaveAttribute("aria-pressed", "false");

    await user.click(period.getByRole("button", { name: "Last week" }));
    await user.click(within(await screen.findByRole("group", { name: "Other periods" })).getByRole("button", { name: "All statistics" }));
    await waitFor(() => expect(daysAsked(sent)).toBe("/statistics?by=advertiser"));
    expect(period.getByRole("button", { name: "All statistics" })).toHaveAttribute("aria-pressed", "true");
  });

  test("can be any days, with one end or both", async () => {
    const sent = answer({ "GET /session": MANAGER, "GET /statistics": ALPINE });
    const { user, router } = open("/statistics?period=yesterday");
    await screen.findByRole("link", { name: "Alpine Outfitters" });
    const period = within(screen.getByRole("group", { name: "Period" }));
    await user.click(period.getByRole("button", { name: "Yesterday" }));
    const yesterday = periodOf("yesterday", NOW, WEEK_START).from!;

    // A day typed keeps the other end.
    const from = await screen.findByRole("textbox", { name: "From" });
    await user.clear(from);
    await user.type(from, "2026-11-02");
    await waitFor(() => expect(daysAsked(sent)).toBe(asked("2026-11-02", yesterday)));
    expect(address(router)).toEqual({ period: "specific", from: "2026-11-02", to: yesterday });

    // Without an end, everything after the beginning.
    await user.clear(screen.getByRole("textbox", { name: "To" }));
    await waitFor(() => expect(daysAsked(sent)).toBe("/statistics?from=2026-11-02&by=advertiser"));
    expect(address(router)).toEqual({ period: "specific", from: "2026-11-02" });
    expect(period.getByRole("button", { name: "From 2 Nov 2026" })).toHaveAttribute("aria-pressed", "true");
    // The link comes with the answer for the new period.
    await waitFor(() =>
      expect(screen.getByRole("link", { name: "Alpine Outfitters" })).toHaveAttribute(
        "href",
        "/statistics/advertisers/1?period=specific&from=2026-11-02",
      ),
    );

    await user.clear(screen.getByRole("textbox", { name: "From" }));
    await waitFor(() => expect(daysAsked(sent)).toBe("/statistics?by=advertiser"));
    expect(period.getByRole("button", { name: "Specific dates" })).toBeVisible();

    await user.type(screen.getByRole("textbox", { name: "To" }), "2026-12-05");
    await waitFor(() => expect(daysAsked(sent)).toBe("/statistics?to=2026-12-05&by=advertiser"));
    expect(period.getByRole("button", { name: "Until 5 Dec 2026" })).toBeVisible();

    await user.type(screen.getByRole("textbox", { name: "From" }), "2026-11-30");
    await waitFor(() => expect(daysAsked(sent)).toBe(asked("2026-11-30", "2026-12-05")));
    expect(period.getByRole("button", { name: "30 Nov to 5 Dec 2026" })).toBeVisible();
  });

  test("never ends before it begins, as the other end follows", async () => {
    const sent = answer({ "GET /session": MANAGER, "GET /statistics": ALPINE });
    const { user, router } = open("/statistics?period=specific&from=2026-11-10&to=2026-11-15");
    await screen.findByRole("link", { name: "Alpine Outfitters" });
    const period = within(screen.getByRole("group", { name: "Period" }));
    await user.click(period.getByRole("button", { name: "10 to 15 Nov 2026" }));
    const [from, to] = ["From", "To"].map((name) => screen.getByRole("textbox", { name }) as HTMLInputElement);

    await user.clear(to!);
    await user.type(to!, "2026-11-05");
    await waitFor(() => expect(daysAsked(sent)).toBe(asked("2026-11-05", "2026-11-05")));
    expect(address(router)).toEqual({ period: "specific", from: "2026-11-05", to: "2026-11-05" });
    expect(from).toHaveValue("2026-11-05");
    expect(period.getByRole("button", { name: "5 Nov 2026" })).toBeVisible();

    await user.clear(from!);
    await user.type(from!, "2026-11-20");
    await waitFor(() => expect(daysAsked(sent)).toBe(asked("2026-11-20", "2026-11-20")));
    expect(to).toHaveValue("2026-11-20");
  });

  test("without one in the address is the one chosen last", async () => {
    const sent = answer({ "GET /session": MANAGER, "GET /statistics": { ...ALPINE, columns: [], rows: [] } });
    const { user, router } = open("/statistics/history");
    await screen.findByRole("table", { name: "History" });
    const month = periodOf("this_month", NOW, WEEK_START);
    // Every page has a period of its own to begin with.
    expect(sent.at(-1)?.path).toBe(`/statistics?from=${month.from}&to=${month.to}&by=day`);
    await user.click(within(screen.getByRole("group", { name: "Period" })).getByRole("button", { name: "Today" }));
    await waitFor(() => expect(sent.at(-1)?.path).toBe(`/statistics?from=${NOW}&to=${NOW}&by=day`));
    await router.navigate("/statistics");
    expect(await screen.findByText("No statistics")).toBeVisible();
    expect(sent.at(-1)?.path).toBe(asked(NOW, NOW));
    expect(within(screen.getByRole("group", { name: "Period" })).getByRole("button", { name: "Today" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
  });

  test("that is unknown is the one the page begins with", async () => {
    const sent = answer({ "GET /session": MANAGER, "GET /statistics": ALPINE });
    open("/statistics?period=forever");
    await screen.findByRole("link", { name: "Alpine Outfitters" });
    expect(within(screen.getByRole("group", { name: "Period" })).getByRole("button", { name: "Today" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    expect(daysAsked(sent)).toBe(asked(NOW, NOW));
  });
});
