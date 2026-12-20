import { ChevronDown, ChevronRight } from "lucide-react";
import { Fragment, lazy, Suspense, useState } from "react";
import { Link, Navigate, useParams, useSearchParams } from "react-router";

import type { ConversionStatus } from "@/api/types/ConversionStatus";
import type { Figures } from "@/api/types/Figures";
import type { Statistics as Data } from "@/api/types/Statistics";
import type { StatisticsColumn } from "@/api/types/StatisticsColumn";
import type { StatisticsRow } from "@/api/types/StatisticsRow";
import { Pager, type Sort, TableFrame, TableHead } from "@/components/data-table";
import { ExportButton } from "@/components/export-button";
import { Kpis } from "@/components/kpis";
import { HideInactive, Toolbar } from "@/components/list";
import { Loaded, Loading, PageHead, type TabItem } from "@/components/page";
import { type Period, periodBefore, PeriodPicker, type Preset, usePeriod } from "@/components/period";
import { Button } from "@/components/ui/button";
import { Card, Empty } from "@/components/ui/card";
import { Choices, Filter, Select } from "@/components/ui/controls";
import { type Params, useApi, withQuery } from "@/lib/api";
import { ENTITIES } from "@/lib/entities";
import { formatCompact, formatFigure, formatMoney, formatNumber, formatPercent, today } from "@/lib/format";
import { STATISTICS_COLUMNS } from "@/lib/labels";
import { useRemembered } from "@/lib/remember";
import { useSession } from "@/lib/session";
import {
  average,
  BELOW,
  inside,
  isActive,
  isOpen,
  metBy,
  type Kind,
  KINDS,
  type Openness,
  OTHER_SIDE,
  sortRows,
  type TimeUnit,
  toggle,
} from "@/lib/tree";
import { cn } from "@/lib/utils";

const Chart = lazy(() => import("@/components/history-chart"));

const TILES: StatisticsColumn[] = ["impressions", "clicks", "ctr", "conversions", "revenue"];

type TotalsProps = { data: Data; filter: Params; period: Period };

/** The sums of a period, and how they differ from those of the same number of days before. */
function Totals({ data, filter, period }: TotalsProps) {
  const { preferences } = useSession();
  const before = periodBefore(period, today(preferences.timezone));
  const previous = useApi<Data>(
    before ? withQuery("/statistics", { ...filter, from: before.from, to: before.to, by: "month" }) : null,
  );
  const columns = TILES.filter((column) => data.columns.includes(column));
  if (columns.length === 0) return null;
  return (
    <Kpis
      before={before ? (before.days === 1 ? "the day before" : `previous ${before.days} days`) : undefined}
      items={columns.map((column) => ({
        title: STATISTICS_COLUMNS[column].long,
        value: formatFigure(column, data.total, preferences.percentage_decimals),
        change: previous.data && {
          now: data.total[column],
          before: previous.data.total[column],
          isRatio: column === "ctr",
        },
      }))}
    />
  );
}

const widthsOf = (title: string, columns: StatisticsColumn[]) => [
  { key: "name", title, width: 18, grow: true },
  ...columns.map((column) => ({
    key: column,
    title: STATISTICS_COLUMNS[column].short,
    width: 7.5,
    end: true,
  })),
];

/** Which status the conversions have that a column counts. */
const COUNTED: Partial<Record<StatisticsColumn, ConversionStatus>> = {
  conversions: "approved",
  pending_conversions: "pending",
};

type CellProps = {
  columns: StatisticsColumn[];
  figures: Figures;
  /** Limits of the conversions that were counted here. */
  conversions?: Params;
};

function FigureCells({ columns, figures, conversions }: CellProps) {
  const { account, preferences } = useSession();
  return columns.map((column) => {
    const text = formatFigure(column, figures, preferences.percentage_decimals);
    const status = COUNTED[column];
    const isLink = status && conversions && figures[column] > 0 && account.kind !== "admin";
    return (
      <td key={column} className="px-3 text-end tabular-nums">
        {isLink ? (
          <Link
            to={withQuery("/statistics/conversions", { ...conversions, status })}
            className="text-primary hover:underline"
          >
            {text}
          </Link>
        ) : (
          text
        )}
      </td>
    );
  });
}

type TreeProps = {
  by: Kind;
  filter: Params;
  rows: StatisticsRow[];
  columns: StatisticsColumn[];
  depth: number;
  sort: Sort;
  isHiding: boolean;
  open: Openness;
  onToggle: (key: string) => void;
  /** Period of the page, kept when going deeper. */
  search: string;
};

function TreeRows(props: TreeProps) {
  const { by, filter, rows, columns, depth, sort, isHiding, open, onToggle, search } = props;
  const { preferences } = useSession();
  const below = BELOW[by];
  const isFirst = depth === 0;
  const shown = sortRows(isHiding ? rows.filter(isActive) : rows, sort);
  return shown.map((row) => {
    // Ads that were requested without a zone, or were in one that has been deleted.
    const isNowhere = Number(row.key) <= 0;
    const key = `${JSON.stringify(filter)} ${by} ${row.key}`;
    const isRowOpen = !!below && !isNowhere && isOpen(open, key);
    const met = metBy(by, Object.entries(filter)).map(([kind, id]) => `&${kind}=${id}`);
    return (
      <Fragment key={row.key}>
        <tr className={cn("border-b", !isFirst && "text-secondary-foreground")}>
          <th scope="row" className={cn("h-12 pe-3 text-start", isFirst ? "font-semibold" : "font-normal")}>
            <div className="flex min-w-0 items-center" style={{ paddingInlineStart: `${depth * 1.5}rem` }}>
              {below && !isNowhere ? (
                <Button
                  variant="ghost"
                  size="icon"
                  className="text-secondary-foreground"
                  aria-label={`${ENTITIES[below].many} of ${row.name}`}
                  aria-expanded={isRowOpen}
                  onClick={() => onToggle(key)}
                >
                  {isRowOpen ? <ChevronDown /> : <ChevronRight />}
                </Button>
              ) : (
                // Where nothing can be opened, names begin at the edge.
                (BELOW[by] || !isFirst) && <span className="w-11 shrink-0" />
              )}
              {isNowhere ? (
                <span className="truncate">{row.name}</span>
              ) : (
                <Link
                  to={`/statistics${ENTITIES[by].path}/${row.key}${search}${met.join("")}`}
                  title={row.name}
                  className="truncate hover:underline"
                >
                  {row.name}
                </Link>
              )}
              {preferences.show_entity_id && !isNowhere && (
                <span className="ms-2 shrink-0 text-[0.8125rem] font-normal text-muted-foreground">
                  ID {row.key}
                </span>
              )}
            </div>
          </th>
          <FigureCells
            columns={columns}
            figures={row}
            conversions={isNowhere ? undefined : { period: "specific", ...filter, [by]: row.key }}
          />
        </tr>
        {isRowOpen && (
          <SubTree {...props} by={below} filter={{ ...filter, [by]: row.key }} depth={depth + 1} />
        )}
      </Fragment>
    );
  });
}

function SubTree(props: Omit<TreeProps, "rows">) {
  const query = useApi<Data>(withQuery("/statistics", { ...props.filter, by: props.by }));
  const message = query.error?.message ?? (query.data ? null : "Loading");
  const isEmpty =
    query.data && (props.isHiding ? !query.data.rows.some(isActive) : query.data.rows.length === 0);
  if (query.data && !isEmpty) return <TreeRows {...props} rows={query.data.rows} />;
  return (
    <tr className="border-b">
      <td
        colSpan={props.columns.length + 1}
        className="h-12 text-muted-foreground"
        style={{ paddingInlineStart: `${props.depth * 1.5 + 2.75}rem` }}
      >
        {message ?? `No ${ENTITIES[props.by].many.toLowerCase()}`}
      </td>
    </tr>
  );
}

type BreakdownProps = { by: Kind; filter?: Params; period: Period; search: string };

function BreakdownTable({ by, filter = {}, period, search }: BreakdownProps) {
  const { preferences } = useSession();
  const all = { ...filter, ...period };
  const query = useApi<Data>(withQuery("/statistics", { ...all, by }));
  const [sort, setSort] = useState<Sort>({ key: "name", descending: false });
  const [isHiding, setHiding] = useRemembered("hide statistics", preferences.hide_inactive);
  const [open, setOpen] = useState<Openness>({ all: false, exceptions: new Set() });
  const [page, setPage] = useState(1);
  const [perPage, setPerPage] = useState(25);
  return (
    <Loaded query={query}>
      {(data) => {
        const widths = widthsOf("Name", data.columns);
        const visible = sortRows(isHiding ? data.rows.filter(isActive) : data.rows, sort);
        const current = Math.min(page, Math.max(1, Math.ceil(visible.length / perPage)));
        return (
          <>
            <Totals data={data} filter={filter} period={period} />
            <Card>
              <div className="flex flex-wrap items-center gap-4 pt-1.5">
                <HideInactive
                  checked={isHiding}
                  onChange={setHiding}
                  hidden={data.rows.length - data.rows.filter(isActive).length}
                />
                {BELOW[by] && (
                  <div className="ms-auto flex gap-2">
                    <Button size="sm" onClick={() => setOpen({ all: true, exceptions: new Set() })}>
                      Expand all
                    </Button>
                    <Button size="sm" onClick={() => setOpen({ all: false, exceptions: new Set() })}>
                      Collapse all
                    </Button>
                  </div>
                )}
              </div>
              {visible.length === 0 ? (
                <Empty>No statistics</Empty>
              ) : (
                <>
                  <TableFrame widths={widths} label={ENTITIES[by].many}>
                    <TableHead
                      columns={widths}
                      sortable={() => true}
                      sort={sort}
                      onSort={(next) =>
                        // Numbers are wanted from the highest first.
                        setSort(
                          next.key !== "name" && next.key !== sort.key
                            ? { ...next, descending: true }
                            : next,
                        )
                      }
                    />
                    <tbody>
                      <TreeRows
                        by={by}
                        filter={all}
                        rows={visible.slice((current - 1) * perPage, current * perPage)}
                        columns={data.columns}
                        depth={0}
                        sort={sort}
                        isHiding={isHiding}
                        open={open}
                        onToggle={(key) => setOpen(toggle(open, key))}
                        search={search}
                      />
                    </tbody>
                    <tfoot>
                      <tr className="border-t-2 border-foreground font-semibold">
                        <th scope="row" className="h-12 pe-3 text-start">
                          Total
                        </th>
                        <FigureCells columns={data.columns} figures={data.total} />
                      </tr>
                    </tfoot>
                  </TableFrame>
                  <Pager
                    page={current}
                    perPage={perPage}
                    total={visible.length}
                    onChange={(page, perPage) => {
                      setPage(page);
                      setPerPage(perPage);
                    }}
                  />
                </>
              )}
            </Card>
          </>
        );
      }}
    </Loaded>
  );
}

type PageProps = { title: string; by: Kind };

/** Everything, from the highest level or from one below it. */
function BreakdownPage({ title, by }: PageProps) {
  const period = usePeriod();
  const [params] = useSearchParams();
  const levels: Kind[] = [];
  for (let level: Kind | undefined = by; level; level = BELOW[level]) levels.push(level);
  const level = levels.find((level) => level === params.get("level")) ?? by;
  return (
    <>
      <PageHead
        title={title}
        actions={
          <>
            <PeriodPicker {...period} />
            <ExportButton path="/statistics/export" params={{ ...period.period, by: level }} />
          </>
        }
      />
      {levels.length > 1 && (
        <Toolbar>
          <Filter label="Level">
            <Select
              className="min-w-40"
              value={level}
              onChange={(event) => period.change({ level: event.target.value })}
            >
              {levels.map((level) => (
                <option key={level} value={level}>
                  {ENTITIES[level].many}
                </option>
              ))}
            </Select>
          </Filter>
        </Toolbar>
      )}
      <BreakdownTable key={level} by={level} period={period.period} search={period.search} />
    </>
  );
}

/** The first page of the statistics is what the account is about. */
export function Statistics() {
  const { account } = useSession();
  const pages: Record<typeof account.kind, PageProps> = {
    admin: { title: "Managers", by: "manager" },
    manager: { title: "Advertisers & campaigns", by: "advertiser" },
    advertiser: { title: "Campaigns", by: "campaign" },
    website: { title: "Zones", by: "zone" },
  };
  return <BreakdownPage key={account.id} {...pages[account.kind]} />;
}

export function InventoryStatistics() {
  const { account } = useSession();
  const title = account.kind === "manager" ? "Websites & zones" : "Website distribution";
  return <BreakdownPage title={title} by="website" />;
}

export function DistributionStatistics() {
  return <BreakdownPage title="Campaign distribution" by="campaign" />;
}

const UNITS: Record<TimeUnit, string> = {
  day: "By day",
  week: "By week",
  month: "By month",
  weekday: "By day of the week",
  hour: "By hour of the day",
};

const PERCENT: ReadonlySet<StatisticsColumn> = new Set(["ctr", "impression_sr", "click_sr"]);
const MONEY: ReadonlySet<StatisticsColumn> = new Set([
  "revenue",
  "basket_value",
  "ecpm",
  "ecpc",
  "ecps",
]);

/** How many measures fit next to each other above the chart. */
const MOST_CHOICES = 7;

type HistoryProps = {
  filter?: Params;
  /** The part of the filter that is in the address. */
  met?: [Kind, string][];
  state: ReturnType<typeof useHistory>;
};

function HistoryTable({ filter = {}, met = [], state }: HistoryProps) {
  const { preferences } = useSession();
  const { by, shown, period, change, page, perPage } = state;
  const query = useApi<Data>(withQuery("/statistics", { ...filter, ...period, by }));
  // The latest days are the interesting ones. Hours and days of the week have their own order.
  const isDated = by === "day" || by === "week" || by === "month";
  const [sort, setSort] = useState<Sort | null>(null);
  const format = (column: StatisticsColumn) => (value: number) => {
    if (PERCENT.has(column)) return formatPercent(value, preferences.percentage_decimals);
    return MONEY.has(column) ? formatMoney(value) : formatNumber(value);
  };
  return (
    <Loaded query={query}>
      {(data) => {
        const column = data.columns.includes(shown) ? shown : (data.columns[0] ?? "impressions");
        const mean = average(data.total, data.rows.length);
        const widths = widthsOf(isDated ? "Date" : by === "hour" ? "Hour" : "Day", data.columns);
        const rows = sort ? sortRows(data.rows, sort) : isDated ? data.rows.toReversed() : data.rows;
        const current = Math.min(page, Math.max(1, Math.ceil(rows.length / perPage)));
        const drill = (row: StatisticsRow) => {
          const target = inside(by, row.key);
          if (!target) return row.name;
          const from = target.from < data.from ? data.from : target.from;
          const to = target.to > data.to ? data.to : target.to;
          const search = new URLSearchParams([
            ["by", target.by],
            ["period", "specific"],
            ["from", from],
            ["to", to],
            ...met,
          ]);
          return (
            <Link to={`?${search}`} className="hover:underline">
              {row.name}
            </Link>
          );
        };
        /** The days of a row that are part of the period, or its hour of all of them. */
        const countedIn = ({ key }: StatisticsRow): Params | undefined => {
          if (by === "weekday") return undefined;
          const days = { period: "specific", ...filter, from: data.from, to: data.to };
          if (by === "hour") return { ...days, hour: key };
          const { from, to } = inside(by, key) ?? { from: key, to: key };
          return { ...days, from: from < data.from ? data.from : from, to: to > data.to ? data.to : to };
        };
        return (
          <>
            <Totals data={data} filter={filter} period={period} />
            <Card
              title={`${STATISTICS_COLUMNS[column].long} ${UNITS[by].toLowerCase()}`}
              actions={
                data.columns.length > MOST_CHOICES ? (
                  <Select
                    aria-label="Shown in the chart"
                    value={column}
                    onChange={(event) => change({ show: event.target.value }, page)}
                  >
                    {data.columns.map((column) => (
                      <option key={column} value={column}>
                        {STATISTICS_COLUMNS[column].long}
                      </option>
                    ))}
                  </Select>
                ) : (
                  <Choices
                    label="Shown in the chart"
                    value={column}
                    onChange={(show) => change({ show }, page)}
                    choices={data.columns.map((column) => [column, STATISTICS_COLUMNS[column].short])}
                  />
                )
              }
            >
              <Suspense fallback={<Loading />}>
                <Chart
                  label={STATISTICS_COLUMNS[column].long}
                  points={data.rows.map((row) => ({ name: row.name, value: row[column] }))}
                  average={mean[column]}
                  format={format(column)}
                  formatTick={(value) =>
                    PERCENT.has(column) ? formatPercent(value, 1) : formatCompact(value)
                  }
                />
              </Suspense>
            </Card>
            <Card>
              <TableFrame widths={widths} label="History">
                <TableHead
                  columns={widths}
                  sortable={() => true}
                  sort={sort ?? { key: "name", descending: isDated }}
                  onSort={setSort}
                />
                <tbody>
                  {rows.slice((current - 1) * perPage, current * perPage).map((row) => (
                    <tr key={row.key} className="border-b">
                      <th scope="row" className="h-11 pe-3 text-start font-normal tabular-nums">
                        {drill(row)}
                      </th>
                      <FigureCells columns={data.columns} figures={row} conversions={countedIn(row)} />
                    </tr>
                  ))}
                </tbody>
                <tfoot className="border-t-2 border-foreground font-semibold">
                  <tr>
                    <th scope="row" className="h-11 pe-3 text-start">
                      Total
                    </th>
                    <FigureCells columns={data.columns} figures={data.total} />
                  </tr>
                  <tr className="border-t">
                    <th scope="row" className="h-11 pe-3 text-start">
                      Average
                    </th>
                    <FigureCells columns={data.columns} figures={mean} />
                  </tr>
                </tfoot>
              </TableFrame>
              <Pager
                page={current}
                perPage={perPage}
                total={rows.length}
                sizes={[15, 30, 60, 120]}
                onChange={(page, perPage) => change({ per_page: String(perPage) }, page)}
              />
            </Card>
          </>
        );
      }}
    </Loaded>
  );
}

function useHistory(initial: Preset = "this_month") {
  const period = usePeriod(initial);
  const [params] = useSearchParams();
  const unit = params.get("by") as TimeUnit | null;
  return {
    ...period,
    by: unit && unit in UNITS ? unit : ("day" as TimeUnit),
    shown: (params.get("show") ?? "impressions") as StatisticsColumn,
    page: Number(params.get("page")) || 1,
    perPage: Number(params.get("per_page")) || 15,
  };
}

function UnitFilter({ state }: { state: ReturnType<typeof useHistory> }) {
  return (
    <Toolbar>
      <Filter label="Breakdown">
        <Select
          className="min-w-40"
          value={state.by}
          onChange={(event) => state.change({ by: event.target.value })}
        >
          {Object.entries(UNITS).map(([unit, text]) => (
            <option key={unit} value={unit}>
              {text}
            </option>
          ))}
        </Select>
      </Filter>
    </Toolbar>
  );
}

export function GlobalHistory() {
  const { account } = useSession();
  const state = useHistory();
  const isGlobal = account.kind === "admin" || account.kind === "manager";
  return (
    <>
      <PageHead
        title={isGlobal ? "Global history" : "History"}
        actions={
          <>
            <PeriodPicker {...state} />
            <ExportButton path="/statistics/export" params={{ ...state.period, by: state.by }} />
          </>
        }
      />
      <UnitFilter state={state} />
      <HistoryTable state={state} />
    </>
  );
}

const isAbout = ({ path }: Data, kind: string, id: unknown) =>
  path.some((object) => object.kind === kind && String(object.id) === String(id));

/**
 * Statistics of one object: over time, of what is below it, and of where it met the other side.
 * With something of the other side in the address, all of it is about the two together.
 */
export function ObjectStatistics() {
  const { account } = useSession();
  const { kinds = "", id = "", view = "history" } = useParams();
  const [params] = useSearchParams();
  const kind = KINDS[kinds];
  const state = useHistory();
  const met = kind ? metBy(kind, params) : [];
  const filter: Params = kind ? { [kind]: id, ...Object.fromEntries(met) } : {};
  const head = useApi<Data>(
    kind ? withQuery("/statistics", { ...filter, ...state.period, by: state.by }) : null,
    {
      // The title and the window to choose days stay while another period of the same objects loads.
      placeholderData: (before) =>
        before && Object.entries(filter).every(([kind, id]) => isAbout(before, kind, id)) ? before : undefined,
    },
  );
  if (!kind) return <Navigate to="/statistics" replace />;
  const below = BELOW[kind];
  const other = OTHER_SIDE[kind];
  const path = `/statistics/${kinds}/${id}`;
  const search = state.search + met.map(([kind, id]) => `&${kind}=${id}`).join("");
  const tabs: (TabItem | false | undefined)[] = [
    { title: "History", to: `${path}${search}` },
    below && { title: ENTITIES[below].many, to: `${path}/breakdown${search}` },
    other &&
      met.length === 0 && {
      title: other === "website" ? "Website distribution" : "Campaign distribution",
      to: `${path}/distribution${search}`,
    },
  ];
  const by = view === "breakdown" ? below : view === "distribution" ? other : undefined;
  const isOwn =
    account.kind === "manager" ||
    (account.kind === "advertiser" && (kind === "campaign" || kind === "banner")) ||
    (account.kind === "website" && kind === "zone");
  return (
    <Loaded isPage query={head}>
      {({ path: crumbs }) => (
        <>
          <PageHead
            title={crumbs.find((crumb) => crumb.kind === kind)?.name ?? ENTITIES[kind].one}
            crumbs={crumbs.flatMap(({ kind: other, id, name }) =>
              met.some(([kind]) => kind === other)
                ? { kind: other as Kind, name, to: `/statistics${ENTITIES[other as Kind].path}/${id}${state.search}` }
                : [],
            )}
            kind={kind}
            id={Number(id)}
            tabs={tabs}
            actions={
              <>
                <PeriodPicker {...state} />
                {isOwn && (
                  <Button asChild>
                    <Link
                      to={`${ENTITIES[kind].path}/${id}${
                        kind === "campaign" && account.kind !== "manager" ? "/banners" : ""
                      }`}
                    >
                      Properties
                    </Link>
                  </Button>
                )}
                <ExportButton path="/statistics/export" params={{ ...filter, ...state.period, by: by ?? state.by }} />
              </>
            }
          />
          {by ? (
            <BreakdownTable
              key={`${path} ${by}`}
              by={by}
              filter={filter}
              period={state.period}
              search={search}
            />
          ) : (
            <>
              <UnitFilter state={state} />
              <HistoryTable key={path} filter={filter} met={met} state={state} />
            </>
          )}
        </>
      )}
    </Loaded>
  );
}
