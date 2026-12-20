import type { Figures } from "@/api/types/Figures";
import type { StatisticsColumn } from "@/api/types/StatisticsColumn";

const whole = new Intl.NumberFormat("en-US", { maximumFractionDigits: 0 });
const money = new Intl.NumberFormat("en-US", {
  minimumFractionDigits: 2,
  maximumFractionDigits: 2,
});

export const formatNumber = (value: number) => whole.format(value);

const compact = new Intl.NumberFormat("en-US", { notation: "compact", maximumFractionDigits: 1 });

/** Short, for the axis of a chart: 1.2M. */
export const formatCompact = (value: number) => compact.format(value);

export const formatMoney = (value: number) => money.format(value);

export function formatPercent(ratio: number, decimals = 2): string {
  const format = { minimumFractionDigits: decimals, maximumFractionDigits: decimals };
  return `${(ratio * 100).toLocaleString("en-US", format)}%`;
}

/** Sweden writes dates the way that is never mistaken for another one: 2026-12-19 07:15. */
export function formatDateTime(time: string | null, timeZone: string): string {
  if (!time) return "-";
  const format = { timeZone, dateStyle: "short", timeStyle: "short" } as const;
  return new Intl.DateTimeFormat("sv-SE", format).format(new Date(time));
}

/** Where the person in front of the screen is. Some browsers do not say. */
export function browserTimezone(): string {
  const { timeZone } = new Intl.DateTimeFormat().resolvedOptions();
  return !timeZone || timeZone === "Etc/Unknown" ? "UTC" : timeZone;
}

/**
 * When something happened, for the person who looks at it. Days that decide about delivery or money
 * are in the timezone of the account instead: use `formatDateTime` for those.
 */
export const formatMoment = (time: string | null) => formatDateTime(time, browserTimezone());

/** Today in another time zone, as YYYY-MM-DD. */
export function today(timeZone: string, now = new Date()): string {
  return new Intl.DateTimeFormat("sv-SE", { timeZone, dateStyle: "short" }).format(now);
}

export function addDays(day: string, days: number): string {
  const date = new Date(`${day}T00:00:00Z`);
  date.setUTCDate(date.getUTCDate() + days);
  return date.toISOString().slice(0, 10);
}

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

const WEEKDAY = new Intl.DateTimeFormat("en-US", { weekday: "short", timeZone: "UTC" });

/** A day of the last week: "Thu 17". */
export const formatDay = (day: string) => `${WEEKDAY.format(new Date(day))} ${Number(day.slice(8))}`;

/** The first and the last day of something: "23 to 30 Nov 2026" or "15 Oct 2026 to 3 Jan 2027". */
export function formatDays(from: string | null, to: string | null): string {
  const parts = (day: string) => {
    const [year = "", month, date] = day.split("-");
    return { year, month: MONTHS[Number(month) - 1], date: Number(date) };
  };
  const whole = (day: string) => {
    const { year, month, date } = parts(day);
    return `${date} ${month} ${year}`;
  };
  if (!to) return from ? `From ${whole(from)}, no end date` : "No end date";
  if (!from) return `Until ${whole(to)}`;
  if (from === to) return whole(to);
  const [first, last] = [parts(from), parts(to)];
  if (first.year !== last.year) return `${whole(from)} to ${whole(to)}`;
  return `${first.date}${first.month === last.month ? "" : ` ${first.month}`} to ${whole(to)}`;
}

const WHOLE: ReadonlySet<StatisticsColumn> = new Set([
  "requests",
  "impressions",
  "clicks",
  "conversions",
  "pending_conversions",
  "items",
]);
const RATIOS: ReadonlySet<StatisticsColumn> = new Set(["ctr", "impression_sr", "click_sr"]);

export function formatFigure(column: StatisticsColumn, figures: Figures, decimals: number): string {
  const value = figures[column];
  if (WHOLE.has(column)) return formatNumber(value);
  return RATIOS.has(column) ? formatPercent(value, decimals) : formatMoney(value);
}

export function formatSize(width: number | null, height: number | null): string {
  if (!width && !height) return "Any size";
  return `${width || "*"} x ${height || "*"}`;
}

/** The two largest parts of a duration, such as "2 d 5 h". */
export function formatDuration(milliseconds: number): string {
  let seconds = Math.max(0, Math.round(milliseconds / 1000));
  const parts: string[] = [];
  for (const [unit, length] of [["d", 86400], ["h", 3600], ["min", 60], ["s", 1]] as const) {
    const count = Math.floor(seconds / length);
    seconds -= count * length;
    if (count > 0) parts.push(`${count} ${unit}`);
    else if (parts.length > 0) break;
  }
  return parts.slice(0, 2).join(" ") || "0 s";
}
