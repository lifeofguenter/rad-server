import { render, screen, within } from "@testing-library/react";
import { userEvent } from "@testing-library/user-event";
import type { ReactNode } from "react";
import { createMemoryRouter, RouterProvider } from "react-router";
import { describe, expect, test, vi } from "vitest";

import type { Current } from "@/api/types/Current";
import { Loaded, PageHead } from "@/components/page";
import { ApiError } from "@/lib/api";
import { SessionProvider } from "@/lib/session";
import { MANAGER } from "@/test/app";

function show(ui: ReactNode, path: string, session: Current = MANAGER) {
  const router = createMemoryRouter([{ path: "*", element: <SessionProvider current={session}>{ui}</SessionProvider> }], {
    initialEntries: [path],
  });
  const { unmount } = render(<RouterProvider router={router} />);
  return { user: userEvent.setup(), router, unmount };
}

const WITH_IDS: Current = { ...MANAGER, preferences: { ...MANAGER.preferences, show_entity_id: true } };

const crumbs = () =>
  within(screen.getByRole("navigation", { name: "Breadcrumbs" }))
    .getAllByRole("listitem")
    .map(({ textContent }) => textContent);

describe("the head of a page", () => {
  test("names the page in the title of the window", () => {
    show(<PageHead title="Zones" kind="zone" />, "/zones");
    expect(document.title).toBe("Zones - reoxide Ad Server");
    expect(screen.getByRole("heading", { level: 1, name: "Zones" })).toBeVisible();
    // The list of zones is the page itself.
    expect(crumbs()).toEqual(["Inventory"]);
  });

  test("shows the way to an object, and the others of its kind", async () => {
    const { user, router } = show(
      <PageHead
        title="Winter jackets"
        kind="campaign"
        id={7}
        crumbs={[
          { kind: "advertiser", name: "Alpine Outfitters", to: "/advertisers/1/campaigns" },
          {
            kind: "campaign",
            name: "Winter jackets",
            siblings: [
              { name: "Winter jackets", to: "/campaigns/7" },
              { name: "Ski boots", to: "/campaigns/8" },
            ],
          },
        ]}
        tabs={[
          { title: "Properties", to: "/campaigns/7" },
          false,
          { title: "Banners", to: "/campaigns/7/banners", end: false },
        ]}
        actions={<button type="button">Copy</button>}
      />,
      "/campaigns/7",
      WITH_IDS,
    );
    expect(crumbs()).toEqual(["Inventory", "/Advertisers", "/Alpine Outfitters", "/Campaigns"]);
    const way = screen.getByRole("navigation", { name: "Breadcrumbs" });
    expect(within(way).getByRole("link", { name: "Advertisers" })).toHaveAttribute("href", "/advertisers");
    expect(within(way).getByRole("link", { name: "Campaigns" })).toHaveAttribute("href", "/campaigns");
    expect(screen.getByRole("heading", { level: 1 })).toHaveTextContent("Winter jacketsID 7");
    expect(screen.getByRole("button", { name: "Copy" })).toBeVisible();

    const tabs = screen.getByRole("navigation", { name: "Winter jackets" });
    expect(within(tabs).getAllByRole("link").map(({ textContent }) => textContent)).toEqual(["Properties", "Banners"]);
    expect(within(tabs).getByRole("link", { name: "Properties" })).toHaveAttribute("aria-current", "page");

    await user.click(screen.getByRole("button", { name: "Instead of Winter jackets" }));
    await user.click(await screen.findByRole("menuitem", { name: "Ski boots" }));
    expect(router.state.location.pathname).toBe("/campaigns/8");
  });

  test("names steps that have no list of their own without a link", () => {
    const website: Current = {
      ...MANAGER,
      account: { id: 4, kind: "website", name: "Daily News", entity_id: 1, has_other_accounts: false },
      permissions: ["zone_invocation"],
    };
    show(
      <PageHead title="Top" kind="zone" crumbs={[{ kind: "website", name: "Daily News" }]} tabs={[{ title: "Zone", to: "/zones/1" }]} />,
      "/zones/1",
      website,
    );
    expect(crumbs()).toEqual(["Inventory", "/Websites", "/Daily News", "/Zones"]);
    const way = screen.getByRole("navigation", { name: "Breadcrumbs" });
    expect(within(way).getAllByRole("link").map(({ textContent }) => textContent)).toEqual(["Inventory", "Zones"]);
    // One tab is no choice.
    expect(screen.queryByRole("navigation", { name: "Top" })).not.toBeInTheDocument();
    expect(screen.queryByText("ID", { exact: false })).not.toBeInTheDocument();
  });

  test("of a page outside the menu has no way to it", () => {
    show(<PageHead title="Search" />, "/search");
    expect(screen.queryByRole("navigation", { name: "Breadcrumbs" })).not.toBeInTheDocument();
  });
});

describe("what is loaded", () => {
  const failed = (status: number, message: string) => ({
    data: undefined,
    error: new ApiError(status, { message, fields: {} }),
    refetch: vi.fn(),
  });

  test("is shown once it is there, and a sign of loading until then", () => {
    const { unmount } = show(
      <Loaded query={{ data: undefined, error: null, refetch: () => {} }}>{() => <p>Zones</p>}</Loaded>,
      "/zones",
    );
    expect(screen.getByRole("status")).toHaveTextContent("Loading");
    unmount();
    show(<Loaded query={{ data: ["Top"], error: null, refetch: () => {} }}>{(zones) => <p>{zones[0]}</p>}</Loaded>, "/zones");
    expect(screen.getByText("Top")).toBeVisible();
  });

  test("that is not there or not allowed is the title of the page", () => {
    const { unmount } = show(
      <Loaded query={failed(404, "Not found")} isPage>
        {() => null}
      </Loaded>,
      "/zones/9",
    );
    expect(screen.getByRole("heading", { level: 1, name: "Page not found" })).toBeVisible();
    expect(screen.getByRole("alert")).toHaveTextContent("Not found");
    expect(screen.queryByRole("button", { name: "Try again" })).not.toBeInTheDocument();
    unmount();
    show(
      <Loaded query={failed(403, "You do not have access to this")} isPage>
        {() => null}
      </Loaded>,
      "/zones/9",
    );
    expect(screen.getByRole("heading", { level: 1, name: "No access" })).toBeVisible();
  });

  test("that failed for the server can be tried again", async () => {
    const down = failed(503, "Try again later");
    const { user, unmount } = show(
      <Loaded query={down} isPage>
        {() => null}
      </Loaded>,
      "/zones/9",
    );
    expect(screen.getByRole("heading", { level: 1, name: "Error" })).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Try again" }));
    expect(down.refetch).toHaveBeenCalledTimes(1);
    unmount();
    const away = failed(0, "The server cannot be reached");
    show(<Loaded query={away}>{() => null}</Loaded>, "/zones/9");
    expect(screen.queryByRole("heading")).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Try again" }));
    expect(away.refetch).toHaveBeenCalledTimes(1);
  });
});
