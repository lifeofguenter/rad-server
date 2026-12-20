import { describe, expect, test, vi } from "vitest";

import { parseNumber } from "@/components/ui/controls";
import { parseDay } from "@/components/ui/date-input";
import { percentOf, progressOf } from "@/components/delivered";
import { changeOf } from "@/components/kpis";
import { periodBefore, periodOf } from "@/components/period";
import {
  addDays,
  browserTimezone,
  formatCompact,
  formatDateTime,
  formatDay,
  formatDays,
  formatDuration,
  formatFigure,
  formatMoment,
  formatMoney,
  formatNumber,
  formatPercent,
  formatSize,
  today,
} from "@/lib/format";

describe("dates", () => {
  test("days are counted across months, years and clock changes", () => {
    expect(addDays("2026-12-31", 1)).toBe("2027-01-01");
    expect(addDays("2028-03-01", -1)).toBe("2028-02-29");
    expect(addDays("2026-03-28", 2)).toBe("2026-03-30");
  });

  test("today depends on the time zone", () => {
    const now = new Date("2026-12-19T23:30:00Z");
    expect(today("Europe/Stockholm", now)).toBe("2026-12-20");
    expect(today("America/New_York", now)).toBe("2026-12-19");
  });

  test("times are shown in the time zone of the account", () => {
    expect(formatDateTime("2026-12-19T07:15:00Z", "Europe/Stockholm")).toBe("2026-12-19 08:15");
    expect(formatDateTime(null, "UTC")).toBe("-");
  });

  test("the time zone of the browser is known, or it is UTC", () => {
    const options = new Intl.DateTimeFormat().resolvedOptions();
    const say = (timeZone: string | undefined) =>
      vi
        .spyOn(Intl.DateTimeFormat.prototype, "resolvedOptions")
        .mockReturnValue({ ...options, timeZone } as Intl.ResolvedDateTimeFormatOptions);
    say("Asia/Tokyo");
    expect(browserTimezone()).toBe("Asia/Tokyo");
    expect(formatMoment("2026-12-19T07:15:00Z")).toBe("2026-12-19 16:15");
    expect(formatMoment(null)).toBe("-");
    say("Etc/Unknown");
    expect(browserTimezone()).toBe("UTC");
    say(undefined);
    expect(browserTimezone()).toBe("UTC");
    vi.restoreAllMocks();
  });

  test("the days of something say no more than needed", () => {
    expect(formatDays("2026-11-23", "2026-11-30")).toBe("23 to 30 Nov 2026");
    expect(formatDays("2026-10-15", "2026-12-31")).toBe("15 Oct to 31 Dec 2026");
    expect(formatDays("2026-12-01", "2027-01-31")).toBe("1 Dec 2026 to 31 Jan 2027");
    expect(formatDays("2026-12-01", "2026-12-01")).toBe("1 Dec 2026");
    // The same month of another year is another month.
    expect(formatDays("2026-12-01", "2027-12-31")).toBe("1 Dec 2026 to 31 Dec 2027");
    expect(formatDays("2026-09-01", null)).toBe("From 1 Sep 2026, no end date");
    expect(formatDays(null, "2027-01-31")).toBe("Until 31 Jan 2027");
    expect(formatDays(null, null)).toBe("No end date");
    expect(formatDay("2026-12-17")).toBe("Thu 17");
  });

  test("only days that exist are taken", () => {
    expect(parseDay("2026-2-3")).toBe("2026-02-03");
    expect(parseDay("2026-02-30")).toBeNull();
    expect(parseDay("19/12/2026")).toBeNull();
  });
});

describe("progress", () => {
  const campaign = {
    target_impressions: null,
    target_clicks: null,
    target_conversions: null,
    delivered_impressions: 500,
    delivered_clicks: 30,
    delivered_conversions: 2,
  };

  test("the target that is reached first counts", () => {
    expect(progressOf(campaign)).toEqual([]);
    const targets = { ...campaign, target_impressions: 1000, target_clicks: 40 };
    expect(progressOf(targets)).toEqual([
      { action: "clicks", target: 40, delivered: 30, share: 0.75 },
      { action: "impressions", target: 1000, delivered: 500, share: 0.5 },
    ]);
  });

  test("conversions are left out where they are not counted", () => {
    const targets = { ...campaign, target_conversions: 4 };
    expect(progressOf(targets)).toHaveLength(1);
    expect(progressOf(targets, false)).toEqual([]);
  });

  test("percentages are rounded down, but only then", () => {
    for (let percent = 0; percent <= 100; percent += 1) {
      expect(percentOf({ delivered: percent, target: 100 })).toBe(`${percent}%`);
    }
    expect(percentOf({ delivered: 999, target: 1000 })).toBe("99%");
    expect(percentOf({ delivered: 1200, target: 1000 })).toBe("100%");
  });

  test("more than what was booked is not more than complete", () => {
    expect(progressOf({ ...campaign, target_impressions: 400 })[0]?.share).toBe(1);
  });
});

describe("comparisons", () => {
  test("changes have a sign, and ratios differ by points", () => {
    expect(changeOf({ now: 1082, before: 1000 })).toBe("+8.2%");
    expect(changeOf({ now: 500, before: 1000 })).toBe("−50.0%");
    expect(changeOf({ now: 0.0103, before: 0.0106, isRatio: true })).toBe("−0.03 pt");
  });

  test("a change too small to show has no direction", () => {
    expect(changeOf({ now: 100_001, before: 100_000 })).toBe("±0.0%");
  });

  test("nothing is no measure for something", () => {
    expect(changeOf({ now: 5, before: 0 })).toBeNull();
  });

  test("a period is compared with as many days right before it", () => {
    const now = "2026-12-19";
    expect(periodBefore({ from: "2026-12-12", to: "2026-12-18" }, now)).toEqual({
      from: "2026-12-05",
      to: "2026-12-11",
      days: 7,
    });
    // Over the end of summer time.
    expect(periodBefore({ from: "2026-10-20", to: "2026-10-29" }, now)?.days).toBe(10);
  });

  test("a period that still goes on or has no limits is not compared", () => {
    const now = "2026-12-19";
    expect(periodBefore({ from: "2026-12-19", to: now }, now)).toBeNull();
    expect(periodBefore({ from: "2026-12-01", to: "2026-12-31" }, now)).toBeNull();
    expect(periodBefore({ to: "2026-12-01" }, now)).toBeNull();
    expect(periodBefore({ from: "2026-12-05", to: "2026-12-01" }, now)).toBeNull();
  });
});

describe("periods", () => {
  // A Saturday.
  const now = "2026-12-19";

  test("weeks begin when the account says", () => {
    expect(periodOf("this_week", now, 1)).toEqual({ from: "2026-12-14", to: now });
    expect(periodOf("this_week", now, 0)).toEqual({ from: "2026-12-13", to: now });
    expect(periodOf("last_week", now, 1)).toEqual({ from: "2026-12-07", to: "2026-12-13" });
  });

  test("the last month ends before this one, whatever its length", () => {
    expect(periodOf("last_month", "2027-03-31", 1)).toEqual({ from: "2027-02-01", to: "2027-02-28" });
    expect(periodOf("last_month", "2027-01-15", 1)).toEqual({ from: "2026-12-01", to: "2026-12-31" });
  });

  test("the last 7 days leave out today, which is not over", () => {
    expect(periodOf("last_7_days", now, 1)).toEqual({ from: "2026-12-12", to: "2026-12-18" });
  });

  test("everything has no bounds", () => {
    expect(periodOf("all", now, 1)).toEqual({});
  });
});

describe("numbers", () => {
  test.each([
    ["1,000", 0, 1000],
    [" 12 ", 0, 12],
    ["3.5", 2, 3.5],
    ["3.456", 2, 3.46],
    ["-4", 0, -4],
    ["0,5", 2, 0.5],
    ["12,75", 2, 12.75],
    ["0,125", 3, 0.125],
    ["1,234,567.5", 2, 1234567.5],
  ])("%j is read", (text, decimals, value) => {
    expect(parseNumber(text, decimals)).toBe(value);
  });

  test.each(["", "abc", "1e9", "1.2.3", "-", "1,2,3", "1,00,000"])("%j is no number", (text) => {
    expect(parseNumber(text, 2)).toBeNull();
  });

  test.each([
    [0, "0 s"],
    [-5000, "0 s"],
    [59_400, "59 s"],
    [61_000, "1 min 1 s"],
    [7_200_000, "2 h"],
    [(2 * 24 + 5) * 3_600_000 + 60_000, "2 d 5 h"],
    [24 * 3_600_000 + 60_000, "1 d"],
  ])("%d milliseconds are %s", (milliseconds, text) => {
    expect(formatDuration(milliseconds)).toBe(text);
  });

  test("ratios and sizes", () => {
    expect(formatPercent(0.01234)).toBe("1.23%");
    expect(formatPercent(0.5, 0)).toBe("50%");
    expect(formatSize(468, 60)).toBe("468 x 60");
    expect(formatSize(null, 60)).toBe("* x 60");
    expect(formatSize(300, null)).toBe("300 x *");
    expect(formatSize(0, 0)).toBe("Any size");
  });
});

describe("figures", () => {
  const FIGURES = {
    requests: 12_345,
    impressions: 10_000,
    clicks: 25,
    ctr: 0.0025,
    conversions: 3,
    pending_conversions: 1,
    impression_sr: 0.0001,
    click_sr: 0.12,
    revenue: 1234.5,
    basket_value: 99.999,
    items: 7,
    ecpm: 123.45,
    ecpc: 49.38,
    ecps: 411.5,
  };

  test("counts are whole, ratios are percentages and the rest is money", () => {
    expect(formatFigure("requests", FIGURES, 2)).toBe("12,345");
    expect(formatFigure("pending_conversions", FIGURES, 2)).toBe("1");
    expect(formatFigure("ctr", FIGURES, 2)).toBe("0.25%");
    expect(formatFigure("click_sr", FIGURES, 0)).toBe("12%");
    expect(formatFigure("revenue", FIGURES, 2)).toBe("1,234.50");
    expect(formatFigure("basket_value", FIGURES, 2)).toBe("100.00");
  });

  test("numbers are grouped, and short on the axis of a chart", () => {
    expect(formatNumber(1_234_567.6)).toBe("1,234,568");
    expect(formatMoney(0.5)).toBe("0.50");
    expect(formatCompact(1_250_000)).toBe("1.3M");
    expect(formatCompact(950)).toBe("950");
  });
});
