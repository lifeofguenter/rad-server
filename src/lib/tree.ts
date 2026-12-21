import type { Breakdown } from "@/api/types/Breakdown";
import type { Figures } from "@/api/types/Figures";
import type { StatisticsColumn } from "@/api/types/StatisticsColumn";
import type { StatisticsRow } from "@/api/types/StatisticsRow";
import type { Sort } from "@/components/data-table";
import { addDays } from "@/lib/format";

export type Kind = "manager" | "advertiser" | "campaign" | "banner" | "website" | "zone";

/** What is listed below something. */
export const BELOW: Partial<Record<Kind, Kind>> = {
  advertiser: "campaign",
  campaign: "banner",
  website: "zone",
};

/** Where the two sides of the inventory meet: ads on websites, and websites with ads. */
export const OTHER_SIDE: Partial<Record<Kind, Kind>> = {
  advertiser: "website",
  campaign: "website",
  banner: "website",
  website: "campaign",
  zone: "campaign",
};

const INVENTORY: ReadonlySet<string> = new Set<Kind>(["website", "zone"]);
const ADS: ReadonlySet<string> = new Set<Kind>(["advertiser", "campaign", "banner"]);

/** Of everything statistics are limited to, what is on the other side of `kind`: a campaign on a website. */
export function metBy(kind: Kind, limits: Iterable<[string, unknown]>): [Kind, string][] {
  const others = INVENTORY.has(kind) ? ADS : INVENTORY;
  return [...limits].flatMap(([name, id]): [Kind, string][] =>
    others.has(name) && Number(id) > 0 ? [[name as Kind, String(id)]] : [],
  );
}

export const KINDS: Record<string, Kind> = {
  managers: "manager",
  advertisers: "advertiser",
  campaigns: "campaign",
  banners: "banner",
  websites: "website",
  zones: "zone",
};

export const isActive = (row: StatisticsRow) =>
  row.requests + row.impressions + row.clicks + row.conversions + row.pending_conversions > 0;

export function sortRows(rows: StatisticsRow[], sort: Sort): StatisticsRow[] {
  const direction = sort.descending ? -1 : 1;
  const compare =
    sort.key === "name"
      ? (a: StatisticsRow, b: StatisticsRow) =>
          a.name.localeCompare(b.name, "en", { numeric: true, sensitivity: "base" })
      : (a: StatisticsRow, b: StatisticsRow) => {
          const column = sort.key as StatisticsColumn;
          return a[column] - b[column];
        };
  return rows.toSorted((a, b) => compare(a, b) * direction);
}

/** Which rows are open: all or none, with exceptions. */
export type Openness = { all: boolean; exceptions: ReadonlySet<string> };

export const isOpen = ({ all, exceptions }: Openness, key: string) => all !== exceptions.has(key);

export function toggle({ all, exceptions }: Openness, key: string): Openness {
  const next = new Set(exceptions);
  if (!next.delete(key)) next.add(key);
  return { all, exceptions: next };
}

const RATIOS: ReadonlySet<StatisticsColumn> = new Set([
  "ctr",
  "impression_sr",
  "click_sr",
  "ecpm",
  "ecpc",
  "ecps",
]);

/** Sums by row. Ratios of the sums are averages already. */
export function average(total: Figures, rows: number): Figures {
  const entries = Object.entries(total) as [StatisticsColumn, number][];
  const divide = ([column, value]: [StatisticsColumn, number]) =>
    [column, RATIOS.has(column) || rows === 0 ? value : value / rows] as const;
  return Object.fromEntries(entries.map(divide)) as Figures;
}

export type TimeUnit = Extract<Breakdown, "hour" | "day" | "week" | "month" | "weekday">;

/** The days a day, week or month stands for, and what they are split into. */
export function daysOf(by: "day" | "week" | "month", key: string): { by: TimeUnit; from: string; to: string } {
  if (by === "day") return { by: "hour", from: key, to: key };
  if (by === "week") return { by: "day", from: key, to: addDays(key, 6) };
  const [year, month] = key.split("-").map(Number) as [number, number];
  const last = new Date(Date.UTC(year, month, 0)).toISOString().slice(0, 10);
  return { by: "day", from: `${key}-01`, to: last };
}

/** The days a row stands for and what they are split into, if it can be looked into. */
export function inside(by: TimeUnit, key: string): { by: TimeUnit; from: string; to: string } | null {
  return by === "hour" || by === "weekday" ? null : daysOf(by, key);
}
