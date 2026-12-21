import { ChevronDown } from "lucide-react";
import { useState } from "react";
import { useSearchParams } from "react-router";

import { CHOICE, Choices, Filter } from "@/components/ui/controls";
import { DateInput } from "@/components/ui/date-input";
import { Panel } from "@/components/ui/overlay";
import { addDays, formatDays, today } from "@/lib/format";
import { useRemembered } from "@/lib/remember";
import { useSession } from "@/lib/session";

export type Period = { from?: string; to?: string };

const PRESETS = {
  today: "Today",
  yesterday: "Yesterday",
  this_week: "This week",
  last_week: "Last week",
  last_7_days: "Last 7 days",
  this_month: "This month",
  last_month: "Last month",
  all: "All statistics",
  specific: "Specific dates",
} as const;

export type Preset = keyof typeof PRESETS;

/** The days a preset stands for. Weeks begin on the day the account prefers. */
export function periodOf(preset: Preset, now: string, weekStart: number): Period {
  const date = new Date(`${now}T00:00:00Z`);
  const month = (offset: number) =>
    new Date(Date.UTC(date.getUTCFullYear(), date.getUTCMonth() + offset, 1)).toISOString().slice(0, 10);
  const week = addDays(now, -((date.getUTCDay() + 7 - weekStart) % 7));
  switch (preset) {
    case "today":
      return { from: now, to: now };
    case "yesterday":
      return { from: addDays(now, -1), to: addDays(now, -1) };
    case "this_week":
      return { from: week, to: now };
    case "last_week":
      return { from: addDays(week, -7), to: addDays(week, -1) };
    case "last_7_days":
      return { from: addDays(now, -7), to: addDays(now, -1) };
    case "this_month":
      return { from: month(0), to: now };
    case "last_month":
      return { from: month(-1), to: addDays(month(0), -1) };
    default:
      return {};
  }
}

const DAY = 86_400_000;

/** As many days right before a period, to compare it with. There are none while it still goes on. */
export function periodBefore({ from, to }: Period, now: string): (Required<Period> & { days: number }) | null {
  if (!from || !to || to < from || to >= now) return null;
  const days = Math.round((Date.parse(to) - Date.parse(from)) / DAY) + 1;
  return { from: addDays(from, -days), to: addDays(from, -1), days };
}

/** One end can be missing. */
function formatPeriod(from: string | null, to: string | null): string {
  if (from && !to) return `From ${formatDays(from, from)}`;
  return to ? formatDays(from, to) : PRESETS.specific;
}

type Chosen = { period: string | null; from: string | null; to: string | null };

/**
 * The period in the address of the page, so that it can be shared and survives going back.
 * Without one it is what was chosen last on a page that is `about` the same.
 */
export function usePeriod(initial: Preset = "today", about = "statistics") {
  const { preferences } = useSession();
  const [params, setParams] = useSearchParams();
  const now = today(preferences.timezone);
  const [last, setLast] = useRemembered<Chosen | null>(`period of ${about}`, null);
  const chosen = params.has("period")
    ? { period: params.get("period"), from: params.get("from"), to: params.get("to") }
    : last;
  const preset = chosen?.period && chosen.period in PRESETS ? (chosen.period as Preset) : initial;
  const period =
    preset === "specific"
      ? { from: chosen?.from ?? undefined, to: chosen?.to ?? undefined }
      : periodOf(preset, now, preferences.week_start_day);
  /** Changes the address. Whatever else is shown then starts from the first page. */
  const change = (changes: Record<string, string | null>, page = 1) => {
    if (changes.period) {
      setLast({ period: changes.period, from: changes.from ?? null, to: changes.to ?? null });
    }
    setParams(
      (params) => {
        for (const [name, value] of Object.entries(changes)) {
          if (value === null) params.delete(name);
          else params.set(name, value);
        }
        if (page > 1) params.set("page", String(page));
        else params.delete("page");
        return params;
      },
      { replace: true },
    );
  };
  const days = preset === "specific" ? Object.entries(period).filter(([, day]) => day) : [];
  /** For links to pages that show the same days. */
  const search = `?${new URLSearchParams([["period", preset], ...(days as [string, string][])])}`;
  return { preset, period, change, search };
}

/** What is chosen most often. Everything else is one click away. */
const COMMON = ["today", "last_7_days", "this_month"] as const;
const OTHERS = ["yesterday", "this_week", "last_week", "last_month", "all"] as const;

type PickerProps = Pick<ReturnType<typeof usePeriod>, "preset" | "period" | "change"> & {
  /** What there is without a limit. */
  all?: string;
};

export function PeriodPicker({ preset, period, change, all = PRESETS.all }: PickerProps) {
  const [open, setOpen] = useState(false);
  const choose = (period: Preset) => change({ period, from: null, to: null });
  const specify = (end: keyof Period, day: string | null) => {
    let from = end === "from" ? day : (period.from ?? null);
    let to = end === "to" ? day : (period.to ?? null);
    // The other end follows, as the server would answer for other days than the ones shown.
    if (from && to && to < from) {
      if (end === "from") to = from;
      else from = to;
    }
    change({ period: "specific", from, to });
  };
  const titleOf = (preset: Preset) => (preset === "all" ? all : PRESETS[preset]);
  const isCommon = COMMON.some((common) => common === preset);
  const other =
    preset === "specific" ? formatPeriod(period.from ?? null, period.to ?? null) : titleOf(preset);
  return (
    <Choices
      label="Period"
      value={isCommon ? preset : null}
      onChange={choose}
      choices={COMMON.map((preset) => [preset, PRESETS[preset]])}
    >
      <Panel
        align="end"
        open={open}
        onOpenChange={setOpen}
        className="max-w-[calc(100vw-1rem)] p-4"
        trigger={
          <button type="button" aria-pressed={!isCommon} className={CHOICE}>
            {isCommon ? "Custom" : other}
            <ChevronDown className="size-4" aria-hidden />
          </button>
        }
      >
        <Choices
          label="Other periods"
          className="max-w-72 gap-x-5"
          value={preset}
          onChange={(preset) => {
            choose(preset);
            setOpen(false);
          }}
          choices={OTHERS.map((preset) => [preset, titleOf(preset)])}
        />
        <div className="mt-3 flex flex-wrap gap-x-4 gap-y-2 border-t pt-3">
          {(["from", "to"] as const).map((end) => (
            <Filter key={end} label={end === "from" ? "From" : "To"}>
              <DateInput
                aria-label={end === "from" ? "From" : "To"}
                value={period[end] ?? null}
                onChange={(day) => specify(end, day)}
              />
            </Filter>
          ))}
        </div>
      </Panel>
    </Choices>
  );
}
