import { screen, waitFor, within } from "@testing-library/react";
import { describe, expect, test } from "vitest";

import type { LinkableWebsite } from "@/api/types/LinkableWebsite";
import type { LinkableZone } from "@/api/types/LinkableZone";
import { answer, CAMPAIGN, MANAGER, open } from "@/test/app";

const zone = (id: number, name: string, more: Partial<LinkableZone> = {}): LinkableZone => ({
  id,
  name,
  kind: "banner",
  width: 468,
  height: 60,
  linked: false,
  fits: true,
  impressions: 0,
  clicks: 0,
  conversions: 0,
  ecpm: 0,
  ...more,
});

const WEBSITES: LinkableWebsite[] = [
  {
    id: 5,
    name: "Daily News",
    zones: [
      zone(1, "Top", { linked: true, impressions: 1000, clicks: 25, conversions: 2, ecpm: 4.5 }),
      zone(2, "Side", { fits: false, width: null, height: null }),
    ],
  },
  { id: 6, name: "Evening News", zones: [zone(3, "Bottom")] },
];

const CAMPAIGN_PAGE = { "GET /session": MANAGER, "GET /campaigns/7": CAMPAIGN, "GET /campaigns": [CAMPAIGN] };

/** Something that happens when the test says so. */
function later<T>() {
  let finish: (value: T) => void = () => {};
  const promise = new Promise<T>((resolve) => (finish = resolve));
  return { promise, finish };
}

/** The zones in the table, from top to bottom. */
const zones = () =>
  within(screen.getByRole("table", { name: "Zones" }))
    .queryAllByRole("link")
    .map(({ textContent }) => textContent);

describe("zones of a campaign", () => {
  test("are linked one by one or a website at a time, and saved together", async () => {
    const first = later<object>();
    let websites = WEBSITES;
    const sent = answer({
      ...CAMPAIGN_PAGE,
      "GET /campaigns/7/zones": () => websites,
      "PUT /campaigns/7/zones": async ({ body }) => {
        const { link, unlink } = body as { link: number[]; unlink: number[] };
        if (unlink.length > 0) await first.promise;
        websites = websites.map((website) => ({
          ...website,
          zones: website.zones.map((zone) => ({
            ...zone,
            linked: link.includes(zone.id) || (zone.linked && !unlink.includes(zone.id)),
          })),
        }));
        return { linked: link.length, unlinked: unlink.length };
      },
    });
    const { user } = open("/campaigns/7/zones");
    const daily = await screen.findByRole("checkbox", { name: "Daily News" });
    const evening = screen.getByRole("checkbox", { name: "Evening News" });
    const top = screen.getByRole("checkbox", { name: "Top" });
    const side = screen.getByRole("checkbox", { name: "Side" });
    const bottom = screen.getByRole("checkbox", { name: "Bottom" });
    const save = screen.getByRole("button", { name: "Save changes" });
    expect(daily).toBePartiallyChecked();
    expect(evening).not.toBeChecked();
    expect(evening).not.toBePartiallyChecked();
    expect(save).toBeDisabled();
    expect(screen.queryByRole("button", { name: "Cancel" })).not.toBeInTheDocument();

    await user.click(side);
    expect(daily).toBeChecked();
    expect(daily).not.toBePartiallyChecked();
    expect(save).toBeEnabled();
    await user.click(side);
    expect(save).toBeDisabled();

    await user.click(evening);
    expect(bottom).toBeChecked();
    await user.click(top);
    expect(daily).not.toBeChecked();
    await user.click(save);
    await waitFor(() => expect(save).toBeDisabled());
    // Unlinked again while the first change is on its way.
    await user.click(bottom);
    first.finish({});
    expect(await screen.findByText("Saved")).toBeVisible();
    await waitFor(() => expect(save).toBeEnabled());
    expect(top).not.toBeChecked();
    expect(bottom).not.toBeChecked();
    await user.click(side);
    await user.click(save);
    await waitFor(() => expect(screen.queryByRole("button", { name: "Cancel" })).not.toBeInTheDocument());
    await waitFor(() => expect(save).toBeDisabled());
    expect(side).toBeChecked();
    expect(bottom).not.toBeChecked();
    expect(sent.filter(({ method }) => method === "PUT").map(({ body }) => body)).toEqual([
      { link: [3], unlink: [1] },
      { link: [2], unlink: [3] },
    ]);
  });

  test("changes can be cancelled", async () => {
    const sent = answer({ ...CAMPAIGN_PAGE, "GET /campaigns/7/zones": WEBSITES });
    const { user } = open("/campaigns/7/zones");
    const top = await screen.findByRole("checkbox", { name: "Top" });
    await user.click(top);
    expect(top).not.toBeChecked();
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(top).toBeChecked();
    expect(screen.getByRole("button", { name: "Save changes" })).toBeDisabled();
    expect(sent.some(({ method }) => method === "PUT")).toBe(false);
  });

  test("are found by name, id and website, and by whether they are linked", async () => {
    answer({ ...CAMPAIGN_PAGE, "GET /campaigns/7/zones": WEBSITES });
    const { user } = open("/campaigns/7/zones");
    const top = within(await screen.findByRole("row", { name: /Top/ }));
    expect(top.getByRole("link", { name: "Top" })).toHaveAttribute("href", "/zones/1");
    expect(top.getAllByRole("cell").map(({ textContent }) => textContent)).toEqual([
      "Top",
      "468 x 60",
      "1,000",
      "25",
      "2.50%",
      "2",
      "4.50",
    ]);
    const side = within(screen.getByRole("row", { name: /Side/ }));
    expect(side.getByText("No banner fits")).toBeVisible();
    expect(side.getAllByRole("cell").map(({ textContent }) => textContent)).toEqual([
      "SideNo banner fits",
      "Any size",
      "0",
      "0",
      "0.00%",
      "0",
      "0.00",
    ]);
    expect(screen.getByRole("link", { name: "Daily News" })).toHaveAttribute("href", "/websites/5/zones");
    expect(top.queryByText("No banner fits")).not.toBeInTheDocument();

    const shown = screen.getByRole("combobox", { name: "Zones" });
    await user.selectOptions(shown, "Linked zones");
    expect(zones()).toEqual(["Daily News", "Top"]);
    await user.selectOptions(shown, "Available zones");
    expect(zones()).toEqual(["Daily News", "Side", "Evening News", "Bottom"]);
    await user.selectOptions(shown, "All zones");

    const search = screen.getByRole("searchbox", { name: "Search" });
    await user.type(search, "Evening");
    expect(zones()).toEqual(["Evening News", "Bottom"]);
    await user.clear(search);
    await user.type(search, " 2 ");
    expect(zones()).toEqual(["Daily News", "Side"]);
    await user.clear(search);
    await user.type(search, "bott");
    expect(zones()).toEqual(["Evening News", "Bottom"]);
    await user.type(search, "om of the page");
    expect(screen.getByText("No matching zones")).toBeVisible();
    expect(screen.queryByRole("table", { name: "Zones" })).not.toBeInTheDocument();
  });
});
