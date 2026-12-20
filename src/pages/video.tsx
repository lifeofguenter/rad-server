import { Link, useSearchParams } from "react-router";

import type { Breakdown } from "@/api/types/Breakdown";
import type { VideoStatistics } from "@/api/types/VideoStatistics";
import { TableFrame, TableHead } from "@/components/data-table";
import { Toolbar } from "@/components/list";
import type { EntityKind } from "@/lib/entities";
import { ExportButton } from "@/components/export-button";
import { Loaded, PageHead } from "@/components/page";
import { PeriodPicker, usePeriod } from "@/components/period";
import { Card, Empty } from "@/components/ui/card";
import { Filter, Select } from "@/components/ui/controls";
import { useApi, withQuery } from "@/lib/api";
import { formatNumber, formatPercent } from "@/lib/format";
import { useSession } from "@/lib/session";

/** What players report, in the order it happens. */
const EVENTS = [
  ["start", "Started"],
  ["firstquartile", "25%"],
  ["midpoint", "50%"],
  ["thirdquartile", "75%"],
  ["complete", "Completed"],
  ["mute", "Muted"],
  ["unmute", "Unmuted"],
  ["pause", "Paused"],
  ["resume", "Resumed"],
  ["replay", "Replayed"],
  ["fullscreen", "Full screen"],
  ["stop", "Stopped"],
  ["skip", "Skipped"],
] as const;

const COLUMNS = [
  { key: "name", title: "Name", width: 15, grow: true },
  { key: "impressions", title: "Impressions", width: 7.5, end: true },
  ...EVENTS.map(([key, title]) => ({ key, title, width: 6.5, end: true })),
  { key: "rate", title: "Completion rate", width: 8.5, end: true },
];

const BREAKDOWNS: Partial<Record<Breakdown, string>> = {
  day: "By day",
  hour: "By hour of the day",
  week: "By week",
  month: "By month",
  campaign: "By campaign",
  banner: "By banner",
  website: "By website",
  zone: "By zone",
};

/** What the figures can be narrowed down to. */
const FILTERS = ["campaign", "banner", "website", "zone"];

export function VideoPage() {
  const { account, preferences } = useSession();
  const [params] = useSearchParams();
  const period = usePeriod("last_7_days");
  const wanted = params.get("by") as Breakdown | null;
  const by = wanted && wanted in BREAKDOWNS ? wanted : "day";
  const filter = Object.fromEntries(FILTERS.map((kind) => [kind, params.get(kind)]));
  const wantedRows = { ...filter, ...period.period, by };
  const query = useApi<VideoStatistics>(withQuery("/statistics/video", wantedRows));
  const inside = (key: string) => {
    const next = new URLSearchParams(params);
    next.set(by, key);
    next.set("by", "day");
    return `?${next}`;
  };
  const cells = (impressions: number, events: Partial<Record<string, number>>) => [
    formatNumber(impressions),
    ...EVENTS.map(([event]) => formatNumber(events[event] ?? 0)),
    formatPercent(
      events.start ? (events.complete ?? 0) / events.start : 0,
      preferences.percentage_decimals,
    ),
  ];
  const row = (key: string, name: string, values: string[], className?: string) => (
    <tr key={key} className={className}>
      <th scope="row" title={name} className="h-12 truncate pe-3 text-start">
        {FILTERS.includes(by) && Number(key) > 0 ? (
          <Link to={inside(key)} className="hover:underline">
            {name}
          </Link>
        ) : (
          name
        )}
      </th>
      {values.map((value, index) => (
        <td key={index} className="px-3 text-end tabular-nums">
          {value}
        </td>
      ))}
    </tr>
  );
  return (
    <>
      <PageHead
        title="Video"
        crumbs={query.data?.path.map(({ kind, name }) => ({ kind: kind as EntityKind, name }))}
        actions={
          <>
            <PeriodPicker {...period} />
            <ExportButton path="/statistics/video/export" params={wantedRows} />
          </>
        }
      />
      <Toolbar>
        <Filter label="Breakdown">
          <Select
            className="min-w-40"
            value={by}
            onChange={(event) => period.change({ by: event.target.value })}
          >
            {Object.entries(BREAKDOWNS)
              .filter(([value]) => account.kind !== "website" || value !== "website")
              .map(([value, text]) => (
                <option key={value} value={value}>
                  {text}
                </option>
              ))}
          </Select>
        </Filter>
      </Toolbar>
      <Card>
        <Loaded query={query}>
          {({ rows, total }) =>
            rows.length === 0 ? (
              <Empty>No statistics</Empty>
            ) : (
              <TableFrame widths={COLUMNS} label="Video">
                <TableHead columns={COLUMNS} />
                <tbody>
                  {rows.map(({ key, name, impressions, events }) =>
                    row(key, name, cells(impressions, events), "border-b *:font-normal"),
                  )}
                </tbody>
                <tfoot>
                  {row(
                    "total",
                    "Total",
                    cells(
                      rows.reduce((sum, { impressions }) => sum + impressions, 0),
                      total,
                    ),
                    "border-t-2 border-foreground font-semibold",
                  )}
                </tfoot>
              </TableFrame>
            )
          }
        </Loaded>
      </Card>
    </>
  );
}
