import { ChevronLeft, ChevronRight, Triangle } from "lucide-react";
import { type ReactNode, useCallback, useState } from "react";

import { Button } from "@/components/ui/button";
import { Empty } from "@/components/ui/card";
import { Checkbox, Select } from "@/components/ui/controls";
import { countOf, type EntityKind } from "@/lib/entities";
import { useRemembered } from "@/lib/remember";
import { cn } from "@/lib/utils";

export type Column<T> = {
  key: string;
  title: string;
  /** In rem. The least a growing column gets. */
  width: number;
  /** Takes the room that is left. At least one column should. */
  grow?: boolean;
  end?: boolean;
  /** Value to sort by. Columns without one cannot be sorted. */
  sort?: (row: T) => string | number;
  cell: (row: T) => ReactNode;
  /** Title for screen readers only. */
  isTitleHidden?: boolean;
  /** Is left out if the table would be wider than its place. */
  isOptional?: boolean;
};

export type Sort = { key: string; descending: boolean };

type HeadProps = {
  columns: Pick<Column<never>, "key" | "title" | "end" | "isTitleHidden">[];
  /** Nothing can be sorted without these. */
  sortable?: (key: string) => boolean;
  sort?: Sort | null;
  onSort?: (sort: Sort) => void;
  before?: ReactNode;
};

/** Headers keep their width: the arrow always takes its room, shown or not. */
export function TableHead({ columns, sortable, sort, onSort, before }: HeadProps) {
  return (
    <thead className="border-b text-xs text-muted-foreground">
      <tr>
        {before}
        {columns.map(({ key, title, end, isTitleHidden }) => {
          const isSorted = sort?.key === key;
          const order = sort?.descending ? "descending" : "ascending";
          return (
            <th
              key={key}
              scope="col"
              aria-sort={isSorted ? order : undefined}
              className={cn("h-11 px-3 font-semibold whitespace-nowrap first:ps-0", end ? "text-end" : "text-start")}
            >
              {sortable?.(key) ? (
                <button
                  type="button"
                  className={cn(
                    "inline-flex h-11 items-center gap-1.5 -outline-offset-2 hover:text-foreground",
                    isSorted && "text-foreground",
                    end && "flex-row-reverse",
                  )}
                  onClick={() => onSort?.({ key, descending: isSorted && !sort.descending })}
                >
                  {title}
                  <Triangle
                    aria-hidden
                    className={cn("size-2 fill-current", !isSorted && "invisible", sort?.descending && "rotate-180")}
                  />
                </button>
              ) : (
                <span className={cn(isTitleHidden && "sr-only")}>{title}</span>
              )}
            </th>
          );
        })}
      </tr>
    </thead>
  );
}

/** Column widths are fixed before there is any content, so the table never moves. */
export function TableFrame({
  widths,
  label,
  children,
}: {
  widths: { key: string; width: number; grow?: boolean }[];
  label: string;
  children: ReactNode;
}) {
  const total = widths.reduce((sum, { width }) => sum + width, 0);
  const [isScrolling, setScrolling] = useState(false);
  // Watches the frame while it is shown: React hands over the element, and calls what this
  // returns once it is gone.
  const frame = useCallback((element: HTMLDivElement) => {
    const observer = new ResizeObserver(() =>
      setScrolling(element.scrollWidth > element.clientWidth),
    );
    observer.observe(element);
    return () => observer.disconnect();
  }, []);
  // Hidden titles are placed by their nearest positioned parent, and would widen the page
  // without one. What can be scrolled can be reached by keyboard.
  const scrolling = isScrolling && ({ tabIndex: 0, role: "group", "aria-label": label } as const);
  return (
    <div ref={frame} {...scrolling} className="relative overflow-x-auto -outline-offset-2">
      <table
        aria-label={label}
        className="w-full table-fixed border-collapse"
        style={{ minWidth: `${total}rem` }}
      >
        <colgroup>
          {widths.map(({ key, width, grow }) => (
            <col key={key} style={grow ? undefined : { width: `${width}rem` }} />
          ))}
        </colgroup>
        {children}
      </table>
    </div>
  );
}

type PagerProps = {
  page: number;
  perPage: number;
  total: number;
  onChange: (page: number, perPage: number) => void;
  sizes?: number[];
};

export function Pager(props: PagerProps) {
  const { perPage, total, onChange, sizes = [10, 25, 50, 100] } = props;
  const pages = Math.max(1, Math.ceil(total / perPage));
  // The server shows the last page too if there are not as many any more.
  const page = Math.min(props.page, pages);
  if (total <= Math.min(...sizes)) return null;
  return (
    <div className="ms-auto flex w-fit flex-wrap items-center gap-x-6 gap-y-2 py-2.5 text-[0.8125rem] text-muted-foreground">
      <label className="flex items-center gap-2">
        Items per page
        <Select
          className="h-9 w-20"
          value={perPage}
          onChange={(event) => onChange(1, Number(event.target.value))}
        >
          {sizes.map((size) => (
            <option key={size}>{size}</option>
          ))}
        </Select>
      </label>
      <nav aria-label="Pages" className="flex items-center gap-2 tabular-nums">
        <Button size="icon" className="size-9" aria-label="Previous" disabled={page <= 1} onClick={() => onChange(page - 1, perPage)}>
          <ChevronLeft />
        </Button>
        <span aria-live="polite">
          {page} / {pages}
        </span>
        <Button size="icon" className="size-9" aria-label="Next" disabled={page >= pages} onClick={() => onChange(page + 1, perPage)}>
          <ChevronRight />
        </Button>
      </nav>
    </div>
  );
}

type Selection = {
  ids: number[];
  onChange: (ids: number[]) => void;
  /** What can be done with the selected rows that are in the list. */
  actions: (ids: number[]) => ReactNode;
};

type TableProps<T> = {
  label: string;
  /** What the rows are, to say how many there are. */
  kind?: EntityKind;
  rows: T[];
  columns: Column<T>[];
  id: (row: T) => number;
  name?: (row: T) => string;
  selection?: Selection;
  initialSort?: Sort;
  empty: ReactNode;
};

const compare = (a: string | number, b: string | number) =>
  typeof a === "number" && typeof b === "number"
    ? a - b
    : String(a).localeCompare(String(b), "en", { numeric: true, sensitivity: "base" });

/** The columns that fit into this many rem. Optional ones make room for the others, the last first. */
export function fitting<T extends { width: number; isOptional?: boolean }>(columns: T[], room: number | null): T[] {
  const shown = [...columns];
  while (room && shown.reduce((sum, { width }) => sum + width, 0) > room) {
    const last = shown.findLastIndex(({ isOptional }) => isOptional);
    if (last < 0) break;
    shown.splice(last, 1);
  }
  return shown;
}

/** The width of an element in rem, and what to give it as its `ref`. */
function useRoom() {
  const [room, setRoom] = useState<number | null>(null);
  const measure = useCallback((element: HTMLDivElement) => {
    const update = () =>
      setRoom(element.clientWidth / parseFloat(getComputedStyle(document.documentElement).fontSize));
    update();
    const observer = new ResizeObserver(update);
    observer.observe(element);
    return () => observer.disconnect();
  }, []);
  return [room, measure] as const;
}

const SELECTION = { key: "selection", width: 2.25 };

export function DataTable<T>(props: TableProps<T>) {
  const { label, kind, rows, id, name, selection, initialSort, empty } = props;
  const [room, measure] = useRoom();
  const [sort, setSort] = useRemembered<Sort | null>(`sort ${label}`, initialSort ?? null);
  const [page, setPage] = useState(1);
  const [perPage, setPerPage] = useState(25);
  if (rows.length === 0) return <Empty>{empty}</Empty>;

  const columns = fitting(props.columns, room && selection ? room - SELECTION.width : room);
  const value = props.columns.find((column) => column.key === sort?.key)?.sort;
  const sorted = value
    ? rows.toSorted((a, b) => compare(value(a), value(b)) * (sort?.descending ? -1 : 1))
    : rows;
  // Deleting the last row of the last page leads to the one before.
  const current = Math.min(page, Math.max(1, Math.ceil(rows.length / perPage)));
  const shown = sorted.slice((current - 1) * perPage, current * perPage);
  const ids = rows.map(id);
  const chosen = selection?.ids.filter((id) => ids.includes(id)) ?? [];
  const widths = selection ? [SELECTION, ...columns] : columns;
  return (
    <div ref={measure}>
      <TableFrame widths={widths} label={label}>
        <TableHead
          columns={columns}
          sortable={(key) => columns.some((column) => column.key === key && column.sort)}
          sort={sort}
          onSort={setSort}
          before={
            selection && (
              <th scope="col" className="text-start">
                <Checkbox
                  className="block"
                  aria-label={`Select all ${label.toLowerCase()}`}
                  checked={chosen.length === rows.length}
                  ref={(box) => {
                    if (box) box.indeterminate = chosen.length > 0 && chosen.length < rows.length;
                  }}
                  onChange={(event) => selection.onChange(event.target.checked ? ids : [])}
                />
              </th>
            )
          }
        />
        <tbody>
          {shown.map((row) => (
            <tr key={id(row)} className="border-b">
              {selection && (
                <td>
                  <Checkbox
                    className="block"
                    aria-label={name?.(row) ?? String(id(row))}
                    checked={chosen.includes(id(row))}
                    onChange={(event) =>
                      selection.onChange(
                        event.target.checked
                          ? [...chosen, id(row)]
                          : chosen.filter((other) => other !== id(row)),
                      )
                    }
                  />
                </td>
              )}
              {columns.map((column) => (
                <td
                  key={column.key}
                  className={cn("h-14 px-3 py-1.5 tabular-nums first:ps-0", column.end && "text-end")}
                >
                  {column.cell(row)}
                </td>
              ))}
            </tr>
          ))}
        </tbody>
      </TableFrame>
      <div
        className={cn(
          "flex min-h-14 flex-wrap items-center justify-between gap-x-6 bg-background",
          chosen.length > 0 && "sticky bottom-0 z-10 border-t",
        )}
      >
        {selection && chosen.length > 0 ? (
          <div role="group" aria-label="Selection" className="flex flex-wrap items-center gap-2 py-2">
            <span className="me-2 font-semibold tabular-nums">{chosen.length} selected</span>
            {selection.actions(chosen)}
            <Button size="sm" variant="ghost" onClick={() => selection.onChange([])}>
              Cancel
            </Button>
          </div>
        ) : (
          kind && <p className="text-[0.8125rem] text-muted-foreground">{countOf(rows.length, kind)}</p>
        )}
        <Pager
          page={current}
          perPage={perPage}
          total={rows.length}
          onChange={(page, perPage) => {
            setPage(page);
            setPerPage(perPage);
          }}
        />
      </div>
    </div>
  );
}
