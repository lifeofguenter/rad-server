import { describe, expect, test } from "vitest";

import type { Figures } from "@/api/types/Figures";
import type { ProbableBanner } from "@/api/types/ProbableBanner";
import type { StatisticsRow } from "@/api/types/StatisticsRow";
import { average, inside, isOpen, metBy, sortRows, toggle } from "@/lib/tree";
import { levelsOf } from "@/pages/zones";

const figures = (changes: Partial<Figures>): Figures => ({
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
  ...changes,
});

describe("statistics", () => {
  test("only what is on the other side of the inventory is met", () => {
    const limits: [string, unknown][] = [
      ["advertiser", 1],
      ["campaign", "7"],
      ["website", 2],
      ["zone", 0],
      ["from", "2026-12-01"],
    ];
    expect(metBy("banner", limits)).toEqual([["website", "2"]]);
    expect(metBy("zone", limits)).toEqual([["advertiser", "1"], ["campaign", "7"]]);
    expect(metBy("campaign", [["zone", "x"]])).toEqual([]);
  });

  test("averages divide sums, but not ratios", () => {
    const mean = average(figures({ impressions: 1000, clicks: 10, ctr: 0.01, ecpm: 2.5, revenue: 5 }), 4);
    expect(mean).toMatchObject({ impressions: 250, clicks: 2.5, ctr: 0.01, ecpm: 2.5, revenue: 1.25 });
    expect(average(figures({ impressions: 5 }), 0).impressions).toBe(5);
  });

  test("rows are looked into by the next smaller unit", () => {
    expect(inside("month", "2028-02")).toEqual({ by: "day", from: "2028-02-01", to: "2028-02-29" });
    expect(inside("week", "2026-12-28")).toEqual({ by: "day", from: "2026-12-28", to: "2027-01-03" });
    expect(inside("day", "2026-12-19")).toEqual({ by: "hour", from: "2026-12-19", to: "2026-12-19" });
    expect(inside("hour", "07")).toBeNull();
  });

  test("names are sorted like people do, figures by value", () => {
    const row = (name: string, clicks: number): StatisticsRow => ({ ...figures({ clicks }), key: name, name });
    const rows = [row("Banner 10", 9), row("banner 2", 100), row("Álpha", 20)];
    const names = (key: string, descending: boolean) => sortRows(rows, { key, descending }).map(({ name }) => name);
    expect(names("name", false)).toEqual(["Álpha", "banner 2", "Banner 10"]);
    expect(names("clicks", true)).toEqual(["banner 2", "Álpha", "Banner 10"]);
  });

  test("single rows differ from all others, whether those are open or not", () => {
    const closed = { all: false, exceptions: new Set<string>() };
    const one = toggle(closed, "a");
    expect([isOpen(one, "a"), isOpen(one, "b")]).toEqual([true, false]);
    expect(isOpen(toggle(one, "a"), "a")).toBe(false);
    const all = toggle({ all: true, exceptions: new Set() }, "a");
    expect([isOpen(all, "a"), isOpen(all, "b")]).toEqual([false, true]);
  });
});

test("levels are listed in the order delivery asks them", () => {
  const banner = (priority: number) => ({ id: priority, priority }) as ProbableBanner;
  const levels = levelsOf([0, 3, -2, 10, -1, 3].map(banner));
  expect(levels.map(({ title }) => title)).toEqual([
    "Override",
    "Contract, priority 10/10",
    "Contract, priority 3/10",
    "Remnant, ordered by eCPM",
    "Remnant",
  ]);
  expect(levels[2]?.banners).toHaveLength(2);
});
