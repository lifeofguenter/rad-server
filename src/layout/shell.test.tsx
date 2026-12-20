import { screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, test, vi } from "vitest";

import type { Current } from "@/api/types/Current";
import type { Dashboard } from "@/api/types/Dashboard";
import { answer, MANAGER, open, refusal } from "@/test/app";

const NOTHING: Dashboard = {
  days: [],
  previous_impressions: 0,
  previous_clicks: 0,
  has_campaigns: false,
  campaigns: [],
  changes: [],
};

/** What the pages of these tests ask for. */
const PAGES = { "GET /zones": [], "GET /dashboard": NOTHING };

type Answers = Parameters<typeof answer>[0];

/** Opens the list of zones, once it has loaded. */
async function openZones(session: Current = MANAGER, more: Answers = {}) {
  const sent = answer({ "GET /session": session, ...PAGES, ...more });
  const opened = open("/zones");
  await screen.findByText("No zones");
  return { ...opened, sent };
}

/** Opens the menu of the user. */
async function userMenu({ user }: ReturnType<typeof open>) {
  await user.click(screen.getByRole("button", { name: "MA maria" }));
  return within(await screen.findByRole("menu"));
}

afterEach(() => document.documentElement.classList.remove("dark"));

describe("the band at the top", () => {
  test("has the logo, or the name the product was given instead", async () => {
    const { unmount } = await openZones();
    expect(screen.getByRole("img", { name: "reoxide Ad Server" })).toBeVisible();
    unmount();
    await openZones({ ...MANAGER, features: { ...MANAGER.features, name: "Northern Ads" } });
    expect(screen.getByRole("link", { name: "Northern Ads" })).toHaveAttribute("href", "/");
    expect(screen.queryByRole("img", { name: "reoxide Ad Server" })).not.toBeInTheDocument();
  });

  test("marks the section of the page", async () => {
    await openZones();
    const main = screen.getByRole("navigation", { name: "Main" });
    expect(within(main).getByRole("link", { name: "Inventory" })).toHaveAttribute("aria-current", "page");
    expect(within(main).getByRole("link", { name: "Statistics" })).not.toHaveAttribute("aria-current");
  });

  test("searches everything, and keeps the words in the box", async () => {
    const { user, router, sent } = await openZones(MANAGER, { "GET /search": [] });
    const box = screen.getByRole("searchbox", { name: "Search everything" });
    await user.type(box, "   {Enter}");
    expect(router.state.location.pathname).toBe("/zones");
    await user.clear(box);
    await user.type(box, " winter jackets {Enter}");
    await waitFor(() => expect(router.state.location.pathname).toBe("/search"));
    expect(router.state.location.search).toBe("?query=winter+jackets");
    expect(await screen.findByText("Nothing found")).toBeVisible();
    expect(sent.at(-1)?.path).toBe("/search?query=winter+jackets");
    expect(screen.getByRole("searchbox", { name: "Search everything" })).toHaveValue("winter jackets");
    expect(screen.getByRole("link", { name: "Search" })).toHaveAttribute("href", "/search");
  });

  test("lets somebody choose the theme, which stays chosen", async () => {
    const opened = await openZones();
    let menu = await userMenu(opened);
    expect(menu.getByText("maria")).toBeVisible();
    const themes = within(menu.getByRole("group", { name: "Theme" }));
    expect(themes.getByRole("button", { name: "System" })).toHaveAttribute("aria-pressed", "true");
    await opened.user.click(themes.getByRole("button", { name: "Dark" }));
    expect(document.documentElement).toHaveClass("dark");
    expect(localStorage.getItem("theme")).toBe("dark");
    expect(themes.getByRole("button", { name: "Dark" })).toHaveAttribute("aria-pressed", "true");
    await opened.user.click(themes.getByRole("button", { name: "Light" }));
    expect(document.documentElement).not.toHaveClass("dark");
    await opened.user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("menu")).not.toBeInTheDocument());
    menu = await userMenu(opened);
    expect(menu.getByRole("button", { name: "Light" })).toHaveAttribute("aria-pressed", "true");
  });

  test("leads to the preferences of the user, and to support where there is some", async () => {
    const first = await openZones();
    let menu = await userMenu(first);
    expect(menu.queryByRole("menuitem", { name: "Support" })).not.toBeInTheDocument();
    await first.user.click(menu.getByRole("menuitem", { name: "User preferences" }));
    expect(await screen.findByRole("heading", { level: 1, name: "Name" })).toBeVisible();
    expect(first.router.state.location.pathname).toBe("/me");
    first.unmount();

    const support = "https://support.example/ads";
    menu = await userMenu(await openZones({ ...MANAGER, features: { ...MANAGER.features, support_url: support } }));
    const link = menu.getByRole("menuitem", { name: "Support" });
    expect(link).toHaveAttribute("href", support);
    expect(link).toHaveAttribute("target", "_blank");
    expect(link).toHaveAttribute("rel", "noopener noreferrer");
  });
});

describe("logging out", () => {
  test("shows the login page and forgets what was looked at", async () => {
    let session: Current | null = MANAGER;
    sessionStorage.setItem("view sort Zones", '{"key":"name","descending":true}');
    const opened = await openZones(MANAGER, {
      "GET /session": () => session ?? refusal(401, "Please log in"),
      "DELETE /session": () => {
        session = null;
        return { url: null };
      },
    });
    await opened.user.click((await userMenu(opened)).getByRole("menuitem", { name: "Log out" }));
    expect(await screen.findByRole("button", { name: "Log in" })).toBeVisible();
    expect(sessionStorage.getItem("view sort Zones")).toBeNull();
    expect(opened.sent.filter(({ method }) => method === "DELETE")).toHaveLength(1);
  });

  test("leads to where the manager of the account wants people to go", async () => {
    const assign = vi.fn();
    vi.spyOn(window, "location", "get").mockReturnValue({ ...window.location, assign });
    const opened = await openZones(MANAGER, { "DELETE /session": { url: "https://northern.example/bye" } });
    await opened.user.click((await userMenu(opened)).getByRole("menuitem", { name: "Log out" }));
    await waitFor(() => expect(assign).toHaveBeenCalledWith("https://northern.example/bye"));
  });

  test("that fails says why, and nothing changes", async () => {
    const opened = await openZones(MANAGER, { "DELETE /session": refusal(409, "Try again in a moment") });
    await opened.user.click((await userMenu(opened)).getByRole("menuitem", { name: "Log out" }));
    expect(await screen.findByText("Try again in a moment")).toBeVisible();
    expect(screen.getByRole("main")).toHaveTextContent("No zones");
  });
});

describe("the account", () => {
  const OTHERS = [
    { id: 9, kind: "manager", name: "Southern Media" },
    { id: 12, kind: "advertiser", name: "Alpine Outfitters" },
  ] as const;
  const SWITCHING: Current = { ...MANAGER, account: { ...MANAGER.account, has_other_accounts: true } };

  test("is only named where there is no other one", async () => {
    await openZones();
    expect(screen.getByText("Northern Media")).toBeVisible();
    expect(screen.queryByRole("button", { name: /^Working as/ })).not.toBeInTheDocument();
  });

  test("is changed to one that is found by the server, and the first page of that one is shown", async () => {
    let session = SWITCHING;
    const { user, router, sent } = await openZones(SWITCHING, {
      "GET /session": () => session,
      "GET /session/accounts": ({ path }) => (path.includes("query=south") ? [OTHERS[0]] : OTHERS),
      "PUT /session/account": () => {
        session = { ...SWITCHING, account: { ...OTHERS[0], entity_id: 3, has_other_accounts: true } };
        return session;
      },
    });
    await user.click(screen.getByRole("button", { name: "Working as: Northern Media" }));
    const list = within(await screen.findByRole("listbox"));
    await waitFor(() =>
      expect(list.getAllByRole("option").map(({ textContent }) => textContent)).toEqual([
        "Northern Media",
        "Southern Media",
        "Alpine Outfitters",
      ]),
    );
    expect(screen.getByRole("group", { name: "Advertiser" })).toHaveTextContent("Alpine Outfitters");
    await user.type(screen.getByPlaceholderText("Search"), "south");
    await waitFor(() => expect(screen.getAllByRole("option")).toHaveLength(2));
    await user.click(screen.getByRole("option", { name: "Southern Media" }));
    expect(await screen.findByRole("button", { name: "Working as: Southern Media" })).toBeVisible();
    expect(router.state.location.pathname).toBe("/");
    expect(await screen.findByText("No campaigns")).toBeVisible();
    expect(sent.find(({ method }) => method === "PUT")?.body).toEqual({ account_id: 9 });
    expect(sent.map(({ path }) => path)).toContain("/session/accounts?query=south");
    // The new account lists the others too.
    const change = sent.findIndex(({ method }) => method === "PUT");
    await waitFor(() =>
      expect(sent.slice(change).some(({ path, account }) => path === "/session/accounts" && account === null)).toBe(
        true,
      ),
    );
  });

  test("that cannot be changed to says why", async () => {
    const { user, router } = await openZones(SWITCHING, {
      "GET /session/accounts": [SWITCHING.account, OTHERS[0]],
      "PUT /session/account": refusal(403, "You do not have access to this"),
    });
    await user.click(screen.getByRole("button", { name: "Working as: Northern Media" }));
    await waitFor(() => expect(screen.getAllByRole("option")).toHaveLength(2));
    await user.click(screen.getByRole("option", { name: "Southern Media" }));
    expect(await screen.findByText("You do not have access to this")).toBeVisible();
    expect(router.state.location.pathname).toBe("/zones");
    expect(screen.getByRole("button", { name: "Working as: Northern Media" })).toBeVisible();
  });
});

describe("the menu on small screens", () => {
  test("opens over the page with the pages of the section, and closes on the next page", async () => {
    answer({ "GET /session": MANAGER, ...PAGES });
    const { user, router } = open("/advertisers");
    await screen.findByText("No advertisers");
    const button = screen.getByRole("button", { name: "Menu" });
    expect(button).toHaveAttribute("aria-expanded", "false");
    await user.click(button);
    expect(button).toHaveAttribute("aria-expanded", "true");
    const menu = within(screen.getByRole("navigation", { name: "Menu" }));
    expect(menu.getByRole("link", { name: "Inventory" })).toHaveAttribute("aria-current", "page");
    expect(menu.getByRole("link", { name: "Statistics" })).not.toHaveAttribute("aria-current");
    // Only the pages of this section are listed.
    expect(menu.queryByRole("link", { name: "Global history" })).not.toBeInTheDocument();
    expect(menu.getByRole("link", { name: "Advertisers" })).toHaveAttribute("aria-current", "page");
    expect(screen.getByRole("main").parentElement).toHaveClass("max-lg:hidden");
    await user.click(menu.getByRole("link", { name: "Zones" }));
    await waitFor(() => expect(router.state.location.pathname).toBe("/zones"));
    expect(screen.queryByRole("navigation", { name: "Menu" })).not.toBeInTheDocument();
    expect(button).toHaveAttribute("aria-expanded", "false");
    await screen.findByText("No zones");
    await user.click(button);
    await user.click(button);
    expect(screen.queryByRole("navigation", { name: "Menu" })).not.toBeInTheDocument();
  });
});

describe("the sidebar", () => {
  test("lists the pages of the section, and the pages below the current one", async () => {
    answer({ "GET /session": MANAGER });
    open("/me");
    const side = within(await screen.findByRole("navigation", { name: "Preferences" }));
    expect(side.getByRole("link", { name: "User preferences" })).not.toHaveAttribute("aria-current");
    expect(side.getByRole("link", { name: "Name" })).toHaveAttribute("aria-current", "page");
    expect(side.getByRole("link", { name: "Account preferences" })).toHaveAttribute("href", "/preferences/banners");
    expect(side.queryByRole("link", { name: "Timezone" })).not.toBeInTheDocument();
    expect(screen.getByRole("heading", { level: 1, name: "Name" })).toBeVisible();
  });

  test("can be collapsed, and stays so on the next visit", async () => {
    const first = await openZones();
    const aside = screen.getByRole("complementary", { name: "Inventory" });
    expect(within(aside).getByRole("navigation", { name: "Inventory" })).toBeVisible();
    await first.user.click(within(aside).getByRole("button", { name: "Collapse sidebar" }));
    expect(within(aside).queryByRole("navigation")).not.toBeInTheDocument();
    expect(localStorage.getItem("sidebar")).toBe("collapsed");
    first.unmount();

    const second = await openZones();
    const expand = screen.getByRole("button", { name: "Expand sidebar" });
    expect(expand).toHaveAttribute("aria-expanded", "false");
    await second.user.click(expand);
    expect(screen.getByRole("navigation", { name: "Inventory" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Collapse sidebar" })).toHaveAttribute("aria-expanded", "true");
    expect(localStorage.getItem("sidebar")).toBe("open");
  });

  test("is not there for a section without pages", async () => {
    answer({ "GET /session": MANAGER, ...PAGES });
    open("/");
    expect(await screen.findByText("No campaigns")).toBeVisible();
    expect(screen.getByRole("heading", { level: 1, name: "Home" })).toBeVisible();
    expect(screen.queryByRole("complementary")).not.toBeInTheDocument();
  });
});
