import { ChevronDown, ChevronRight, X } from "lucide-react";
import { Fragment, useState } from "react";
import { Link, useSearchParams } from "react-router";

import type { ConversionPage } from "@/api/types/ConversionPage";
import type { ConversionStatus } from "@/api/types/ConversionStatus";
import type { ConversionView } from "@/api/types/ConversionView";
import type { NewConversionStatus } from "@/api/types/NewConversionStatus";
import { Pager, TableFrame, TableHead } from "@/components/data-table";
import { Toolbar } from "@/components/list";
import { Loaded, PageHead } from "@/components/page";
import { PeriodPicker, usePeriod } from "@/components/period";
import { Button } from "@/components/ui/button";
import { Card, Empty, Status, type Tone } from "@/components/ui/card";
import { Filter, Select } from "@/components/ui/controls";
import targeting from "@/data/targeting.json";
import { api, useApi, useChange, withQuery } from "@/lib/api";
import { ENTITIES, type EntityKind } from "@/lib/entities";
import { formatDateTime, formatDuration } from "@/lib/format";
import { CONVERSION_STATUSES, options, TRACKER_KINDS } from "@/lib/labels";
import { useSession } from "@/lib/session";

const TONES: Record<ConversionStatus, Tone> = {
  approved: "success",
  pending: "warning",
  on_hold: "warning",
  disapproved: "destructive",
  duplicate: "neutral",
  ignored: "neutral",
};

const COLUMNS = [
  { key: "open", title: "Details", width: 2.75, isTitleHidden: true },
  { key: "at", title: "Date", width: 10.25 },
  { key: "campaign", title: "Campaign / banner", width: 14, grow: true },
  { key: "zone", title: "Website / zone", width: 13 },
  { key: "tracker", title: "Tracker", width: 11 },
  { key: "status", title: "Status", width: 9.5 },
];

/** What conversions can be limited to by the address, besides the period and the status. */
const LIMITS = ["advertiser", "campaign", "banner", "website", "zone", "hour"] as const;

function Details({ conversion, timezone }: { conversion: ConversionView; timezone: string }) {
  const { id, action, action_at, converted_at, kind, ip, comment, values } = conversion;
  const countries: Record<string, string> = targeting.countries;
  const visitor: [string, string][] = [
    ["Host name", conversion.host],
    ["Country", countries[conversion.country] ?? conversion.country],
    ["Language", conversion.language],
    ["Operating system", conversion.os],
    ["Browser", conversion.browser],
  ];
  const entries: [string, string][] = [
    ["Id", String(id)],
    ["Type", TRACKER_KINDS[kind]],
    [action === "view" ? "Viewed" : "Clicked", formatDateTime(action_at, timezone)],
    ["Time until then", formatDuration(Date.parse(converted_at) - Date.parse(action_at))],
    ["IP address", ip || "-"],
    ...visitor.filter(([, value]) => value),
    ...(comment ? [["Comment", comment] as [string, string]] : []),
    ...values.map(({ name, value }): [string, string] => [name, value || "-"]),
  ];
  return (
    <dl className="grid max-w-2xl grid-cols-[10rem_minmax(0,1fr)] gap-x-4 gap-y-1">
      {entries.map(([name, value], index) => (
        <Fragment key={index}>
          <dt className="break-words text-muted-foreground">{name}</dt>
          <dd className="break-words">{value}</dd>
        </Fragment>
      ))}
    </dl>
  );
}

function Limit({ text, onRemove }: { text: string; onRemove: () => void }) {
  return (
    <Button className="font-normal text-foreground" aria-label={`Remove ${text}`} onClick={onRemove}>
      <span className="max-w-72 truncate">{text}</span>
      <X />
    </Button>
  );
}

export function Conversions() {
  const { account, preferences } = useSession();
  const [params] = useSearchParams();
  const period = usePeriod();
  const [open, setOpen] = useState<number[]>([]);
  const [changed, setChanged] = useState<Map<number, ConversionStatus>>(new Map());
  const page = Number(params.get("page")) || 1;
  const perPage = Number(params.get("per_page")) || 25;
  const status = params.get("status");
  const limits = Object.fromEntries(LIMITS.map((limit) => [limit, params.get(limit)]));
  const oldest = params.get("oldest") === "1";
  const query = useApi<ConversionPage>(
    withQuery("/conversions", {
      ...period.period,
      ...limits,
      status,
      oldest_first: oldest || undefined,
      page,
      per_page: perPage,
    }),
  );
  const save = useChange((changes: NewConversionStatus[]) => api.put("/conversions/status", changes), {
    done: "Saved",
    // Except for what has been changed since.
    onSuccess: (_result, saved) =>
      setChanged(
        (changed) =>
          new Map([...changed].filter(([id, status]) => !saved.some((row) => row.id === id && row.status === status))),
      ),
  });
  const choose = ({ id, status }: ConversionView, next: ConversionStatus) => {
    const all = new Map(changed);
    if (next === status && !save.isPending) all.delete(id);
    else all.set(id, next);
    setChanged(all);
  };
  const isManager = account.kind === "manager";
  return (
    <>
      <PageHead title="Conversions" actions={<PeriodPicker {...period} />} />
      <Toolbar>
        <Filter label="Status">
          <Select
            className="min-w-40"
            value={status ?? ""}
            onChange={(event) => period.change({ status: event.target.value || null })}
          >
            <option value="">All statuses</option>
            {options(CONVERSION_STATUSES).map(([value, text]) => (
              <option key={value} value={value}>
                {text}
              </option>
            ))}
          </Select>
        </Filter>
        {query.data?.path.map(({ kind, name }) => (
          <Limit
            key={kind}
            text={`${ENTITIES[kind as EntityKind].one}: ${name}`}
            onRemove={() => period.change({ [kind]: null })}
          />
        ))}
        {limits.hour && (
          <Limit
            text={`Hour: ${limits.hour.padStart(2, "0")}`}
            onRemove={() => period.change({ hour: null })}
          />
        )}
      </Toolbar>
      <Card>
        <Loaded query={query}>
          {({ rows, total }) =>
            rows.length === 0 ? (
              <Empty>No conversions</Empty>
            ) : (
              <>
                <TableFrame widths={COLUMNS} label="Conversions">
                  <TableHead
                    columns={COLUMNS}
                    sortable={(key) => key === "at"}
                    sort={{ key: "at", descending: !oldest }}
                    onSort={({ descending }) => period.change({ oldest: descending ? null : "1" })}
                  />
                  <tbody>
                    {rows.map((row) => {
                      const isOpen = open.includes(row.id);
                      const name = `conversion ${row.id}`;
                      return (
                        <Fragment key={row.id}>
                          <tr className="border-b">
                            <td>
                              <Button
                                variant="ghost"
                                size="icon"
                                aria-label={`Details of ${name}`}
                                aria-expanded={isOpen}
                                onClick={() =>
                                  setOpen(isOpen ? open.filter((id) => id !== row.id) : [...open, row.id])
                                }
                              >
                                {isOpen ? <ChevronDown /> : <ChevronRight />}
                              </Button>
                            </td>
                            <td className="h-14 px-3 tabular-nums">
                              {formatDateTime(row.converted_at, preferences.timezone)}
                            </td>
                            <td className="px-3">
                              <div className="truncate">
                                <Link to={`/statistics/campaigns/${row.campaign_id}`} className="hover:underline">
                                  {row.campaign}
                                </Link>
                              </div>
                              <div className="truncate text-[0.8125rem] text-muted-foreground">{row.banner}</div>
                            </td>
                            <td className="px-3">
                              <div className="truncate">{row.website ?? "-"}</div>
                              <div className="truncate text-[0.8125rem] text-muted-foreground">{row.zone}</div>
                            </td>
                            <td className="truncate px-3">{row.tracker}</td>
                            <td className="px-3">
                              {isManager ? (
                                <Select
                                  aria-label={`Status of ${name}`}
                                  value={changed.get(row.id) ?? row.status}
                                  onChange={(event) =>
                                    choose(row, event.target.value as ConversionStatus)
                                  }
                                >
                                  {options(CONVERSION_STATUSES).map(([value, text]) => (
                                    <option key={value} value={value}>
                                      {text}
                                    </option>
                                  ))}
                                </Select>
                              ) : (
                                <Status tone={TONES[row.status]}>{CONVERSION_STATUSES[row.status]}</Status>
                              )}
                            </td>
                          </tr>
                          {isOpen && (
                            <tr className="border-b">
                              <td colSpan={6} className="pt-1 pb-5 ps-14 pe-3">
                                <Details conversion={row} timezone={preferences.timezone} />
                              </td>
                            </tr>
                          )}
                        </Fragment>
                      );
                    })}
                  </tbody>
                </TableFrame>
                <Pager
                  page={page}
                  perPage={perPage}
                  total={total}
                  onChange={(page, perPage) => period.change({ per_page: String(perPage) }, page)}
                />
              </>
            )
          }
        </Loaded>
      </Card>
      {changed.size > 0 && (
        <div className="sticky bottom-0 flex justify-end gap-2 bg-background/95 py-4">
          <Button onClick={() => setChanged(new Map())}>Cancel</Button>
          <Button
            variant="primary"
            className="min-w-36"
            busy={save.isPending}
            onClick={() => save.mutate([...changed].map(([id, status]) => ({ id, status })))}
          >
            Save changes
          </Button>
        </div>
      )}
    </>
  );
}
