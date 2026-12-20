import { ChevronDown, LoaderCircle } from "lucide-react";
import { type ReactNode, useEffect } from "react";
import { Link, NavLink, useLocation } from "react-router";

import { Button } from "@/components/ui/button";
import { Notice } from "@/components/ui/card";
import { Menu, MenuLink } from "@/components/ui/overlay";
import { currentSection, menu } from "@/layout/menu";
import type { ApiError } from "@/lib/api";
import { ENTITIES, type EntityKind } from "@/lib/entities";
import { useSession } from "@/lib/session";
import { cn } from "@/lib/utils";

type Step = {
  name: string;
  to?: string;
  /** Others of the same kind, to change to. */
  siblings?: { name: string; to: string }[];
};

export type CrumbItem = Step & { kind: EntityKind };

export type TabItem = { title: string; to: string; end?: boolean };

type Props = {
  title: string;
  kind?: EntityKind;
  /** Id of the object the page is about. */
  id?: number;
  crumbs?: CrumbItem[];
  tabs?: (TabItem | false | null | undefined)[];
  actions?: ReactNode;
};

/** Where one is: the way here, the title, and the pages about the same object. */
export function PageHead({ title, kind, id, crumbs = [], tabs = [], actions }: Props) {
  const session = useSession();
  const { features, preferences } = session;
  const { pathname } = useLocation();
  const section = currentSection(menu(session), pathname);
  useEffect(() => {
    document.title = `${title} - ${features.name}`;
  }, [title, features.name]);
  const shown = tabs.filter((tab) => !!tab);
  /** The list with everything of a kind, if this account has one in this section. */
  const listOf = (kind: EntityKind): Step => {
    const { many, path } = ENTITIES[kind];
    return { name: many, to: section?.items.find(({ to }) => to === path)?.to };
  };
  const steps: Step[] = section ? [{ name: section.title, to: section.to }] : [];
  // The title says where the way ends.
  const last = crumbs.at(-1);
  const own = last?.kind === kind && last?.name === title ? last : undefined;
  for (const crumb of crumbs) steps.push(listOf(crumb.kind), ...(crumb === own ? [] : [crumb]));
  if (kind && !own) steps.push(listOf(kind));
  const way = steps.filter(({ name }, index) => name !== title || index < steps.length - 1);
  const siblings = own?.siblings ?? [];
  return (
    <header className="mb-7">
          {way.length > 0 && (
            <nav aria-label="Breadcrumbs" className="mb-1.5">
              <ol className="flex flex-wrap items-center text-[0.8125rem] text-muted-foreground">
                {way.map(({ name, to }, index) => (
                  <li key={index} className="inline-flex min-h-6 max-w-full items-center">
                    {index > 0 && (
                      <span aria-hidden className="px-1.5">
                        /
                      </span>
                    )}
                    {to ? (
                      <Link to={to} className="truncate hover:text-foreground hover:underline">
                        {name}
                      </Link>
                    ) : (
                      <span className="truncate">{name}</span>
                    )}
                  </li>
                ))}
              </ol>
            </nav>
          )}
      <div className="flex flex-wrap items-end justify-between gap-x-8 gap-y-3">
        <div className="flex min-w-0 max-w-full items-start gap-1">
          <h1 className="min-w-0 font-display text-[2.125rem] leading-10 font-extrabold tracking-[-0.02em] break-words max-sm:text-[1.625rem] max-sm:leading-8">
            {title}
            {id !== undefined && preferences.show_entity_id && (
              <span className="ms-3 font-sans text-[0.8125rem] font-normal tracking-normal text-muted-foreground">
                ID {id}
              </span>
            )}
          </h1>
          {siblings.length > 1 && (
            <Menu
              align="start"
              trigger={
                <Button
                  variant="ghost"
                  size="icon"
                  className="size-10 shrink-0 text-muted-foreground max-sm:size-8"
                  aria-label={`Instead of ${title}`}
                >
                  <ChevronDown />
                </Button>
              }
            >
              {siblings.map(({ name, to }) => (
                <MenuLink key={to} to={to}>
                  {name}
                </MenuLink>
              ))}
            </Menu>
          )}
        </div>
        {actions && <div className="flex flex-wrap items-center gap-x-4 gap-y-2">{actions}</div>}
      </div>
      {shown.length > 1 && (
        <nav aria-label={title} className="mt-4 flex gap-x-6 overflow-x-auto border-b">
          {shown.map((tab) => (
            <NavLink
              key={tab.to}
              to={tab.to}
              end={tab.end ?? true}
              className={({ isActive }) =>
                cn(
                  "inline-flex min-h-11 items-center whitespace-nowrap -outline-offset-2",
                  isActive
                    ? "font-semibold shadow-[inset_0_-2px_0_var(--primary)]"
                    : "text-secondary-foreground hover:text-foreground",
                )
              }
            >
              {tab.title}
            </NavLink>
          ))}
        </nav>
      )}
    </header>
  );
}

export function Loading() {
  return (
    <div role="status" className="grid place-items-center py-16 text-muted-foreground">
      <LoaderCircle className="size-6 animate-spin" aria-hidden />
      <span className="sr-only">Loading</span>
    </div>
  );
}

type QueryState<T> = { data: T | undefined; error: ApiError | null; refetch: () => unknown };

type LoadedProps<T> = {
  query: QueryState<T>;
  /** The title of the page is part of what is loaded. */
  isPage?: boolean;
  children: (data: T) => ReactNode;
};

/** Shows what was loaded, or why it could not be. */
export function Loaded<T>({ query, isPage, children }: LoadedProps<T>) {
  if (query.data !== undefined) return children(query.data);
  if (!query.error) return <Loading />;
  const { status, message } = query.error;
  const title = status === 404 ? "Page not found" : status === 403 ? "No access" : "Error";
  return (
    <>
      {isPage && <PageHead title={title} />}
      <Notice kind="error">
        <p>{message}</p>
        {(status === 0 || status >= 500) && (
          <Button size="sm" className="mt-2" onClick={() => void query.refetch()}>
            Try again
          </Button>
        )}
      </Notice>
    </>
  );
}
