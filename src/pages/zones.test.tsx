import { screen, waitFor, within } from "@testing-library/react";
import { describe, expect, test, vi } from "vitest";

import type { Current } from "@/api/types/Current";
import type { ProbableBanner } from "@/api/types/ProbableBanner";
import type { ZoneBanner } from "@/api/types/ZoneBanner";
import type { ZoneCampaign } from "@/api/types/ZoneCampaign";
import type { ZoneItem } from "@/api/types/ZoneItem";
import type { ZoneView } from "@/api/types/ZoneView";
import { api } from "@/lib/api";
import { answer, MANAGER, open, refusal } from "@/test/app";

const ZONE: ZoneView = {
  id: 1,
  website_id: 5,
  website: "Daily News",
  form: { name: "Top", description: "", kind: "banner", width: 468, height: 60, comments: "" },
  advanced: {
    chain_zone_id: null,
    show_capped_without_cookie: false,
    prepend: "",
    append: "",
    append_always: false,
    total_cap: 0,
    session_cap: 0,
    block_seconds: 0,
  },
};

const item = (id: number, name: string, more: Partial<ZoneItem> = {}): ZoneItem => ({
  id,
  website_id: 5,
  website: "Daily News",
  name,
  description: "",
  kind: "banner",
  width: 468,
  height: 60,
  banners: 0,
  updated_at: "2026-12-01T10:00:00Z",
  ...more,
});

/** A website that can see its zones and their codes, and nothing else. */
const WEBSITE: Current = {
  ...MANAGER,
  account: { id: 8, kind: "website", name: "Daily News", entity_id: 5, has_other_accounts: false },
  permissions: ["zone_invocation"],
};

/** What every page of a zone asks for. */
const ZONE_PAGE = { "GET /session": MANAGER, "GET /zones/1": ZONE, "GET /zones": [item(1, "Top")] };

/** Waits until a form is saved and everything on the page has been loaded again. */
async function saved(button = "Save changes") {
  await screen.findByText("Saved");
  await waitFor(() => expect(screen.getByRole("button", { name: button })).not.toHaveAttribute("aria-busy"));
}

/** The names in the first column, from top to bottom. */
function names(table: string) {
  return within(screen.getByRole("table", { name: table }))
    .getAllByRole("row")
    .slice(1)
    .map((row) => within(row).getAllByRole("link")[0]?.textContent);
}

describe("zones of a website", () => {
  test("are sorted by type, size and time, and lead to what the account may do", async () => {
    answer({
      "GET /session": MANAGER,
      "GET /websites/5": { id: 5, account_id: 8, name: "Daily News", url: "", contact: "", email: "", comments: "" },
      "GET /zones": [
        item(1, "Top", { width: 728, height: 90, updated_at: "2026-12-02T10:00:00Z" }),
        item(2, "Side", { kind: "text", width: null, height: null, description: "Next to articles" }),
      ],
    });
    const { user } = open("/websites/5/zones");
    expect(await screen.findByRole("link", { name: "Add zone" })).toHaveAttribute("href", "/zones/new?website=5");
    expect(await screen.findByText("Next to articles")).toBeVisible();
    expect(screen.queryByText("Daily News", { selector: "div" })).not.toBeInTheDocument();
    const side = within(screen.getByRole("row", { name: /Side/ }));
    expect(side.getByRole("cell", { name: "-" })).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Type" }));
    expect(names("Zones")).toEqual(["Top", "Side"]);
    await user.click(screen.getByRole("button", { name: "Size" }));
    expect(names("Zones")).toEqual(["Side", "Top"]);
    await user.click(screen.getByRole("button", { name: "Updated" }));
    expect(names("Zones")).toEqual(["Side", "Top"]);
    await user.click(screen.getByRole("button", { name: "More actions for Top" }));
    const menu = within(await screen.findByRole("menu"));
    expect(menu.getAllByRole("menuitem").map(({ textContent }) => textContent)).toEqual([
      "Linked banners",
      "Probability",
      "Invocation code",
      "Statistics",
    ]);
  });

  test("of all websites say which website each belongs to, for a manager only", async () => {
    answer({ "GET /session": MANAGER, "GET /zones": [item(1, "Top")] });
    const first = open("/zones");
    expect(await screen.findByText("Daily News")).toBeVisible();
    first.unmount();
    answer({ "GET /session": WEBSITE, "GET /zones": [item(1, "Top")] });
    const { user } = open("/zones");
    await user.click(await screen.findByRole("button", { name: "More actions for Top" }));
    const menu = within(await screen.findByRole("menu"));
    expect(menu.getAllByRole("menuitem").map(({ textContent }) => textContent)).toEqual([
      "Invocation code",
      "Statistics",
    ]);
    expect(screen.queryByText("Daily News", { selector: "div" })).not.toBeInTheDocument();
  });

  test("are not deleted when what needs them cannot be found out", async () => {
    const sent = answer({
      "GET /session": MANAGER,
      "GET /zones": [item(1, "Top")],
      "GET /zones/1/usage": refusal(500, "The database is away"),
    });
    const { user } = open("/zones");
    await user.click(await screen.findByRole("checkbox", { name: "Top" }));
    await user.click(screen.getByRole("button", { name: "Delete" }));
    expect(await screen.findByText("The database is away")).toBeVisible();
    expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument();
    expect(sent.some(({ method }) => method === "DELETE")).toBe(false);
  });

  test("are not deleted, and the error page is shown, when finding out goes wrong here", async () => {
    const sent = answer({ "GET /session": MANAGER, "GET /zones": [item(1, "Top")] });
    const logged = vi.spyOn(console, "error").mockImplementation(() => {});
    const bug = new TypeError("Cannot read the usage");
    const get = api.get;
    vi.spyOn(api, "get").mockImplementation(((path: string) =>
      path.endsWith("/usage") ? Promise.reject(bug) : get(path)) as typeof api.get);
    const { user } = open("/zones");
    await user.click(await screen.findByRole("checkbox", { name: "Top" }));
    await user.click(screen.getByRole("button", { name: "Delete" }));
    expect(await screen.findByText("This page could not be shown")).toBeVisible();
    expect(logged.mock.calls.flat(), "the error is logged").toContain(bug);
    expect(sent.some(({ method }) => method === "DELETE")).toBe(false);
  });
});

describe("a new zone", () => {
  const WEBSITES = [{ id: 5, name: "Daily News", url: "https://news.example", zones: 0, updated_at: "2026-12-01T10:00:00Z" }];

  test("gets a standard size or one of its own, and none for text", async () => {
    const sent = answer({
      "GET /session": MANAGER,
      "GET /websites": WEBSITES,
      "POST /zones": { id: 9 },
      "GET /zones/9": { ...ZONE, id: 9 },
      "GET /zones": [],
      "GET /zones/9/links": [],
      "GET /zones/9/candidates": [],
    });
    const { user, router } = open("/zones/new");
    await user.type(await screen.findByLabelText(/^Name/), "Side");
    const standard = screen.getByRole("combobox", { name: "Standard size" });
    expect(standard).toHaveDisplayValue("Full banner (468 x 60)");
    await user.selectOptions(standard, "Medium rectangle (300 x 250)");
    expect(screen.getByRole("textbox", { name: "Width" })).toHaveValue("300");
    expect(screen.getByRole("textbox", { name: "Height" })).toHaveValue("250");
    await user.selectOptions(standard, "Custom");
    expect(screen.getByRole("textbox", { name: "Width" })).toHaveValue("");
    await user.type(screen.getByRole("textbox", { name: "Width" }), "300");
    await user.type(screen.getByRole("textbox", { name: "Height" }), "600");
    expect(standard).toHaveDisplayValue("Custom");
    await user.click(screen.getByRole("radio", { name: "Text ad" }));
    expect(screen.queryByRole("combobox", { name: "Standard size" })).not.toBeInTheDocument();
    await user.click(screen.getByRole("radio", { name: "Banner, button or rectangle" }));
    await user.click(screen.getByRole("button", { name: "Add zone" }));
    expect(await screen.findByText("No linked banners")).toBeVisible();
    expect(router.state.location.pathname).toBe("/zones/9/links");
    expect(sent.find(({ method }) => method === "POST")?.body).toEqual({
      website_id: 5,
      name: "Side",
      description: "",
      kind: "banner",
      width: 300,
      height: 600,
      comments: "",
    });
  });

  test("needs a website first", async () => {
    answer({ "GET /session": MANAGER, "GET /websites": [] });
    open("/zones/new");
    expect(await screen.findByRole("link", { name: "Add a website" })).toHaveAttribute("href", "/websites/new");
    expect(screen.queryByRole("button", { name: "Add zone" })).not.toBeInTheDocument();
  });

  test("of a website belongs to it, and opens where the website may go", async () => {
    const sent = answer({
      "GET /session": { ...WEBSITE, permissions: ["zone_add"] },
      "POST /zones": { id: 9 },
      "GET /zones/9": { ...ZONE, id: 9 },
      "GET /zones": [],
    });
    const { user, router } = open("/zones/new");
    await user.type(await screen.findByLabelText(/^Name/), "Side");
    await user.click(screen.getByRole("button", { name: "Add zone" }));
    await waitFor(() => expect(router.state.location.pathname).toBe("/zones/9"));
    expect(sent.find(({ method }) => method === "POST")?.body).toMatchObject({ website_id: 5 });
  });
});

describe("a zone", () => {
  test("is duplicated, moved and deleted", async () => {
    let zone = ZONE;
    const sent = answer({
      ...ZONE_PAGE,
      "GET /zones/1": () => zone,
      "GET /zones/2": { ...ZONE, id: 2, form: { ...ZONE.form, name: "Top (copy)" } },
      "POST /zones/1/copies": { id: 2 },
      "GET /websites": [
        { id: 5, name: "Daily News", url: "", zones: 1, updated_at: "2026-12-01T10:00:00Z" },
        { id: 6, name: "Evening News", url: "", zones: 0, updated_at: "2026-12-01T10:00:00Z" },
      ],
      "PUT /zones/1/website": ({ body }) => {
        zone = { ...zone, website_id: 6, website: "Evening News" };
        return body as object;
      },
      "GET /zones/1/usage": { campaigns: 0 },
      "DELETE /zones/1": {},
      "GET /websites/6": { id: 6, account_id: 9, name: "Evening News", url: "", contact: "", email: "", comments: "" },
    });
    const { user, router } = open("/zones/1");
    await screen.findByRole("heading", { level: 1, name: "Top" });
    const main = within(screen.getByRole("main"));
    expect(main.getByRole("link", { name: "Statistics" })).toHaveAttribute("href", "/statistics/zones/1");
    const actions = async (name: string) => {
      await user.click(screen.getByRole("button", { name: "Actions" }));
      await user.click(await screen.findByRole("menuitem", { name }));
    };
    await actions("Move to another website");
    const dialog = within(await screen.findByRole("dialog", { name: "Move to another website" }));
    expect(dialog.getByRole("button", { name: "Move" })).toBeDisabled();
    await user.click(dialog.getByRole("button", { name: "Website" }));
    expect(screen.queryByRole("option", { name: "Daily News" })).not.toBeInTheDocument();
    await user.click(await screen.findByRole("option", { name: "Evening News" }));
    await user.click(dialog.getByRole("button", { name: "Move" }));
    expect(await screen.findByText("Moved")).toBeVisible();
    expect(await screen.findByRole("link", { name: "Evening News" })).toHaveAttribute("href", "/websites/6/zones");
    await actions("Duplicate");
    expect(await screen.findByRole("heading", { level: 1, name: "Top (copy)" })).toBeVisible();
    await router.navigate("/zones/1");
    await screen.findByRole("heading", { level: 1, name: "Top" });
    await actions("Delete");
    await user.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: "Delete" }));
    await waitFor(() => expect(router.state.location.pathname).toBe("/websites/6/zones"));
    await screen.findByRole("heading", { level: 1, name: "Evening News" });
    expect(sent.filter(({ method }) => method !== "GET").map(({ method, path }) => `${method} ${path}`)).toEqual([
      "PUT /zones/1/website",
      "POST /zones/1/copies",
      "DELETE /zones/1",
    ]);
    expect(sent.find(({ method }) => method === "PUT")?.body).toEqual({ website_id: 6 });
  });

  test("a move can be cancelled", async () => {
    answer({ ...ZONE_PAGE, "GET /websites": [] });
    const { user } = open("/zones/1");
    await user.click(await screen.findByRole("button", { name: "Actions" }));
    await user.click(await screen.findByRole("menuitem", { name: "Move to another website" }));
    const dialog = await screen.findByRole("dialog", { name: "Move to another website" });
    await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
  });

  test("of a website can only be looked at, and is deleted to the list of all zones", async () => {
    const sent = answer({
      ...ZONE_PAGE,
      "GET /session": { ...WEBSITE, permissions: ["zone_delete"] },
      "GET /zones/1/usage": { campaigns: 0 },
      "DELETE /zones/1": {},
    });
    const { user, router } = open("/zones/1");
    const name = await screen.findByLabelText(/^Name/);
    expect(name).toBeDisabled();
    expect(screen.queryByRole("link", { name: "Daily News" })).not.toBeInTheDocument();
    const tabs = within(screen.getByRole("navigation", { name: "Top" }));
    expect(tabs.getAllByRole("link").map(({ textContent }) => textContent)).toEqual([
      "Properties",
      "Advanced",
      "Probability",
    ]);
    await user.click(screen.getByRole("button", { name: "Actions" }));
    const menu = within(await screen.findByRole("menu"));
    expect(menu.getAllByRole("menuitem").map(({ textContent }) => textContent)).toEqual(["Delete"]);
    await user.click(menu.getByRole("menuitem", { name: "Delete" }));
    await user.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: "Delete" }));
    await waitFor(() => expect(router.state.location.pathname).toBe("/zones"));
    expect(sent.some(({ method }) => method === "DELETE")).toBe(true);
  });

  test("has no actions for those who may not change it", async () => {
    answer({ ...ZONE_PAGE, "GET /session": WEBSITE });
    open("/zones/1");
    expect(await screen.findByRole("heading", { level: 1, name: "Top" })).toBeVisible();
    expect(screen.queryByRole("button", { name: "Actions" })).not.toBeInTheDocument();
  });
});

describe("advanced settings of a zone", () => {
  test("chain to another zone", async () => {
    const sent = answer({
      ...ZONE_PAGE,
      "GET /zones/1/chains": [{ id: 2, name: "Bottom", website: "Daily News" }],
      "PUT /zones/1/advanced": {},
    });
    const { user } = open("/zones/1/advanced");
    const chain = await screen.findByRole("combobox", { name: "Without a banner, use the zone" });
    expect(chain).toHaveDisplayValue("None");
    await user.selectOptions(chain, "Daily News - Bottom");
    await user.click(screen.getByRole("checkbox", { name: "Append even without a banner" }));
    await user.click(screen.getByRole("button", { name: "Save changes" }));
    await screen.findByText("Saved");
    expect(sent.find(({ method }) => method === "PUT")?.body).toMatchObject({
      chain_zone_id: 2,
      append_always: true,
    });
    await user.selectOptions(chain, "None");
    const save = screen.getByRole("button", { name: "Save changes" });
    // The first save is over once the form has what the server made of it.
    await waitFor(() => expect(save).toBeEnabled());
    await user.click(save);
    await waitFor(() => expect(sent.filter(({ method }) => method === "PUT")).toHaveLength(2));
    expect(sent.findLast(({ method }) => method === "PUT")?.body).toMatchObject({ chain_zone_id: null });
  });

  test("only have what fits the type of the zone", async () => {
    answer({
      ...ZONE_PAGE,
      "GET /zones/1": { ...ZONE, form: { ...ZONE.form, kind: "email" }, advanced: { ...ZONE.advanced, chain_zone_id: 2 } },
      "GET /zones/1/chains": [],
    });
    const first = open("/zones/1/advanced");
    expect(await screen.findByRole("heading", { name: "Delivery capping per viewer" })).toBeVisible();
    expect(screen.queryByRole("heading", { name: "Chain settings" })).not.toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "Code around the banners" })).not.toBeInTheDocument();
    first.unmount();
    answer({
      ...ZONE_PAGE,
      "GET /session": WEBSITE,
      "GET /zones/1": { ...ZONE, form: { ...ZONE.form, kind: "text" } },
      "GET /zones/1/chains": [],
    });
    open("/zones/1/advanced");
    expect(await screen.findByRole("heading", { name: "Code around the banners" })).toBeVisible();
    expect(screen.getByRole("textbox", { name: "Always prepend this code" })).toBeDisabled();
  });
});

describe("banners of a zone", () => {
  const banner = (id: number, name: string, more: Partial<ZoneBanner> = {}): ZoneBanner => ({
    id,
    name,
    kind: "html",
    status: "running",
    width: 468,
    height: 60,
    linked: false,
    ...more,
  });
  const campaign = (id: number, name: string, banners: ZoneBanner[], more: Partial<ZoneCampaign> = {}): ZoneCampaign => ({
    id,
    name,
    advertiser_id: 1,
    advertiser: "Alpine Outfitters",
    status: "running",
    linked: false,
    banners,
    ...more,
  });
  const WINTER = campaign(7, "Winter jackets", [banner(3, "Jackets", { linked: true }), banner(4, "Gloves", { kind: "text" })], { linked: true });
  const SUMMER = campaign(8, "Summer shirts", [banner(5, "Shirts", { status: "paused" }), banner(6, "Clip", { kind: "video_inline" })], {
    status: "paused",
    advertiser: "Beach Wear",
  });

  test("are those that are linked, or all that would fit", async () => {
    let links = [WINTER];
    const sent = answer({
      ...ZONE_PAGE,
      "GET /zones/1/links": () => links,
      "GET /zones/1/candidates": [WINTER, SUMMER],
      "PUT /zones/1/banners/5": () => {
        links = [WINTER, { ...SUMMER, banners: [{ ...SUMMER.banners[0]!, linked: true }] }];
        return {};
      },
      "DELETE /zones/1/campaigns/7": {},
    });
    const { user } = open("/zones/1/links");
    expect(await screen.findByRole("link", { name: "Jackets" })).toHaveAttribute("href", "/banners/3");
    expect(screen.queryByRole("link", { name: "Gloves" })).not.toBeInTheDocument();
    expect(screen.queryByRole("link", { name: "Summer shirts" })).not.toBeInTheDocument();
    const shown = screen.getByRole("combobox", { name: "Banners" });
    await user.selectOptions(shown, "Available banners");
    expect(screen.getByRole("link", { name: "Gloves" })).toBeVisible();
    expect(screen.queryByRole("link", { name: "Jackets" })).not.toBeInTheDocument();
    expect(screen.getByRole("row", { name: /Gloves/ })).toHaveTextContent("-");
    expect(screen.queryByRole("button", { name: "Preview of Clip" })).not.toBeInTheDocument();
    await user.type(screen.getByRole("searchbox", { name: "Search" }), "shirt");
    expect(screen.queryByRole("link", { name: "Gloves" })).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Link banner Shirts" }));
    await waitFor(() => expect(sent.some(({ method }) => method === "PUT")).toBe(true));
    await user.clear(screen.getByRole("searchbox", { name: "Search" }));
    await user.type(screen.getByRole("searchbox", { name: "Search" }), "nothing like it");
    expect(screen.getByText("No matching banners")).toBeVisible();
    await user.clear(screen.getByRole("searchbox", { name: "Search" }));
    await user.selectOptions(shown, "All banners");
    expect(screen.getByRole("link", { name: "Jackets" })).toBeVisible();
    await user.click(screen.getByRole("checkbox", { name: /Hide inactive/ }));
    expect(screen.getByText("(1 hidden)")).toBeVisible();
    expect(screen.queryByRole("link", { name: "Summer shirts" })).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Unlink campaign Winter jackets" }));
    await waitFor(() => expect(sent.some(({ method }) => method === "DELETE")).toBe(true));
    await user.click(screen.getByRole("button", { name: "Preview of Jackets" }));
    expect(await screen.findByRole("dialog", { name: "Jackets" })).toBeVisible();
  });

  test("lead to the available ones while none are linked", async () => {
    answer({ ...ZONE_PAGE, "GET /zones/1/links": [], "GET /zones/1/candidates": [SUMMER] });
    const { user } = open("/zones/1/links");
    expect(await screen.findByText("No linked banners")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Available banners" }));
    expect(await screen.findByRole("link", { name: "Shirts" })).toBeVisible();
  });

  test("lead nowhere for a website", async () => {
    answer({
      ...ZONE_PAGE,
      "GET /session": { ...WEBSITE, permissions: ["zone_link"] },
      "GET /zones/1/links": [WINTER],
      "GET /zones/1/candidates": [],
    });
    open("/zones/1/links");
    expect(await screen.findByText("Jackets")).toBeVisible();
    expect(screen.queryByRole("link", { name: "Jackets" })).not.toBeInTheDocument();
    expect(screen.queryByRole("link", { name: "Winter jackets" })).not.toBeInTheDocument();
  });
});

describe("probability of the banners of a zone", () => {
  const probable = (id: number, name: string, more: Partial<ProbableBanner>): ProbableBanner => ({
    id,
    name,
    campaign_id: 7,
    campaign: "Winter jackets",
    priority: 0,
    probability: 0.5,
    campaign_weight: 2,
    weight: 3,
    has_rules: false,
    banner_caps: false,
    campaign_caps: false,
    ...more,
  });
  const BANNERS = [
    probable(1, "Always first", { priority: -1, probability: null, has_rules: true }),
    probable(2, "Booked", { priority: 5, probability: 0.25, banner_caps: true, campaign_caps: true }),
    probable(3, "Filler", { priority: 0, probability: 0.75 }),
    probable(4, "Cheaper filler", { priority: 0, probability: 0.25, weight: 9 }),
  ];

  test("is shown per level, with what limits each banner", async () => {
    answer({ ...ZONE_PAGE, "GET /zones/1/probabilities": BANNERS });
    const { user } = open("/zones/1/probability");
    const override = within(await screen.findByRole("table", { name: "Override" }));
    expect(override.getByRole("link", { name: "Rules" })).toHaveAttribute("href", "/banners/1/rules");
    expect(override.getByRole("row", { name: /Always first/ })).toHaveTextContent("-");
    const contract = within(screen.getByRole("table", { name: "Contract, priority 5/10" }));
    // Caps are among the delivery options of the banner, or set on its campaign.
    expect(contract.getByRole("link", { name: "Caps" })).toHaveAttribute("href", "/banners/2/rules");
    expect(contract.getByRole("link", { name: "Campaign caps" })).toHaveAttribute("href", "/campaigns/7");
    expect(contract.getByRole("cell", { name: "25.00%" })).toBeVisible();
    expect(contract.getByRole("cell", { name: "3" })).toBeVisible();
    const remnant = within(screen.getByRole("table", { name: "Remnant" }));
    expect(remnant.getByRole("row", { name: /Filler/ })).toHaveTextContent("2 x 3");
    expect(remnant.getAllByRole("link", { name: /filler/i }).map(({ textContent }) => textContent)).toEqual([
      "Filler",
      "Cheaper filler",
    ]);
    await user.click(remnant.getByRole("button", { name: "Weight" }));
    expect(remnant.getAllByRole("link", { name: /filler/i }).map(({ textContent }) => textContent)).toEqual([
      "Filler",
      "Cheaper filler",
    ]);
    await user.click(remnant.getByRole("button", { name: "Banner" }));
    expect(remnant.getAllByRole("link", { name: /filler/i }).map(({ textContent }) => textContent)).toEqual([
      "Cheaper filler",
      "Filler",
    ]);
  });

  test("names the limits without leading to them for a website", async () => {
    answer({ ...ZONE_PAGE, "GET /session": WEBSITE, "GET /zones/1/probabilities": BANNERS });
    open("/zones/1/probability");
    const override = within(await screen.findByRole("table", { name: "Override" }));
    expect(override.getByText("Rules")).toBeVisible();
    expect(override.queryByRole("link")).not.toBeInTheDocument();
  });

  test("says when no banner is shown", async () => {
    answer({ ...ZONE_PAGE, "GET /zones/1/probabilities": [] });
    open("/zones/1/probability");
    expect(await screen.findByText("No active banners are linked to this zone")).toBeVisible();
  });
});

describe("deleting zones", () => {
  test("says how many campaigns still need them, and skips those that are gone", async () => {
    let zones = [item(1, "Top"), item(2, "Side")];
    const sent = answer({
      "GET /session": MANAGER,
      "GET /zones": () => zones,
      "GET /zones/1/usage": { campaigns: 2 },
      "GET /zones/2/usage": refusal(404, "Not found"),
      "DELETE /zones/1": () => {
        zones = [];
        return {};
      },
      "DELETE /zones/2": refusal(404, "Not found"),
    });
    const { user } = open("/zones");
    await user.type(await screen.findByRole("searchbox", { name: "Search" }), "bottom");
    expect(screen.getByText("No matching zones")).toBeVisible();
    await user.clear(screen.getByRole("searchbox", { name: "Search" }));
    await user.click(screen.getByRole("checkbox", { name: "Select all zones" }));
    await user.click(within(screen.getByRole("group", { name: "Selection" })).getByRole("button", { name: "Delete" }));
    const confirm = within(await screen.findByRole("alertdialog", { name: "Delete 2 zones?" }));
    expect(confirm.getByText("Campaigns that have not ended and are linked: 2")).toBeVisible();
    await user.click(confirm.getByRole("button", { name: "Delete" }));
    expect(await screen.findByText("No zones")).toBeVisible();
    expect(sent.filter(({ method }) => method === "DELETE").map(({ path }) => path)).toEqual(["/zones/1", "/zones/2"]);
  });
});

describe("the properties of a zone", () => {
  test("are changed", async () => {
    const sent = answer({ ...ZONE_PAGE, "PUT /zones/1": {} });
    const { user } = open("/zones/1");
    const name = await screen.findByLabelText(/^Name/);
    await user.clear(name);
    await user.type(name, "Leaderboard");
    await user.click(screen.getByRole("button", { name: "Save changes" }));
    await saved();
    expect(sent.find(({ method }) => method === "PUT")?.body).toEqual({ ...ZONE.form, name: "Leaderboard" });
  });
});

describe("the preview of a linked banner", () => {
  test("is closed again", async () => {
    const jackets: ZoneBanner = { id: 3, name: "Jackets", kind: "html", status: "running", width: 468, height: 60, linked: true };
    const winter: ZoneCampaign = {
      id: 7,
      name: "Winter jackets",
      advertiser_id: 1,
      advertiser: "Alpine Outfitters",
      status: "running",
      linked: false,
      banners: [jackets],
    };
    answer({ ...ZONE_PAGE, "GET /zones/1/links": [winter], "GET /zones/1/candidates": [] });
    const { user } = open("/zones/1/links");
    await user.click(await screen.findByRole("button", { name: "Preview of Jackets" }));
    const dialog = within(await screen.findByRole("dialog", { name: "Jackets" }));
    await user.click(dialog.getByRole("button", { name: "Close" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
  });
});

describe("the levels of a zone", () => {
  test("put remnant ordered by eCPM between contracts and remnant", async () => {
    const probable = (id: number, name: string, priority: number, probability: number | null): ProbableBanner => ({
      id,
      name,
      campaign_id: 7,
      campaign: "Winter jackets",
      priority,
      probability,
      campaign_weight: 1,
      weight: 1,
      has_rules: false,
      banner_caps: false,
      campaign_caps: false,
    });
    answer({
      ...ZONE_PAGE,
      "GET /zones/1/probabilities": [
        probable(1, "Filler", 0, 1),
        probable(2, "Best paid", -2, 1),
        probable(3, "Booked", 3, 1),
        probable(4, "First", -1, null),
        probable(5, "Second", -1, null),
      ],
    });
    open("/zones/1/probability");
    await screen.findByRole("table", { name: "Override" });
    expect(screen.getAllByRole("table").map((table) => table.getAttribute("aria-label"))).toEqual([
      "Override",
      "Contract, priority 3/10",
      "Remnant, ordered by eCPM",
      "Remnant",
    ]);
    const override = within(screen.getByRole("table", { name: "Override" }));
    expect(override.getAllByRole("link", { name: /First|Second/ }).map(({ textContent }) => textContent)).toEqual(["First", "Second"]);
  });
});
