import { useQueryClient } from "@tanstack/react-query";
import { Plus, Trash2 } from "lucide-react";
import { Fragment, type ReactNode, useState } from "react";
import { Link } from "react-router";

import type { Column } from "@/components/data-table";
import { Button } from "@/components/ui/button";
import { Checkbox, Choices, Filter, Input } from "@/components/ui/controls";
import { useConfirm } from "@/components/ui/overlay";
import { api, ApiError, refresh, useChange } from "@/lib/api";
import { countOf, ENTITIES, type EntityKind } from "@/lib/entities";
import { formatNumber } from "@/lib/format";
import { useRemembered } from "@/lib/remember";
import { useSession } from "@/lib/session";

type NameProps = {
  id: number;
  name: string;
  to?: string;
  /** Below the name, in small print. */
  notes?: ReactNode[];
};

export function NameCell({ id, name, to, notes = [] }: NameProps) {
  const { preferences } = useSession();
  const shown = [...notes, preferences.show_entity_id && `ID ${id}`].filter(Boolean);
  return (
    <div className="min-w-0">
      <div className="truncate text-[0.9375rem] font-semibold">
        {to ? (
          <Link to={to} title={name} className="-outline-offset-2 hover:underline">
            {name}
          </Link>
        ) : (
          <span title={name}>{name}</span>
        )}
      </div>
      {shown.length > 0 && (
        <div className="truncate text-[0.8125rem] text-muted-foreground">
          {shown.map((note, index) => (
            <Fragment key={index}>
              {index > 0 && " · "}
              {note}
            </Fragment>
          ))}
        </div>
      )}
    </div>
  );
}

type CountProps = {
  count: number;
  /** Such as "banners". Next to the number, or for screen readers only in a column that says it. */
  unit: ReactNode;
  to: string;
};

/** Leads from a row to what belongs to it. */
export function CountLink({ count, unit, to }: CountProps) {
  return (
    <Link
      to={to}
      className="underline decoration-input underline-offset-3 -outline-offset-2 hover:text-foreground hover:decoration-foreground"
    >
      {formatNumber(count)} {unit}
    </Link>
  );
}

type CountColumn<T> = {
  title: string;
  width: number;
  of: (row: T) => number;
  /** For one and for several. */
  units: [string, string];
  /** Nothing is linked for those who may not go there. */
  to: (row: T) => string | false;
};

/** A column with how many things belong to a row. */
export function countColumn<T>({ title, width, of, units, to }: CountColumn<T>): Column<T> {
  return {
    key: title,
    title,
    width,
    end: true,
    sort: of,
    cell: (row) => {
      const path = to(row);
      const unit = <span className="sr-only">{units[of(row) === 1 ? 0 : 1]}</span>;
      return path ? <CountLink count={of(row)} unit={unit} to={path} /> : formatNumber(of(row));
    },
  };
}

/** Passes on what went wrong, unless the object is simply not there any more. */
export function unlessGone(error: unknown) {
  if (!(error instanceof ApiError && error.status === 404)) throw error;
}

/** Deletes one or several objects after asking. */
export function useRemove(kind: EntityKind, onRemoved?: () => void) {
  const confirm = useConfirm();
  const { one, path } = ENTITIES[kind];
  const client = useQueryClient();
  const remove = useChange(
    async (ids: number[]) => {
      try {
        for (const id of ids) await api.delete(`${path}/${id}`).catch(unlessGone);
      } catch (error) {
        // Some of them may be gone already.
        void refresh(client);
        throw error;
      }
    },
    { done: "Deleted", onSuccess: onRemoved },
  );
  return async (ids: number[], detail?: ReactNode) => {
    const what = ids.length === 1 ? one.toLowerCase() : countOf(ids.length, kind);
    if (await confirm({ title: `Delete ${what}?`, detail, action: "Delete" })) remove.mutate(ids);
  };
}

export function DeleteButton({ onClick }: { onClick: () => void }) {
  return (
    <Button size="sm" onClick={onClick}>
      <Trash2 className="text-destructive" />
      Delete
    </Button>
  );
}

/** What can be added to a list, next to the title of its page. */
export function AddLink({ kind, to }: { kind: EntityKind; to: string }) {
  return (
    <Button variant="primary" asChild>
      <Link to={to}>
        <Plus aria-hidden />
        Add {ENTITIES[kind].one.toLowerCase()}
      </Link>
    </Button>
  );
}

/** Filters above a list. */
export function Toolbar({ children }: { children: ReactNode }) {
  return <div className="mb-7 flex flex-wrap items-end gap-x-4 gap-y-3">{children}</div>;
}

type SearchProps = { value: string; onChange: (text: string) => void; placeholder?: string };

export function SearchFilter({ value, onChange, placeholder = "Search" }: SearchProps) {
  return (
    <Filter label="Search" className="max-w-80 flex-[1_1_14rem]">
      <Input
        type="search"
        placeholder={placeholder}
        value={value}
        onChange={(event) => onChange(event.target.value)}
      />
    </Filter>
  );
}

type States<T> = {
  names: Record<string, string>;
  /** Those that are not hidden from somebody who hides inactive items. */
  active: string[];
  of: (row: T) => string;
};

/** Finds rows by name, id and state. Which state is shown is remembered for the next visit. */
export function useListFilter<T extends { id: number; name: string }>(kind: EntityKind, states?: States<T>) {
  const { preferences } = useSession();
  const [search, setSearch] = useState("");
  // Several states can be shown together.
  const active = states?.active.join("+") ?? "";
  const [state, setState] = useRemembered(`state of ${kind}`, preferences.hide_inactive ? active : "all");
  const isIn = (state: string, row: T) => !!states && state.split("+").includes(states.of(row));
  const text = search.trim().toLowerCase();
  return {
    apply: (rows: T[]) =>
      rows.filter(
        (row) =>
          (!states || state === "all" || isIn(state, row)) &&
          (row.name.toLowerCase().includes(text) || String(row.id) === text),
      ),
    /** More filters can come first. */
    toolbar: (rows: T[], more?: ReactNode) => {
      if (rows.length === 0 && !more) return null;
      const { names = {} } = states ?? {};
      const together = active.includes("+") && (preferences.hide_inactive || state === active);
      const choices = [...(together ? [active] : []), ...Object.keys(names)]
        .map((name) => ({
          name,
          text: name.split("+").map((name) => names[name]).join(" & "),
          count: rows.filter((row) => isIn(name, row)).length,
        }))
        .filter(({ name, count }) => count > 0 || name === state);
      return (
        <Toolbar>
          {more}
          <SearchFilter value={search} onChange={setSearch} placeholder="Name or ID" />
          {states && (
            <Choices
              label="Status"
              className="lg:ms-auto"
              value={state}
              onChange={setState}
              choices={[
                ["all", `All ${rows.length}`],
                ...choices.map(({ name, text, count }) => [name, `${text} ${count}`] as const),
              ]}
            />
          )}
        </Toolbar>
      );
    },
  };
}

type ToggleProps = { checked: boolean; onChange: (checked: boolean) => void; hidden: number };

export function HideInactive({ checked, onChange, hidden }: ToggleProps) {
  return (
    <label className="flex min-h-11 items-center gap-2">
      <Checkbox checked={checked} onChange={(event) => onChange(event.target.checked)} />
      Hide inactive
      {checked && hidden > 0 && <span className="text-muted-foreground">({hidden} hidden)</span>}
    </label>
  );
}
