import { ChevronDown, ChevronRight } from "lucide-react";
import { Fragment, useState } from "react";
import { Link, useSearchParams } from "react-router";

import type { AuditEntry } from "@/api/types/AuditEntry";
import type { AuditPage } from "@/api/types/AuditPage";
import type { Current } from "@/api/types/Current";
import type { EventPage } from "@/api/types/EventPage";
import type { MaintenanceRunView } from "@/api/types/MaintenanceRunView";
import type { SearchResult } from "@/api/types/SearchResult";
import { DataTable, Pager, TableFrame, TableHead } from "@/components/data-table";
import { NameCell, Toolbar } from "@/components/list";
import { Loaded, PageHead } from "@/components/page";
import { PeriodPicker, usePeriod } from "@/components/period";
import { Button } from "@/components/ui/button";
import { Card, Empty, Status, type Tone } from "@/components/ui/card";
import { Combobox } from "@/components/ui/combobox";
import { Filter, Input, Select } from "@/components/ui/controls";
import { api, useApi, useChange, withQuery } from "@/lib/api";
import { contextLabel, contextPath } from "@/lib/audit";
import { ENTITIES } from "@/lib/entities";
import { formatDateTime, formatMoment } from "@/lib/format";
import { useSession, useSessionChange } from "@/lib/session";
import { KINDS } from "@/lib/tree";

const ACTIONS: Record<AuditEntry["action"], { label: string; tone: Tone }> = {
  create: { label: "Added", tone: "success" },
  update: { label: "Changed", tone: "info" },
  delete: { label: "Deleted", tone: "destructive" },
};

const text = (value: unknown) =>
  value === null || value === undefined || value === ""
    ? "-"
    : typeof value === "object"
      ? JSON.stringify(value)
      : String(value);

function Details({ entry }: { entry: AuditEntry }) {
  const isChange = entry.action === "update";
  const fields = Object.entries(entry.fields).filter(([, value]) => value !== null && value !== "");
  return (
    <table className="w-full max-w-3xl table-fixed text-[0.8125rem]">
      <thead className="text-start text-muted-foreground">
        <tr>
          <th className="w-48 py-1 text-start font-semibold">Field</th>
          {isChange && <th className="py-1 text-start font-semibold">Old value</th>}
          <th className="py-1 text-start font-semibold">{isChange ? "New value" : "Value"}</th>
        </tr>
      </thead>
      <tbody>
        {fields.map(([name, value]) => {
          const change = value as { from?: unknown; to?: unknown };
          return (
            <tr key={name} className="border-t align-top">
              <th className="py-1 pe-3 text-start font-normal break-words">{name.replaceAll("_", " ")}</th>
              {isChange && <td className="py-1 pe-3 break-words">{text(change.from)}</td>}
              <td className="py-1 break-words">{text(isChange ? change.to : value)}</td>
            </tr>
          );
        })}
      </tbody>
    </table>
  );
}

const AUDIT_COLUMNS = [
  { key: "open", title: "Details", width: 2.75, isTitleHidden: true },
  { key: "at", title: "Date", width: 10.25 },
  { key: "username", title: "User", width: 9 },
  { key: "action", title: "Action", width: 7 },
  { key: "item", title: "Item", width: 18, grow: true },
];

type Named = { id: number; name: string };

type AboutProps = {
  kind: "advertiser" | "campaign" | "website" | "zone";
  /** Where the choices come from. */
  from: string;
  value: number;
  onChange: (id: number) => void;
};

function About({ kind, from, value, onChange }: AboutProps) {
  const query = useApi<Named[]>(from);
  const { one, many } = ENTITIES[kind];
  const choices = (query.data ?? []).map(({ id, name }) => ({ value: id, label: name }));
  return (
    <Filter label={one}>
      <Combobox
        label={one}
        className="w-52"
        choices={[{ value: 0, label: `All ${many.toLowerCase()}` }, ...choices]}
        value={value}
        onChange={onChange}
      />
    </Filter>
  );
}

export function Audit() {
  const { account, preferences } = useSession();
  const period = usePeriod("all", "audit trail");
  const [params] = useSearchParams();
  const [open, setOpen] = useState<number[]>([]);
  const oldest = params.get("oldest") === "1";
  const about = (name: string) => Number(params.get(name)) || 0;
  const chosen = (id: number) => (id > 0 ? String(id) : null);
  const page = Number(params.get("page") ?? 1);
  const perPage = Number(params.get("per_page") ?? 25);
  const query = useApi<AuditPage>(
    withQuery("/audit", {
      ...period.period,
      advertiser: params.get("advertiser"),
      campaign: params.get("campaign"),
      website: params.get("website"),
      zone: params.get("zone"),
      oldest_first: oldest || undefined,
      page,
      per_page: perPage,
    }),
  );
  return (
    <>
      <PageHead title="Audit trail" actions={<PeriodPicker {...period} all="All dates" />} />
      {account.kind === "manager" && (
        <Toolbar>
              <About
                kind="advertiser"
                from="/advertisers"
                value={about("advertiser")}
                onChange={(id) => period.change({ advertiser: chosen(id), campaign: null })}
              />
              {about("advertiser") > 0 && (
                <About
                  kind="campaign"
                  from={withQuery("/campaigns", { advertiser_id: about("advertiser") })}
                  value={about("campaign")}
                  onChange={(id) => period.change({ campaign: chosen(id) })}
                />
              )}
              <About
                kind="website"
                from="/websites"
                value={about("website")}
                onChange={(id) => period.change({ website: chosen(id), zone: null })}
              />
              {about("website") > 0 && (
                <About
                  kind="zone"
                  from={withQuery("/zones", { website_id: about("website") })}
                  value={about("zone")}
                  onChange={(id) => period.change({ zone: chosen(id) })}
                />
              )}
        </Toolbar>
      )}
      <Card>
        <Loaded query={query}>
          {({ rows, total }) =>
            rows.length === 0 ? (
              <Empty>No entries</Empty>
            ) : (
              <>
                <TableFrame widths={AUDIT_COLUMNS} label="Audit trail">
                  <TableHead
                    columns={AUDIT_COLUMNS}
                    sortable={(key) => key === "at"}
                    sort={{ key: "at", descending: !oldest }}
                    onSort={({ descending }) => period.change({ oldest: descending ? null : "1" })}
                  />
                  <tbody>
                    {rows.map((entry) => {
                      const isOpen = open.includes(entry.id);
                      const { label, tone } = ACTIONS[entry.action];
                      const to = entry.action === "delete" ? undefined : contextPath(entry);
                      const name = `${contextLabel(entry)}: ${entry.name ?? `#${entry.context_id}`}`;
                      return (
                        <Fragment key={entry.id}>
                          <tr className="border-b">
                            <td>
                              <Button
                                variant="ghost"
                                size="icon"
                                aria-label={`Details of ${name}`}
                                aria-expanded={isOpen}
                                onClick={() =>
                                  setOpen(
                                    isOpen ? open.filter((id) => id !== entry.id) : [...open, entry.id],
                                  )
                                }
                              >
                                {isOpen ? <ChevronDown /> : <ChevronRight />}
                              </Button>
                            </td>
                            <td className="h-12 px-3 tabular-nums">
                              {formatDateTime(entry.at, preferences.timezone)}
                            </td>
                            <td className="truncate px-3">{entry.username}</td>
                            <td className="px-3">
                              <Status tone={tone}>{label}</Status>
                            </td>
                            <td className="truncate px-3">
                              {to ? (
                                <Link to={to} className="hover:underline">
                                  {name}
                                </Link>
                              ) : (
                                name
                              )}
                            </td>
                          </tr>
                          {isOpen && (
                            <tr className="border-b">
                              <td colSpan={5} className="pt-1 pb-5 ps-14 pe-3">
                                <Details entry={entry} />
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
                  onChange={(page, perPage) =>
                    period.change({ per_page: String(perPage) }, page)
                  }
                />
              </>
            )
          }
        </Loaded>
      </Card>
    </>
  );
}

export function Events() {
  const [page, setPage] = useState(1);
  const [perPage, setPerPage] = useState(25);
  const query = useApi<EventPage>(withQuery("/events", { page, per_page: perPage }));
  return (
    <>
      <PageHead title="Event log" />
      <Card>
        <Loaded query={query}>
          {({ rows, total }) =>
            rows.length === 0 ? (
              <Empty>No entries</Empty>
            ) : (
              <>
                <ul className="divide-y border-b">
                  {rows.map(({ id, at, kind, details }) => (
                    <li key={id} className="flex flex-wrap items-baseline gap-x-4 gap-y-1 py-3">
                      <time dateTime={at} className="w-32 shrink-0 text-muted-foreground tabular-nums">
                        {formatMoment(at)}
                      </time>
                      <span className="w-44 shrink-0 font-semibold">{kind.replaceAll("_", " ")}</span>
                      <span className="min-w-0 flex-1 basis-64 break-words whitespace-pre-line">
                        {details}
                      </span>
                    </li>
                  ))}
                </ul>
                <Pager
                  page={page}
                  perPage={perPage}
                  total={total}
                  onChange={(page, perPage) => {
                    setPage(page);
                    setPerPage(perPage);
                  }}
                />
              </>
            )
          }
        </Loaded>
      </Card>
    </>
  );
}

const RUNS = { statistics: "Statistics", priority: "Priorities" };

export function Maintenance() {
  const query = useApi<MaintenanceRunView[]>("/maintenance");
  const priorities = useChange(() => api.post("/maintenance/priorities"), {
    done: "The priorities are being recalculated",
  });
  const cache = useChange(() => api.post("/maintenance/cache"), {
    done: "The servers are reloading",
  });
  return (
    <>
      <PageHead
        title="Maintenance"
        actions={
          <>
            <Button busy={priorities.isPending} onClick={() => priorities.mutate(undefined)}>
              Recalculate priorities
            </Button>
            <Button busy={cache.isPending} onClick={() => cache.mutate(undefined)}>
              Rebuild the delivery cache
            </Button>
          </>
        }
      />
      <Loaded query={query}>
        {(runs) => (
          <Card title="Latest runs">
            <DataTable
              label="Runs"
              rows={runs}
              id={(run) => run.id}
              empty="No runs"
              columns={[
                { key: "kind", title: "Type", width: 7, cell: (run) => RUNS[run.kind] },
                { key: "start", title: "Started", width: 10, cell: (run) => formatMoment(run.started_at) },
                { key: "end", title: "Ended", width: 10, cell: (run) => formatMoment(run.ended_at) },
                { key: "until", title: "Updated to", width: 10, cell: (run) => formatMoment(run.updated_to) },
                {
                  key: "result",
                  title: "Result",
                  width: 14,
                  grow: true,
                  cell: (run) =>
                    run.error ? (
                      <span title={run.error} className="block truncate text-destructive">
                        {run.error}
                      </span>
                    ) : (
                      <Status tone={run.ended_at ? "success" : "info"}>
                        {run.ended_at ? "Done" : "Running"}
                      </Status>
                    ),
                },
              ]}
            />
          </Card>
        )}
      </Loaded>
    </>
  );
}

type Found = SearchResult & {
  /** Part of the interface to open it in, if it is not the inventory. */
  section?: "/statistics";
};

export function SearchPage() {
  const { account } = useSession();
  const [params, setParams] = useSearchParams();
  const text = params.get("query") ?? "";
  const kind = params.get("kind");
  const query = useApi<SearchResult[]>(text.trim() ? withQuery("/search", { query: text }) : null);
  const open = useSessionChange(
    ({ kind, id }: Found) => api.put<Current>("/session/object", { kind, id }),
    { to: ({ kind, id, section = "" }) => `${section}${ENTITIES[kind].path}/${id}` },
  );
  const kinds = [...new Set(query.data?.map(({ kind }) => kind))];
  const results = (query.data ?? []).filter((result) => !kind || result.kind === kind);
  return (
    <>
      <PageHead title="Search" />
      <form
        role="search"
        aria-label="Name or id"
        className="mb-7 flex flex-wrap gap-2"
        onSubmit={(event) => {
          event.preventDefault();
          const query = String(new FormData(event.currentTarget).get("query"));
          setParams(kind ? { query, kind } : { query });
        }}
      >
        <Input
          key={text}
          type="search"
          name="query"
          defaultValue={text}
          aria-label="Name or id"
          placeholder="Name or id"
          className="max-w-md flex-[1_1_14rem] lg:hidden"
          autoFocus={!text}
        />
        <Button type="submit" variant="primary" className="lg:hidden">
          Search
        </Button>
        {kinds.length > 1 && (
          <Select
            aria-label="Type"
            value={kind ?? ""}
            onChange={(event) =>
              setParams(event.target.value ? { query: text, kind: event.target.value } : { query: text })
            }
          >
            <option value="">All types</option>
            {kinds.map((kind) => (
              <option key={kind} value={kind}>
                {ENTITIES[kind].many}
              </option>
            ))}
          </Select>
        )}
      </form>
      {text.trim() && (
        <Loaded query={query}>
          {() => (
            <Card>
              {results.length === 0 ? (
                <Empty>Nothing found</Empty>
              ) : (
                <ul className="divide-y border-b">
                  {results.map((result) => (
                    <li key={`${result.kind} ${result.id}`} className="flex min-h-14 items-center gap-4">
                      <button
                        type="button"
                        className="min-w-0 flex-1 py-2 text-start -outline-offset-2 hover:[&_[title]]:underline"
                        onClick={() => open.mutate(result)}
                      >
                        <NameCell
                          id={result.id}
                          name={result.name}
                          notes={[
                            ENTITIES[result.kind].one,
                            result.parent,
                            account.kind === "admin" && result.manager,
                          ]}
                        />
                      </button>
                      {Object.values<string>(KINDS).includes(result.kind) && (
                        <Button
                          size="sm"
                          variant="link"
                          aria-label={`Statistics of ${result.name}`}
                          onClick={() => open.mutate({ ...result, section: "/statistics" })}
                        >
                          Statistics
                        </Button>
                      )}
                    </li>
                  ))}
                </ul>
              )}
              {results.length > 0 && (
                <p className="pt-4 text-[0.8125rem] text-muted-foreground">
                  {results.length === 1 ? "1 result" : `${results.length} results`}
                </p>
              )}
            </Card>
          )}
        </Loaded>
      )}
    </>
  );
}
