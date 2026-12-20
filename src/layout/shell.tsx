import {
  CircleQuestionMark,
  LogOut,
  Menu as MenuIcon,
  Monitor,
  Moon,
  PanelLeftClose,
  PanelLeftOpen,
  Search,
  SlidersHorizontal,
  Sun,
  X,
} from "lucide-react";
import { useState } from "react";
import { Link, Outlet, useLocation, useNavigate } from "react-router";

import type { AccountChoice } from "@/api/types/AccountChoice";
import type { Current } from "@/api/types/Current";
import { Logo } from "@/components/logo";
import { Button } from "@/components/ui/button";
import { Combobox } from "@/components/ui/combobox";
import { Input } from "@/components/ui/controls";
import { Menu, MenuItem, MenuLine, MenuLink } from "@/components/ui/overlay";
import { currentItem, currentSection, menu, type Section } from "@/layout/menu";
import { api, useApi, withQuery } from "@/lib/api";
import { ACCOUNT_KINDS, PRODUCT } from "@/lib/labels";
import { useLogOut, useSession, useSessionChange } from "@/lib/session";
import { setTheme, type Theme, useTheme } from "@/lib/theme";
import { cn } from "@/lib/utils";

const THEMES = [
  { theme: "light", title: "Light", icon: Sun },
  { theme: "dark", title: "Dark", icon: Moon },
  { theme: "system", title: "System", icon: Monitor },
] as const;

export function ThemeSwitch() {
  const current = useTheme();
  return (
    <div role="group" aria-label="Theme" className="flex gap-0.5">
      {THEMES.map(({ theme, title, icon: Icon }) => (
        <Button
          key={theme}
          variant="ghost"
          size="icon-sm"
          aria-label={title}
          title={title}
          aria-pressed={current === theme}
          className={cn(current === theme && "bg-foreground/12")}
          onClick={() => setTheme(theme satisfies Theme)}
        >
          <Icon />
        </Button>
      ))}
    </div>
  );
}

/** What is in the band at the top is as high as the band. */
const IN_BAND = "h-14 rounded-none border-0 -outline-offset-2";

const SEARCH = "/search";

/** Where there is no room for it, a link leads to the one on the page. */
function SearchBox() {
  const navigate = useNavigate();
  const { pathname, search } = useLocation();
  const text = (pathname === SEARCH && new URLSearchParams(search).get("query")) || "";
  return (
    <form
      role="search"
      className="relative mx-2 hidden w-52 shrink-0 self-center lg:block 2xl:w-64"
      onSubmit={(event) => {
        event.preventDefault();
        const query = String(new FormData(event.currentTarget).get("query")).trim();
        if (query) void navigate(withQuery(SEARCH, { query }));
      }}
    >
      <Search
        aria-hidden
        className="pointer-events-none absolute start-3 top-1/2 size-4 -translate-y-1/2 text-muted-foreground"
      />
      <Input
        key={text}
        type="search"
        name="query"
        defaultValue={text}
        aria-label="Search everything"
        placeholder="Search everything"
        className="h-9 ps-9"
      />
    </form>
  );
}

function AccountSwitch() {
  const { account } = useSession();
  const [search, setSearch] = useState("");
  const { data = [] } = useApi<AccountChoice[]>(
    account.has_other_accounts ? withQuery("/session/accounts", { query: search }) : null,
  );
  const change = useSessionChange(
    (id: number) => api.put<Current>("/session/account", { account_id: id }),
    { to: () => "/" },
  );
  const own = { id: account.id, kind: account.kind, name: account.name };
  const accounts = data.some(({ id }) => id === account.id) ? data : [own, ...data];
  const before = <span className="font-normal text-secondary-foreground">Working as</span>;
  if (!account.has_other_accounts) {
    return (
      <div className="flex min-h-14 min-w-0 items-center gap-2 px-4">
        {before}
        <b className="truncate font-semibold">{account.name}</b>
      </div>
    );
  }
  return (
    <Combobox
      label="Working as"
      className={cn(IN_BAND, "w-auto max-w-80 min-w-0 shrink justify-start bg-transparent px-4 font-semibold hover:bg-foreground/8")}
      before={before}
      value={account.id}
      onChange={(id) => change.mutate(id)}
      onSearch={setSearch}
      choices={accounts.map(({ id, kind, name }) => ({
        value: id,
        label: name,
        group: ACCOUNT_KINDS[kind],
      }))}
    />
  );
}

function UserMenu() {
  const { user, features } = useSession();
  const logOut = useLogOut();
  const initials = user.username.slice(0, 2).toUpperCase();
  return (
    <Menu
      trigger={
        <Button
          variant="ghost"
          size="icon"
          aria-label={`${initials} ${user.username}`}
          className="mx-2 self-center bg-brand text-[0.8125rem] text-head hover:bg-foreground lg:me-5"
        >
          {initials}
        </Button>
      }
    >
      <div className="max-w-72 truncate px-3 py-2 font-semibold">{user.username}</div>
      <div className="flex items-center justify-between py-1 ps-3 pe-1">
        Theme
        <ThemeSwitch />
      </div>
      <MenuLine />
      <MenuLink to="/me">
        <SlidersHorizontal />
        User preferences
      </MenuLink>
      {features.support_url && (
        <MenuItem asChild>
          <a href={features.support_url} target="_blank" rel="noopener noreferrer">
            <CircleQuestionMark />
            Support
          </a>
        </MenuItem>
      )}
      <MenuLine />
      <MenuItem onSelect={logOut}>
        <LogOut />
        Log out
      </MenuItem>
    </Menu>
  );
}

/** The pages of a section, in groups. */
function SideMenu({ section, path }: { section: Section; path: string }) {
  const active = currentItem(section.items, path);
  const entry = "flex min-h-11 items-center rounded-sm px-3 -outline-offset-2";
  const other = "text-secondary-foreground hover:bg-foreground/8 hover:text-foreground";
  return (
    <ul className="flex flex-col gap-0.5">
      {section.items.map((item, index) => {
        const child = item === active && item.children && currentItem(item.children, path);
        return (
          <li key={item.to} className={cn(item.isFirst && index > 0 && "mt-4")}>
            <Link
              to={item.children?.[0]?.to ?? item.to}
              aria-current={item === active && !child ? "page" : undefined}
              className={cn(
                entry,
                item === active
                  ? "bg-card font-semibold shadow-[inset_3px_0_0_var(--primary)]"
                  : other,
              )}
            >
              {item.title}
            </Link>
            {item === active && item.children && (
              <ul className="my-1 ms-3 border-s">
                {item.children.map((page) => (
                  <li key={page.to}>
                    <Link
                      to={page.to}
                      aria-current={page === child ? "page" : undefined}
                      className={cn(entry, "min-h-9", page === child ? "font-semibold" : other)}
                    >
                      {page.title}
                    </Link>
                  </li>
                ))}
              </ul>
            )}
          </li>
        );
      })}
    </ul>
  );
}

export function Shell() {
  const session = useSession();
  const { pathname } = useLocation();
  const [isOpen, setOpen] = useState(false);
  const [isCollapsed, setCollapsed] = useState(() => localStorage.getItem("sidebar") === "collapsed");
  const [last, setLast] = useState(pathname);
  if (last !== pathname) {
    setLast(pathname);
    setOpen(false);
  }
  const sections = menu(session);
  const section = currentSection(sections, pathname);
  const { features } = session;
  const hasSide = !!section && section.items.length > 0;
  const collapse = (collapsed: boolean) => {
    setCollapsed(collapsed);
    localStorage.setItem("sidebar", collapsed ? "collapsed" : "open");
  };
  return (
    <>
      <a
        href="#main"
        className="sr-only z-50 rounded-sm bg-card px-4 py-2 focus:not-sr-only focus:fixed focus:top-2 focus:left-2"
      >
        Skip to content
      </a>
      {/* Dark in both themes. */}
      <header className="dark flex flex-wrap items-stretch bg-head text-foreground">
        <Button
          variant="ghost"
          className={cn(IN_BAND, "w-14 px-0 lg:hidden [&_svg]:size-5")}
          aria-label="Menu"
          aria-expanded={isOpen}
          onClick={() => setOpen(!isOpen)}
        >
          {isOpen ? <X /> : <MenuIcon />}
        </Button>
        <Link to="/" className="flex min-h-14 shrink-0 items-center -outline-offset-2 lg:px-6">
          {features.name === PRODUCT ? (
            <Logo className="h-6.5 max-sm:h-6" />
          ) : (
            <span className="max-w-60 truncate font-display text-lg font-extrabold text-brand max-sm:max-w-44">
              {features.name}
            </span>
          )}
        </Link>
        {/* All in one row needs 1440 pixels. Below that the sections have one of their own. */}
        <nav
          aria-label="Main"
          className="hidden flex-wrap max-[90rem]:order-last max-[90rem]:w-full max-[90rem]:px-2 lg:flex"
        >
          {sections.map((item) => (
            <Link
              key={item.to}
              to={item.to}
              aria-current={item === section ? "page" : undefined}
              className={cn(
                "flex min-h-14 items-center px-4 -outline-offset-2 max-[90rem]:min-h-11",
                item === section
                  ? "font-semibold shadow-[inset_0_-3px_0_var(--primary)]"
                  : "font-medium text-secondary-foreground hover:text-foreground",
              )}
            >
              {item.title}
            </Link>
          ))}
        </nav>
        {/* With large text these move to the next row, together and before the name is cut off. */}
        <div className="contents lg:flex lg:min-w-0 lg:flex-1 lg:basis-144">
          <div className="flex min-w-0 flex-1 justify-end max-lg:order-last max-lg:w-full max-lg:flex-none max-lg:justify-start max-lg:border-t">
            <AccountSwitch />
          </div>
          <div className="flex max-lg:ms-auto">
            <SearchBox />
            <Button
              variant="ghost"
              aria-label="Search"
              title="Search"
              className={cn(IN_BAND, "w-12 px-0 lg:hidden [&_svg]:size-5")}
              asChild
            >
              <Link to={SEARCH}>
                <Search />
              </Link>
            </Button>
            <UserMenu />
          </div>
        </div>
      </header>
      {isOpen && (
        <nav aria-label="Menu" className="flex flex-col gap-1 p-4 lg:hidden">
          {sections.map((item) => (
            <div key={item.to}>
              <Link
                to={item.to}
                aria-current={item.to === pathname ? "page" : undefined}
                className="flex min-h-11 items-center px-3 font-display text-lg font-bold"
              >
                {item.title}
              </Link>
              {item === section && <SideMenu section={item} path={pathname} />}
            </div>
          ))}
        </nav>
      )}
      <div className={cn("flex items-start", isOpen && "max-lg:hidden")}>
        {hasSide && (
          <aside
            aria-label={section.title}
            className={cn("hidden shrink-0 py-7 ps-6 lg:block", isCollapsed ? "pe-0" : "w-64 pe-4")}
          >
            <div className="flex items-center justify-between pb-1">
              {!isCollapsed && (
                <span aria-hidden className="px-3 text-xs font-semibold text-muted-foreground">
                  {section.title}
                </span>
              )}
              <Button
                variant="ghost"
                size="icon-sm"
                className="text-muted-foreground"
                aria-label={isCollapsed ? "Expand sidebar" : "Collapse sidebar"}
                title={isCollapsed ? "Expand sidebar" : "Collapse sidebar"}
                aria-expanded={!isCollapsed}
                onClick={() => collapse(!isCollapsed)}
              >
                {isCollapsed ? <PanelLeftOpen /> : <PanelLeftClose />}
              </Button>
            </div>
            {!isCollapsed && (
              <nav aria-label={section.title}>
                <SideMenu section={section} path={pathname} />
              </nav>
            )}
          </aside>
        )}
        <main
          id="main"
          tabIndex={-1}
          className="min-w-0 flex-1 px-4 pt-6 pb-12 outline-none sm:px-6 lg:pt-8 lg:pe-10"
        >
          <Outlet />
        </main>
      </div>
    </>
  );
}
