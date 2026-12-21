import { act, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, test, vi } from "vitest";

import type { BannerItem } from "@/api/types/BannerItem";
import type { Current } from "@/api/types/Current";
import type { LinkableWebsite } from "@/api/types/LinkableWebsite";
import type { Rule } from "@/api/types/Rule";
import type { Statistics } from "@/api/types/Statistics";
import type { ZoneItem } from "@/api/types/ZoneItem";
import { periodOf } from "@/components/period";
import { today } from "@/lib/format";
import { answer, CAMPAIGN, MANAGER, open, refusal } from "@/test/app";

const BANNER = {
  id: 3,
  campaign_id: 7,
  campaign: "Winter jackets",
  advertiser_id: 1,
  advertiser: "Alpine Outfitters",
  kind: "html",
  status: "running",
  file_url: null,
  form: { name: "Jackets" },
  prepend: "",
  append: "",
};

const CAMPAIGN_PAGE = {
  "GET /session": MANAGER,
  "GET /campaigns/7": CAMPAIGN,
  "GET /campaigns": [CAMPAIGN],
};

/** Something that happens when the test says so. */
function later<T>() {
  let finish: (value: T) => void = () => {};
  const promise = new Promise<T>((resolve) => (finish = resolve));
  return { promise, finish };
}

describe("typing", () => {
  test("every day of a month can be typed", async () => {
    const sent = answer({ ...CAMPAIGN_PAGE, "PUT /campaigns/7": {} });
    const { user } = open("/campaigns/7");
    const end = await screen.findByLabelText("End date");
    await user.clear(end);
    await user.type(end, "2027-02-15");
    expect(end).toHaveValue("2027-02-15");
    const start = screen.getByLabelText("Start date");
    await user.type(start, "2027-2-3");
    await user.click(screen.getByRole("button", { name: "Save changes" }));
    await screen.findByText("Saved");
    const body = sent.find(({ method }) => method === "PUT")?.body;
    expect(body).toMatchObject({ starts_on: "2027-02-03", ends_on: "2027-02-15" });
  });

  test("the calendar knows which day it is for the account", async () => {
    // Half a day ahead or behind: in one of them it is another day than here.
    const here = today(Intl.DateTimeFormat().resolvedOptions().timeZone);
    const timezone = ["Pacific/Kiritimati", "Pacific/Pago_Pago"].find((zone) => today(zone) !== here);
    answer({
      ...CAMPAIGN_PAGE,
      "GET /session": { ...MANAGER, preferences: { ...MANAGER.preferences, timezone } },
    });
    const { user } = open("/campaigns/7");
    const [calendar] = await screen.findAllByRole("button", { name: "Calendar" });
    await user.click(calendar!);
    const grid = await screen.findByRole("grid");
    expect(grid.querySelector("[data-today]")).toHaveAttribute("data-day", today(timezone ?? "UTC"));
  });

  test("lists of lines follow their rule", async () => {
    const hosts = (...values: string[]): Rule => ({ logical: "and", type: "hostname", op: "any_of", values });
    const rules = [hosts("a.example"), hosts("b.example", "c.example")];
    answer({
      "GET /session": MANAGER,
      "GET /banners/3": BANNER,
      "GET /banners": [],
      "GET /banners/3/rules": { rules, total_cap: 0, session_cap: 0, block_seconds: 0 },
    });
    const { user } = open("/banners/3/rules");
    const [remove] = await screen.findAllByRole("button", { name: /^Remove (?!all)/ });
    await user.click(remove!);
    const left = screen.getByRole("textbox", { name: /one per line/ });
    expect(left).toHaveValue("b.example\nc.example");
    await user.type(left, "\nd.example\n");
    expect(left).toHaveValue("b.example\nc.example\nd.example\n");
  });
});

describe("saving", () => {
  test("a form shows what the server made of it", async () => {
    let campaign = CAMPAIGN;
    answer({
      ...CAMPAIGN_PAGE,
      "GET /campaigns/7": () => campaign,
      "PUT /campaigns/7": () => {
        campaign = { ...campaign, name: "Winter", daily_target: null };
        return {};
      },
    });
    const { user } = open("/campaigns/7");
    const name = await screen.findByLabelText(/^Name/);
    await user.type(name, " and more");
    await user.click(screen.getByRole("button", { name: "Save changes" }));
    await waitFor(() => expect(name).toHaveValue("Winter"));
  });

  test("a form is never opened with what it was before", async () => {
    let campaign = CAMPAIGN;
    answer({
      ...CAMPAIGN_PAGE,
      "GET /campaigns/7": () => campaign,
      "PUT /campaigns/status": () => {
        campaign = { ...campaign, name: "Renamed by a colleague", weight: 9 };
        return {};
      },
    });
    const { user, router } = open("/campaigns/7");
    await screen.findByLabelText(/^Name/);
    await router.navigate("/campaigns");
    await user.click(await screen.findByRole("checkbox", { name: "Winter jackets" }));
    await user.click(screen.getByRole("button", { name: "Pause" }));
    await waitFor(() =>
      expect(screen.queryByRole("group", { name: "Selection" })).not.toBeInTheDocument(),
    );
    await router.navigate("/campaigns/7");
    expect(await screen.findByLabelText(/^Name/)).toHaveValue("Renamed by a colleague");
  });

  test("what is typed while saving is not lost", async () => {
    const saved = later<object>();
    answer({ ...CAMPAIGN_PAGE, "PUT /campaigns/7": () => saved.promise as Promise<Response> });
    const { user } = open("/campaigns/7");
    const comments = await screen.findByLabelText("Comments");
    await user.type(screen.getByLabelText(/^Name/), "!");
    const save = screen.getByRole("button", { name: "Save changes" });
    await user.click(save);
    await user.type(comments, "One more thing");
    saved.finish({});
    await screen.findByText("Saved");
    await waitFor(() => expect(save).toBeEnabled());
    expect(comments).toHaveValue("One more thing");
  });

  test("links that are changed while saving stay changed", async () => {
    const zone = (id: number, name: string, linked: boolean) => ({
      id,
      name,
      linked,
      kind: "banner" as const,
      width: 468,
      height: 60,
      fits: id === 1,
      impressions: 2000,
      clicks: 0,
      conversions: 0,
      ecpm: 2.5,
    });
    const linked = new Set<number>();
    const saved = later<object>();
    answer({
      ...CAMPAIGN_PAGE,
      "GET /campaigns/7/zones": () =>
        [
          {
            id: 1,
            name: "Daily News",
            zones: [zone(1, "Top", linked.has(1)), zone(2, "Bottom", linked.has(2))],
          },
        ] as LinkableWebsite[] as never,
      "PUT /campaigns/7/zones": async () => {
        await saved.promise;
        linked.add(1);
        return { linked: 1, unlinked: 0 };
      },
    });
    const { user } = open("/campaigns/7/zones");
    await user.click(await screen.findByRole("checkbox", { name: "Top" }));
    // Only the second zone has no banner yet, and can be linked all the same.
    expect(screen.getAllByText("No banner fits")).toHaveLength(1);
    expect(screen.getAllByRole("cell", { name: "2.50" })).toHaveLength(2);
    const save = screen.getByRole("button", { name: "Save changes" });
    await user.click(save);
    await user.click(screen.getByRole("checkbox", { name: "Bottom" }));
    saved.finish({});
    await screen.findByText("Saved");
    await waitFor(() => expect(save).toBeEnabled());
    expect(screen.getByRole("checkbox", { name: "Bottom" })).toBeChecked();
    expect(screen.getByRole("checkbox", { name: "Top" })).toBeChecked();
  });

  test("a target per day is shown whenever it counts", async () => {
    answer({
      ...CAMPAIGN_PAGE,
      "GET /campaigns/7": {
        ...CAMPAIGN,
        target_impressions: null,
        daily_target: { action: "impressions", count: 50 },
      },
    });
    const { user } = open("/campaigns/7");
    const target = await screen.findByRole("textbox", { name: "Target per day" });
    expect(target).toHaveValue("50");
    // With an end and a total, the server works it out.
    await user.type(screen.getByLabelText("Booked impressions"), "1000");
    expect(target).not.toBeInTheDocument();
    // Only what is paid for can be booked.
    expect(screen.queryByLabelText("Booked clicks")).not.toBeInTheDocument();
    await user.selectOptions(screen.getByLabelText("Pricing model"), "tenancy");
    expect(screen.queryByLabelText("Booked impressions")).not.toBeInTheDocument();
    expect(screen.getByRole("textbox", { name: "Target per day" })).toBeVisible();
  });

  test("a banner that browsers block on secure pages has a warning", async () => {
    for (const is_insecure of [true, false]) {
      answer({
        "GET /session": MANAGER,
        "GET /banners/3": { ...BANNER, is_insecure } as never,
        "GET /banners": [],
      });
      const { unmount, client } = open("/banners/3");
      await screen.findByLabelText(/^Name/);
      const warning = screen.queryByText(/^Not shown on secure pages/);
      expect(warning !== null, String(is_insecure)).toBe(is_insecure);
      // The other banners of its campaign are only asked for once the banner is there.
      await waitFor(() => expect(client.isFetching(), "everything is loaded").toBe(0));
      unmount();
    }
  });

  test("a tracker moves to another advertiser", async () => {
    const tracker = { id: 1, advertiser_id: 1, name: "Checkout", kind: "sale", status: "approved" };
    const sent = answer({
      "GET /session": MANAGER,
      "GET /trackers/1": tracker,
      "GET /trackers": [tracker],
      "GET /advertisers/1": { id: 1, name: "Alpine Outfitters" },
      "GET /advertisers": [
        { id: 1, name: "Alpine Outfitters" },
        { id: 2, name: "Nordic Coffee" },
      ],
      "PUT /trackers/1/advertiser": {},
    });
    const { user } = open("/trackers/1");
    await user.click(await screen.findByRole("button", { name: "Move to another advertiser" }));
    const dialog = within(await screen.findByRole("dialog"));
    await user.click(dialog.getByRole("button", { name: "Advertiser" }));
    expect(screen.queryByRole("option", { name: "Alpine Outfitters" })).not.toBeInTheDocument();
    await user.click(await screen.findByRole("option", { name: "Nordic Coffee" }));
    await user.click(dialog.getByRole("button", { name: "Move" }));
    await screen.findByText("Moved");
    expect(sent.find(({ method }) => method === "PUT")?.body).toEqual({ advertiser_id: 2 });
  });

  test("only saved rules can be applied to other banners", async () => {
    answer({
      "GET /session": MANAGER,
      "GET /banners/3": BANNER,
      "GET /banners": [],
      "GET /banners/3/rules": { rules: [], total_cap: 0, session_cap: 0, block_seconds: 0 },
    });
    const { user } = open("/banners/3/rules");
    const apply = await screen.findByRole("button", { name: "Apply to other banners" });
    expect(apply).toBeEnabled();
    await user.selectOptions(screen.getByLabelText("Add a rule"), "Source");
    expect(apply).toBeDisabled();
  });

  test("a file does not follow to another type of banner", async () => {
    const sent = answer({
      "GET /session": MANAGER,
      "GET /campaigns": [CAMPAIGN],
      "POST /banners": refusal(422, "Please check the marked fields", { file: "Required" }),
    });
    const { user } = open("/banners/new?campaign=7");
    await user.upload(
      await screen.findByLabelText(/^Image/, { selector: "[type=file]" }),
      new File(["x"], "picture.png", { type: "image/png" }),
    );
    await user.selectOptions(screen.getByLabelText("Type"), "html5");
    await user.click(screen.getByRole("button", { name: "Add banner" }));
    await screen.findByRole("alert");
    expect(sent.find(({ method }) => method === "POST")?.body).not.toContain("picture.png");
  });
});

describe("what something new belongs to", () => {
  const updated_at = "2026-12-01T10:00:00Z";
  const website = (id: number, name: string) => ({ id, name, url: "https://news.example", zones: 0, updated_at });
  const advertiser = (id: number, name: string) => ({ id, name, campaigns: 0, running_campaigns: 0, updated_at });
  const pages = [
    ["Website", "/zones/new", "GET /websites", [website(4, "Daily News"), website(5, "Evening News")], "Add zone", "Please choose a website"],
    ["Advertiser", "/campaigns/new", "GET /advertisers", [advertiser(4, "Daily News"), advertiser(5, "Other")], "Add campaign", "Please choose an advertiser"],
    ["Campaign", "/banners/new", "GET /campaigns", [{ ...CAMPAIGN, name: "Daily News" }, { ...CAMPAIGN, id: 8, name: "Other" }], "Add banner", "Please choose a campaign"],
  ] as const;

  test.each(pages)("%s: the only one is chosen already", async (label, path, request, all) => {
    answer({ "GET /session": MANAGER, [request]: [all[0]] });
    open(path);
    expect(await screen.findByRole("button", { name: `${label}: Daily News` })).toBeVisible();
  });

  test.each(pages)("%s: one of several has to be chosen", async (label, path, request, all, submit, message) => {
    const sent = answer({ "GET /session": MANAGER, [request]: [...all] });
    const { user } = open(path);
    expect(await screen.findByRole("button", { name: label })).toBeVisible();
    await user.click(screen.getByRole("button", { name: submit }));
    expect(await screen.findByText(message)).toBeVisible();
    expect(sent.filter(({ method }) => method === "POST")).toEqual([]);
  });

  test("a zone is added to the website that was chosen", async () => {
    const sent = answer({
      "GET /session": MANAGER,
      "GET /websites": [website(4, "Daily News"), website(5, "Evening News")],
      "POST /zones": refusal(422, "Please check the marked fields", { name: "Required" }),
    });
    const { user } = open("/zones/new");
    await user.click(await screen.findByRole("button", { name: "Website" }));
    await user.click(await screen.findByRole("option", { name: "Evening News" }));
    await user.click(screen.getByRole("button", { name: "Add zone" }));
    expect(await screen.findByText("Required")).toBeVisible();
    expect(sent.find(({ method }) => method === "POST")?.body).toMatchObject({ website_id: 5 });
  });
});

describe("codes of a website", () => {
  test("types that are not allowed are not offered", async () => {
    const disabled = { ...MANAGER, features: { ...MANAGER.features, disabled_tags: ["async"] } };
    const sent = answer({
      "GET /session": disabled as Current,
      "GET /websites/4": { id: 4, name: "Daily News", form: {} } as never,
      "GET /websites/4/tags/page": { header: "<script></script>", zones: [] },
    });
    open("/websites/4/tags");
    const type = await screen.findByRole("combobox", { name: "Type" });
    expect(within(type).getAllByRole("option").map(({ textContent }) => textContent)).toEqual([
      "All zones in one request",
    ]);
    expect(await screen.findByText("No zones")).toBeVisible();
    expect(sent.some(({ path }) => path.includes("/tags/async"))).toBe(false);
  });
});

describe("types of banners", () => {
  test("only those that are allowed are offered", async () => {
    const features = { ...MANAGER.features, disabled_banner_kinds: ["image" as const] };
    answer({ "GET /session": { ...MANAGER, features }, "GET /campaigns": [CAMPAIGN] });
    open("/banners/new?campaign=7");
    const type = await screen.findByRole("combobox", { name: "Type" });
    expect(type).toHaveDisplayValue("External image");
    expect(within(type).queryByRole("option", { name: "Image" })).not.toBeInTheDocument();
  });

  test("an administrator decides which are allowed", async () => {
    const sent = answer({
      "GET /session": {
        ...MANAGER,
        account: { id: 1, kind: "admin", name: "Administrator", entity_id: null, has_other_accounts: true },
        is_admin: true,
      },
      "GET /session/accounts": [],
      "GET /settings": { settings: { banners: { disabled_kinds: ["text"], disabled_tags: [] }, priority: { interval_minutes: 60 } } },
      "PUT /settings": {},
    });
    const { user } = open("/settings/banners");
    expect(await screen.findByRole("checkbox", { name: "Generic text" })).not.toBeChecked();
    await user.click(screen.getByRole("checkbox", { name: "HTML5" }));
    await user.click(screen.getByRole("checkbox", { name: "Popup" }));
    await user.click(screen.getByRole("button", { name: "Save changes" }));
    await waitFor(() =>
      expect(sent.find(({ method }) => method === "PUT")?.body).toEqual({
        banners: { disabled_kinds: ["text", "html5"], disabled_tags: ["popup"] },
      }),
    );
  });
});

describe("email settings", () => {
  const ADMIN: Current = { ...MANAGER, account: { ...MANAGER.account, kind: "admin", entity_id: null }, is_admin: true };
  const email = {
    from_name: "Ad Operations",
    from_address: "ads@example.com",
    from_company: "",
    use_manager_details: true,
    log_outgoing: false,
    enabled: true,
  };
  const view = (more: object) => ({
    settings: { email, priority: { interval_minutes: 60 } },
    delivery_url: "https://ads.example",
    admin_url: "https://ads.example",
    can_send_email: true,
    fixed_sender: null,
    ...more,
  });

  test("the sender is entered here", async () => {
    const sent = answer({ "GET /session": ADMIN, "GET /session/accounts": [], "GET /settings": view({}), "PUT /settings": {} });
    const { user } = open("/settings/email");
    const name = await screen.findByRole("textbox", { name: /^From name/ });
    expect(screen.getByText("Configured")).toBeVisible();
    await user.clear(name);
    await user.type(name, "Ads");
    await user.click(screen.getByRole("button", { name: "Save changes" }));
    await waitFor(() =>
      expect(sent.find(({ method }) => method === "PUT")?.body).toEqual({ email: { ...email, from_name: "Ads" } }),
    );
  });

  test("a sender that comes with the server cannot be changed", async () => {
    const fixed_sender = "Ad Server <noreply@example.com>";
    answer({
      "GET /session": ADMIN,
      "GET /session/accounts": [],
      "GET /settings": view({ can_send_email: false, fixed_sender }),
    });
    open("/settings/email");
    expect(await screen.findByText(fixed_sender)).toBeVisible();
    expect(screen.getByText("Missing")).toBeVisible();
    expect(screen.queryByRole("textbox", { name: /^From name/ })).not.toBeInTheDocument();
    expect(screen.queryByRole("textbox", { name: /^From address/ })).not.toBeInTheDocument();
    expect(screen.getByRole("textbox", { name: /^From company/ })).toBeVisible();
  });
});

describe("accounts", () => {
  test("another tab that changes the account is noticed", async () => {
    let current: Current = MANAGER;
    const other: Current = {
      ...MANAGER,
      account: { ...MANAGER.account, id: 9, name: "Southern Media" },
    };
    const sent = answer({
      "GET /session": () => current,
      "GET /campaigns": ({ account }) =>
        account === "9" ? [{ ...CAMPAIGN, id: 8, name: "Swimwear" }] : [CAMPAIGN],
      "PUT /campaigns/status": ({ account }) => {
        current = other;
        return account === "9" ? {} : refusal(412, "You work as another account now");
      },
    });
    const { user } = open("/campaigns");
    await user.click(await screen.findByRole("checkbox", { name: "Winter jackets" }));
    await user.click(screen.getByRole("button", { name: "Pause" }));
    expect(await screen.findByText("You work as another account now")).toBeVisible();
    expect(await screen.findByRole("link", { name: "Swimwear" })).toBeVisible();
    expect(screen.queryByText("Winter jackets")).not.toBeInTheDocument();
    expect(screen.getByText("Southern Media")).toBeVisible();
    expect(sent.find(({ method }) => method === "PUT")?.account).toBe("2");
  });

  test("the search for an account starts anew every time", async () => {
    const accounts = [
      { id: 2, kind: "manager", name: "Northern Media" },
      { id: 9, kind: "manager", name: "Southern Media" },
    ];
    answer({
      ...CAMPAIGN_PAGE,
      "GET /session": { ...MANAGER, account: { ...MANAGER.account, has_other_accounts: true } },
      "GET /session/accounts": ({ path }) => {
        const query = new URLSearchParams(path.split("?")[1]).get("query") ?? "";
        return accounts.filter(({ name }) => name.includes(query));
      },
    });
    const { user } = open("/campaigns");
    const opener = await screen.findByRole("button", { name: "Working as: Northern Media" });
    await user.click(opener);
    await screen.findByRole("option", { name: "Southern Media" });
    await user.type(screen.getByRole("combobox"), "North");
    await waitFor(() =>
      expect(screen.queryByRole("option", { name: "Southern Media" })).not.toBeInTheDocument(),
    );
    await user.keyboard("{Escape}");
    await user.click(opener);
    expect(await screen.findByRole("option", { name: "Southern Media" })).toBeVisible();
  });

  test("logging out leads where the manager wants", async () => {
    answer({ ...CAMPAIGN_PAGE, "DELETE /session": { url: "#bye" } });
    const { user } = open("/campaigns");
    await user.click(await screen.findByRole("button", { name: "MA maria" }));
    await user.click(await screen.findByRole("menuitem", { name: "Log out" }));
    expect(await screen.findByRole("button", { name: "Log in" })).toBeVisible();
    await waitFor(() => expect(window.location.hash).toBe("#bye"));
    window.location.hash = "";
  });

  test("a log-out that did not work is no secret", async () => {
    answer({ ...CAMPAIGN_PAGE, "DELETE /session": refusal(500, "Something went wrong") });
    const { user } = open("/campaigns");
    await user.click(await screen.findByRole("button", { name: "MA maria" }));
    await user.click(await screen.findByRole("menuitem", { name: "Log out" }));
    expect(await screen.findByText("Something went wrong")).toBeVisible();
  });

  test("somebody who has a user is found while typing", async () => {
    const sent = answer({
      "GET /session": MANAGER,
      "GET /accounts/2/users": { users: [], grantable: [] },
      "GET /users": [{ id: 5, username: "adam", name: "Adam" }],
      "POST /accounts/2/users": { password_link: null },
    });
    const { user } = open("/access");
    await user.click(await screen.findByRole("button", { name: "Add user" }));
    const dialog = await screen.findByRole("dialog");
    await user.type(within(dialog).getByRole("textbox", { name: "Username" }), "adam");
    await waitFor(() => expect(within(dialog).queryByRole("textbox", { name: "Email" })).not.toBeInTheDocument());
    expect(within(dialog).getByText("Adam")).toBeVisible();
    expect(sent.map(({ path }) => path)).toContain("/users?query=adam");
  });

  test("links that were sent by email are not shown", async () => {
    const person = (id: number, username: string) => ({
      id,
      username,
      name: "",
      email: `${username}@example.com`,
      has_password: true,
      permissions: [],
      linked_at: "2026-12-01T10:00:00Z",
      last_login_at: null,
    });
    answer({
      "GET /session": MANAGER,
      "GET /accounts/2/users": { users: [person(5, "adam"), person(6, "eva")], grantable: [] },
      "POST /accounts/2/users/5/password-links": { password_link: null },
      "POST /accounts/2/users/6/password-links": { password_link: "https://ads.example/password/x" },
    });
    const { user } = open("/access");
    const askFor = async (name: string) => {
      await user.click(await screen.findByRole("button", { name: `More actions for ${name}` }));
      await user.click(await screen.findByRole("menuitem", { name: "Password link" }));
    };
    await askFor("adam");
    expect(await screen.findByText("Email sent")).toBeVisible();
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    await askFor("eva");
    expect(await screen.findByRole("textbox", { name: "Link" })).toHaveValue("https://ads.example/password/x");
  });

  test("advertisers go straight to the banners of a campaign", async () => {
    answer({
      ...CAMPAIGN_PAGE,
      "GET /session": {
        ...MANAGER,
        account: { id: 5, kind: "advertiser", name: "Alpine Outfitters", entity_id: 1, has_other_accounts: false },
        permissions: [],
      },
      "GET /banners": [],
    });
    const { router } = open("/campaigns/7");
    expect(await screen.findByText("No banners")).toBeVisible();
    expect(router.state.location.pathname).toBe("/campaigns/7/banners");
  });

  test("banners are listed with what the reader does not know yet", async () => {
    const banner = {
      id: 3, campaign_id: 7, campaign: "Winter jackets", advertiser_id: 1, name: "Jackets", kind: "text",
      status: "running", width: 0, height: 0, weight: 1, has_rules: false, has_caps: false, image_url: null,
      click_url: "https://shop.example/jackets", updated_at: "2026-12-01T10:00:00Z",
    } satisfies BannerItem;
    answer({ ...CAMPAIGN_PAGE, "GET /banners": [banner] });
    const { unmount } = open("/campaigns/7/banners");
    expect(await screen.findByText(banner.click_url)).toBeVisible();
    unmount();
    open("/banners");
    expect(await screen.findByText("Winter jackets")).toBeVisible();
    expect(screen.queryByText(banner.click_url)).toBeNull();
  });

  test("an address that makes no sense is not loaded forever", async () => {
    answer({ "GET /session": MANAGER });
    open("/campaigns/abc");
    expect(await screen.findByRole("heading", { level: 1, name: "Page not found" })).toBeVisible();
  });

  test("the way to a page ends before its title", async () => {
    const other = { ...CAMPAIGN, id: 8, name: "Summer shirts" };
    answer({ ...CAMPAIGN_PAGE, "GET /campaigns": [CAMPAIGN, other] });
    const { user } = open("/campaigns/7");
    const way = await screen.findByRole("navigation", { name: "Breadcrumbs" });
    const steps = within(way).getAllByRole("listitem");
    expect(steps.map(({ textContent }) => textContent?.replace("/", ""))).toEqual([
      "Inventory",
      "Advertisers",
      "Alpine Outfitters",
      "Campaigns",
    ]);
    await user.click(await screen.findByRole("button", { name: "Instead of Winter jackets" }));
    expect(await screen.findByRole("menuitem", { name: "Summer shirts" })).toHaveAttribute(
      "href",
      "/campaigns/8",
    );
  });

  test("what a campaign and a website have can be added from their lists", async () => {
    const website = { id: 4, name: "Daily News", form: {} } as never;
    answer({ ...CAMPAIGN_PAGE, "GET /banners": [], "GET /websites/4": website, "GET /zones": [] });
    const { unmount } = open("/campaigns/7/banners");
    const banner = await screen.findByRole("link", { name: "Add banner" });
    expect(banner).toHaveAttribute("href", "/banners/new?campaign=7");
    unmount();
    open("/websites/4/zones");
    const zone = await screen.findByRole("link", { name: "Add zone" });
    expect(zone).toHaveAttribute("href", "/zones/new?website=4");
  });

  test("the theme is in the menu of the user", async () => {
    answer({ ...CAMPAIGN_PAGE });
    const { user } = open("/campaigns");
    await user.click(await screen.findByRole("button", { name: "MA maria" }));
    await user.click(screen.getByRole("button", { name: "Dark" }));
    expect(document.documentElement).toHaveClass("dark");
    await user.click(screen.getByRole("button", { name: "Light" }));
    expect(document.documentElement).not.toHaveClass("dark");
  });

  test("the search is in the band of every page", async () => {
    const sent = answer({ ...CAMPAIGN_PAGE, "GET /search": [] });
    const { user, router } = open("/campaigns");
    const field = await screen.findByRole("searchbox", { name: "Search everything" });
    await user.type(field, " {Enter}");
    expect(router.state.location.pathname).toBe("/campaigns");
    await user.type(field, "jackets & co{Enter}");
    await waitFor(() => expect(router.state.location.pathname).toBe("/search"));
    expect(await screen.findByText("Nothing found")).toBeVisible();
    expect(sent.at(-1)?.path).toBe("/search?query=jackets+%26+co");
    expect(screen.getByRole("searchbox", { name: "Search everything" })).toHaveValue("jackets & co");
  });

  test("the side is collapsed next to its title, and keeps the focus there", async () => {
    answer({ ...CAMPAIGN_PAGE });
    const { user } = open("/campaigns");
    const button = await screen.findByRole("button", { name: "Collapse sidebar" });
    const menu = screen.getByRole("navigation", { name: "Inventory" });
    expect(button.compareDocumentPosition(menu)).toBe(Node.DOCUMENT_POSITION_FOLLOWING);
    await user.click(button);
    expect(menu).not.toBeInTheDocument();
    const expand = screen.getByRole("button", { name: "Expand sidebar" });
    expect(expand).toHaveFocus();
    await user.click(expand);
    expect(screen.getByRole("navigation", { name: "Inventory" })).toBeVisible();
  });

  test("a phone has no room for the search, so it is a page there", async () => {
    answer({ ...CAMPAIGN_PAGE, "GET /search": [] });
    const { user, router } = open("/campaigns");
    await user.click(await screen.findByRole("link", { name: "Search" }));
    const field = await screen.findByRole("searchbox", { name: "Name or id" });
    expect(field).toHaveFocus();
    await user.type(field, "jackets{Enter}");
    await waitFor(() => expect(router.state.location.search).toBe("?query=jackets"));
    expect(await screen.findByText("Nothing found")).toBeVisible();
  });
});

describe("the frame", () => {
  const accounts = [
    { id: 1, kind: "admin", name: "Administrator account" },
    { id: 2, kind: "manager", name: "Northern Media" },
  ];
  const admin = {
    ...MANAGER,
    is_admin: true,
    account: { id: 1, kind: "admin", name: "Administrator account", entity_id: null, has_other_accounts: true },
  };
  const DASHBOARD = { days: [], previous_impressions: 0, previous_clicks: 0, campaigns: [], changes: [], has_campaigns: false };

  test("has all sections of the original as tabs", async () => {
    answer({ ...CAMPAIGN_PAGE, "GET /session": admin, "GET /session/accounts": accounts, "GET /managers": [], "GET /dashboard": DASHBOARD });
    open("/");
    const tabs = within(await screen.findByRole("navigation", { name: "Main" }));
    expect(tabs.getAllByRole("link").map(({ textContent }) => textContent)).toEqual([
      "Home",
      "Statistics",
      "Inventory",
      "Preferences",
      "Configuration",
      "User log",
    ]);
    expect(tabs.getByRole("link", { name: "Home" })).toHaveAttribute("aria-current", "page");
  });

  test("an administrator gets to the advertisers and websites of a manager from the first page", async () => {
    let current: unknown = admin;
    const sent = answer({
      "GET /session": () => current as object,
      "GET /session/accounts": accounts,
      "GET /managers": [{ id: 1, account_id: 2, name: "Northern Media", contact: "", email: "", status: "active" }],
      "GET /dashboard": DASHBOARD,
      "PUT /session/account": () => (current = { ...MANAGER, is_admin: true }) as object,
    });
    const { user } = open("/");
    await user.click(await screen.findByRole("button", { name: "Switch to" }));
    const shortcuts = within(await screen.findByRole("navigation", { name: "Shortcuts" }));
    expect(shortcuts.getByRole("link", { name: "Add website" })).toHaveAttribute("href", "/websites/new");
    expect(shortcuts.getByRole("link", { name: "Add zone" })).toHaveAttribute("href", "/zones/new");
    expect(sent.find(({ method }) => method === "PUT")?.body).toEqual({ account_id: 2 });
  });

  test("shows today, and leads to the same days as a table", async () => {
    const days = ["14", "15", "16", "17", "18", "19", "20"].map((day) => ({
      day: `2026-12-${day}`,
      impressions: day === "20" ? 7 : 0,
      clicks: 0,
    }));
    answer({ "GET /session": MANAGER, "GET /dashboard": { ...DASHBOARD, days } });
    open("/");
    expect(await screen.findByRole("img", { name: "Impressions: average 1, highest 7 (Today)" })).toBeVisible();
    const history = screen.getByRole("link", { name: "Global history" });
    expect(history).toHaveAttribute(
      "href",
      "/statistics/history?period=specific&from=2026-12-14&to=2026-12-20",
    );
  });

  test("only offers to add what is allowed", async () => {
    answer({
      "GET /session": { ...MANAGER, permissions: [] },
      "GET /dashboard": DASHBOARD,
      "GET /zones": [],
    });
    const { router } = open("/");
    const shortcuts = within(await screen.findByRole("navigation", { name: "Shortcuts" }));
    expect(shortcuts.queryByRole("link", { name: "Add zone" })).not.toBeInTheDocument();
    await router.navigate("/zones");
    expect(await screen.findByText("No zones")).toBeVisible();
    expect(screen.queryByRole("link", { name: "Add zone" })).not.toBeInTheDocument();
    expect(screen.queryByRole("group", { name: "Selection" })).not.toBeInTheDocument();
  });

  test("shows the logo unless the installation has a name of its own", async () => {
    answer({ ...CAMPAIGN_PAGE, "GET /session": MANAGER });
    const first = open("/campaigns");
    expect(await screen.findByRole("img", { name: "reoxide Ad Server" })).toBeVisible();
    first.unmount();
    answer({
      ...CAMPAIGN_PAGE,
      "GET /session": { ...MANAGER, features: { ...MANAGER.features, name: "Northern Ads" } },
    });
    open("/campaigns");
    expect(await screen.findByRole("link", { name: "Northern Ads" })).toBeVisible();
    expect(screen.queryByRole("img", { name: "reoxide Ad Server" })).not.toBeInTheDocument();
  });
});

describe("lists", () => {
  test("campaigns are found by advertiser, state and name", async () => {
    answer({
      ...CAMPAIGN_PAGE,
      "GET /campaigns": [CAMPAIGN, { ...CAMPAIGN, id: 8, advertiser_id: 2, name: "Summer shirts", status: "paused" }],
      "GET /advertisers": [{ id: 1, name: "Alpine Outfitters", campaigns: 1, running_campaigns: 1 }],
    });
    const { user, router } = open("/campaigns");
    const states = within(await screen.findByRole("group", { name: "Status" }));
    expect(states.getAllByRole("button").map(({ textContent }) => textContent)).toEqual([
      "All 2",
      "Active 1",
      "Paused 1",
    ]);
    expect(screen.getByText("2 campaigns")).toBeVisible();
    await user.click(states.getByRole("button", { name: "Paused 1" }));
    expect(screen.queryByRole("link", { name: "Winter jackets" })).not.toBeInTheDocument();
    expect(screen.getByText("1 campaign")).toBeVisible();
    await user.click(states.getByRole("button", { name: "All 2" }));
    await user.type(screen.getByRole("searchbox", { name: "Search" }), "winter");
    expect(screen.queryByRole("link", { name: "Summer shirts" })).not.toBeInTheDocument();
    await user.clear(screen.getByRole("searchbox", { name: "Search" }));

    await user.click(screen.getByRole("button", { name: /^Advertiser/ }));
    await user.click(await screen.findByRole("option", { name: "Alpine Outfitters" }));
    await waitFor(() => expect(router.state.location.search).toBe("?advertiser=1"));
    expect(await screen.findByText("1 campaign")).toBeVisible();
    // Somebody who chooses by keyboard can go on from here.
    expect(screen.getByRole("button", { name: "Advertiser: Alpine Outfitters" })).toHaveFocus();
    // A campaign that is added now is one of this advertiser.
    expect(screen.getByRole("link", { name: "Add campaign" })).toHaveAttribute(
      "href",
      "/campaigns/new?advertiser=1",
    );
  });

  test("a campaign says how far it is and leads to what belongs to it", async () => {
    answer({ ...CAMPAIGN_PAGE });
    const { user } = open("/campaigns");
    const row = within(await screen.findByRole("row", { name: /Winter jackets/ }));
    expect(row.getByRole("img", { name: "40% delivered" })).toBeVisible();
    expect(row.getByText("of 1,000 · 40%")).toBeVisible();
    expect(row.getByText("Medium (5)")).toBeVisible();
    expect(row.getByText("Until 31 Jan 2027")).toBeVisible();
    expect(row.getByRole("link", { name: "2 banners" })).toHaveAttribute("href", "/campaigns/7/banners");
    await user.click(row.getByRole("button", { name: "More actions for Winter jackets" }));
    expect(await screen.findByRole("menuitem", { name: "Add banner" })).toHaveAttribute(
      "href",
      "/banners/new?campaign=7",
    );
  });

  test("what needs a selection waits for one", async () => {
    answer({ ...CAMPAIGN_PAGE });
    const { user } = open("/campaigns");
    const row = await screen.findByRole("checkbox", { name: "Winter jackets" });
    expect(screen.queryByRole("button", { name: "Delete" })).not.toBeInTheDocument();
    await user.click(row);
    const actions = within(screen.getByRole("group", { name: "Selection" }));
    expect(actions.getByText("1 selected")).toBeVisible();
    expect(actions.getByRole("button", { name: "Delete" })).toBeEnabled();
    await user.click(actions.getByRole("button", { name: "Cancel" }));
    expect(row).not.toBeChecked();
    expect(screen.queryByRole("group", { name: "Selection" })).not.toBeInTheDocument();
  });

  test("a campaign says what kind it is and all that is booked", async () => {
    const booked = { ...CAMPAIGN, target_clicks: 100, target_conversions: 10, delivered_clicks: 57 };
    const first = { ...CAMPAIGN, id: 9, name: "Summer shirts", target_clicks: 100 };
    const campaigns = [booked, first, { ...CAMPAIGN, id: 8, name: "Fallback", priority: -1, weight: 3, target_impressions: null }];
    answer({ ...CAMPAIGN_PAGE, "GET /campaigns": campaigns });
    open("/campaigns");
    const row = await screen.findByRole("row", { name: /Winter jackets/ });
    expect(row).toHaveTextContent("Medium (5)Contract");
    expect(within(row).getByRole("img", { name: "57% delivered" })).toBeVisible();
    expect(row).toHaveTextContent("57 clicksof 100 · 57%");
    expect(row).toHaveTextContent("400 of 1,000 impressions");
    expect(row).toHaveTextContent("0 of 10 conversions");
    expect(screen.getByRole("row", { name: /Summer shirts/ })).toHaveTextContent("400 impressionsof 1,000 · 40%3 of 100 clicks");
    expect(screen.getByRole("row", { name: /Fallback/ })).toHaveTextContent("Weight 3Override");
  });

  test("conversions that are not counted are no target", async () => {
    const session = { ...MANAGER, features: { ...MANAGER.features, conversions: false } };
    answer({ ...CAMPAIGN_PAGE, "GET /session": session, "GET /campaigns": [{ ...CAMPAIGN, target_conversions: 10 }] });
    open("/campaigns");
    expect(await screen.findByRole("row", { name: /Winter jackets/ })).not.toHaveTextContent("conversions");
  });

  test("a campaign that has not started yet is not inactive", async () => {
    const session = { ...MANAGER, preferences: { ...MANAGER.preferences, hide_inactive: true } };
    const states = ["running", "awaiting", "paused", "expired"].map((status, id) => ({ ...CAMPAIGN, id, name: `A ${status} one`, status }));
    answer({ ...CAMPAIGN_PAGE, "GET /session": session, "GET /campaigns": states });
    const { user } = open("/campaigns");
    expect(await screen.findByRole("link", { name: "A running one" })).toBeVisible();
    expect(screen.getByRole("link", { name: "A awaiting one" })).toBeVisible();
    expect(screen.queryByRole("link", { name: "A paused one" })).not.toBeInTheDocument();
    expect(screen.queryByRole("link", { name: "A expired one" })).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Paused 1" }));
    expect(screen.getByRole("link", { name: "A paused one" })).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Active & Awaiting 2" }));
    expect(screen.queryByRole("link", { name: "A paused one" })).not.toBeInTheDocument();
  });

  test("zones can be sorted by how many banners they have", async () => {
    const zones = [2, 0, 1].map((banners, id) => ({ ...ZONE, id, name: `With ${banners}`, banners }));
    answer({ "GET /session": MANAGER, "GET /zones": zones });
    const { user } = open("/zones");
    await user.click(await screen.findByRole("button", { name: "Banners" }));
    expect(screen.getAllByRole("link", { name: /^With/ }).map(({ textContent }) => textContent)).toEqual([
      "With 0",
      "With 1",
      "With 2",
    ]);
    expect(screen.getByRole("link", { name: "1 banner" })).toHaveAttribute("href", "/zones/2/links");
  });

  const ZONE: ZoneItem = {
    id: 1,
    website_id: 1,
    website: "Daily News",
    name: "Top",
    description: "",
    kind: "banner",
    width: 468,
    height: 60,
    banners: 1,
    updated_at: "2026-12-18T09:30:00Z",
  };

  test("a problem before the question is shown", async () => {
    answer({
      "GET /session": MANAGER,
      "GET /zones": [ZONE],
      "GET /zones/1/usage": refusal(409, "Not at the moment"),
    });
    const { user } = open("/zones");
    await user.click(await screen.findByRole("checkbox", { name: "Top" }));
    await user.click(screen.getByRole("button", { name: "Delete" }));
    expect(await screen.findByText("Not at the moment")).toBeVisible();
  });

  test("what somebody else has deleted is gone as well", async () => {
    let zones = [ZONE];
    answer({
      "GET /session": MANAGER,
      "GET /zones": () => zones,
      "GET /zones/1/usage": refusal(404, "Not found"),
      "DELETE /zones/1": () => {
        zones = [];
        return refusal(404, "Not found");
      },
    });
    const { user } = open("/zones");
    await user.click(await screen.findByRole("checkbox", { name: "Top" }));
    await user.click(screen.getByRole("button", { name: "Delete" }));
    await user.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: "Delete" }));
    expect(await screen.findByText("Deleted")).toBeVisible();
    expect(await screen.findByText("No zones")).toBeVisible();
    expect(screen.queryByText("Not found")).not.toBeInTheDocument();
  });

  test("the last page is shown instead of one that is no longer there", async () => {
    const entry = {
      id: 1,
      at: "2026-12-01T10:00:00Z",
      username: "maria",
      action: "create",
      context: "campaign",
      context_id: 7,
      parent_id: null,
      name: "Winter jackets",
      fields: {},
    };
    answer({
      "GET /session": MANAGER,
      "GET /advertisers": [],
      "GET /websites": [],
      "GET /audit": { rows: [entry], total: 26 },
    });
    const { user } = open("/audit?page=9");
    expect(await screen.findByText("2 / 2")).toBeVisible();
    expect(screen.getByRole("button", { name: "Next" })).toBeDisabled();
    await user.click(screen.getByRole("button", { name: "Previous" }));
    expect(await screen.findByText("1 / 2")).toBeVisible();
  });
});

describe("what was looked at", () => {
  const PAUSED = { ...CAMPAIGN, id: 8, name: "Summer shirts", status: "paused" };

  test("a list is the same after coming back, until somebody logs out", async () => {
    answer({
      "GET /session": MANAGER,
      "DELETE /session": { url: null },
      "GET /campaigns": [CAMPAIGN, PAUSED],
      "GET /zones": [],
      "GET /setup": refusal(404, "Not found"),
    });
    const { user, router } = open("/campaigns");
    expect(await screen.findByRole("link", { name: "Summer shirts" })).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Active 1" }));
    expect(screen.queryByRole("link", { name: "Summer shirts" })).not.toBeInTheDocument();
    await router.navigate("/zones");
    await screen.findByText("No zones");
    await router.navigate("/campaigns");
    expect(await screen.findByRole("link", { name: "Winter jackets" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Active 1" })).toHaveAttribute("aria-pressed", "true");
    await user.click(screen.getByRole("button", { name: "MA maria" }));
    await user.click(await screen.findByRole("menuitem", { name: "Log out" }));
    await waitFor(() => expect(Object.keys(sessionStorage)).toEqual([]));
  });

  test("the audit trail can be about one campaign", async () => {
    const sent = answer({
      "GET /session": MANAGER,
      "GET /advertisers": [{ id: 1, name: "Alpine Outfitters" }],
      "GET /campaigns": [CAMPAIGN],
      "GET /websites": [],
      "GET /audit": { rows: [], total: 0 },
    });
    const { user } = open("/audit");
    // There are no campaigns to choose from without an advertiser.
    await user.click(await screen.findByRole("button", { name: "Advertiser: All advertisers" }));
    expect(screen.queryByRole("button", { name: /^Campaign/ })).not.toBeInTheDocument();
    await user.click(await screen.findByRole("option", { name: "Alpine Outfitters" }));
    await user.click(await screen.findByRole("button", { name: "Campaign: All campaigns" }));
    await user.click(await screen.findByRole("option", { name: "Winter jackets" }));
    await waitFor(() =>
      expect(sent.findLast(({ path }) => path.startsWith("/audit"))?.path).toContain("advertiser=1&campaign=7"),
    );
  });

  test("a search can be narrowed to a type, and leads to the statistics too", async () => {
    const found = [
      { kind: "campaign", id: 7, name: "Winter jackets", parent: "Alpine Outfitters", manager: "Northern Media" },
      { kind: "zone", id: 1, name: "Winter sports", parent: "Daily News", manager: "Northern Media" },
    ];
    const sent = answer({
      "GET /session": MANAGER,
      "GET /search": found,
      "PUT /session/object": MANAGER,
      "GET /statistics": refusal(403, "Not part of this test"),
    });
    const { user, router } = open("/search?query=winter");
    await user.selectOptions(await screen.findByLabelText("Type"), "Campaigns");
    expect(screen.queryByText("Winter sports")).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Statistics of Winter jackets" }));
    await waitFor(() => expect(router.state.location.pathname).toBe("/statistics/campaigns/7"));
    expect(sent.find(({ method }) => method === "PUT")?.body).toMatchObject({ kind: "campaign", id: 7 });
    expect(await screen.findByRole("heading", { level: 1, name: "No access" })).toBeVisible();
  });
});

describe("statistics", () => {
  const FIGURES = {
    requests: 10,
    impressions: 10,
    clicks: 1,
    ctr: 0.1,
    conversions: 0,
    pending_conversions: 0,
    impression_sr: 0,
    click_sr: 0,
    revenue: 0,
    basket_value: 0,
    items: 0,
    ecpm: 0,
    ecpc: 0,
    ecps: 0,
  };
  const statistics = (...rows: [string, string][]): Statistics => ({
    from: "2026-12-19",
    to: "2026-12-19",
    path: [],
    columns: ["impressions", "clicks"],
    rows: rows.map(([key, name]) => ({ key, name, ...FIGURES })),
    total: FIGURES,
  });

  test("going deeper keeps the period", async () => {
    answer({ "GET /session": MANAGER, "GET /statistics": statistics(["1", "Alpine Outfitters"]) });
    open("/statistics");
    const link = await screen.findByRole("link", { name: "Alpine Outfitters" });
    expect(link).toHaveAttribute("href", "/statistics/advertisers/1?period=today");
  });

  test("a period that is over is compared with as many days before it", async () => {
    const sent = answer({
      "GET /session": MANAGER,
      "GET /statistics": ({ path }) => {
        const all = statistics(["1", "Alpine Outfitters"]);
        if (!path.includes("to=2026-11-30")) return all;
        return { ...all, total: { ...FIGURES, impressions: 8, clicks: 2, ctr: 0.25 } };
      },
    });
    const { user, router } = open("/statistics?period=specific&from=2026-12-01&to=2026-12-03");
    expect(await screen.findByText("+25.0%")).toBeVisible();
    expect(screen.getByText("−50.0%")).toBeVisible();
    expect(screen.getAllByText(/vs previous 3 days/)).not.toHaveLength(0);
    expect(sent.map(({ path }) => path)).toContain(
      "/statistics?from=2026-11-28&to=2026-11-30&by=month",
    );
    // Today is not over, so nothing can be said about it yet.
    await user.click(screen.getByRole("button", { name: "Today" }));
    await waitFor(() => expect(router.state.location.search).toContain("period=today"));
    await waitFor(() => expect(screen.queryByText(/vs previous/)).not.toBeInTheDocument());
  });

  test("where a campaign was shown leads to the two of them together", async () => {
    const sent = answer({
      "GET /session": MANAGER,
      "GET /statistics": ({ path }) =>
        path.includes("by=website")
          ? statistics(["1", "Daily News"])
          : {
              ...statistics(["2026-12-19", "2026-12-19"]),
              path: [
                { kind: "campaign", id: 7, name: "Winter jackets" },
                ...(path.includes("website=1") ? [{ kind: "website", id: 1, name: "Daily News" }] : []),
              ],
            },
    });
    const { user } = open("/statistics/campaigns/7/distribution?period=yesterday");
    const website = await screen.findByRole("link", { name: "Daily News" });
    expect(website).toHaveAttribute("href", "/statistics/websites/1?period=yesterday&campaign=7");
    await user.click(website);
    expect(await screen.findByRole("heading", { level: 1, name: "Daily News" })).toBeVisible();
    expect(await screen.findByRole("link", { name: "Winter jackets" })).toHaveAttribute(
      "href",
      "/statistics/campaigns/7?period=yesterday",
    );
    // Every number of the page is about both.
    const asked = sent.filter(({ path }) => path.startsWith("/statistics?") && path.includes("website=1"));
    expect(asked.length).toBeGreaterThan(0);
    for (const { path } of asked) expect(path).toContain("campaign=7");
    // What is below it keeps the campaign too.
    expect(screen.getByRole("link", { name: "Zones" })).toHaveAttribute(
      "href",
      "/statistics/websites/1/breakdown?period=yesterday&campaign=7",
    );
    expect(screen.queryByRole("link", { name: "Campaign distribution" })).not.toBeInTheDocument();
  });

  test("the number of conversions leads to them", async () => {
    const data = statistics(["1", "Alpine Outfitters"], ["2", "Bike World"]);
    data.columns = ["impressions", "conversions"];
    data.rows[0] = { ...data.rows[0]!, conversions: 3 };
    answer({ "GET /session": MANAGER, "GET /statistics": data });
    open("/statistics?period=specific&from=2026-12-01&to=2026-12-19");
    expect(await screen.findByRole("link", { name: "3" })).toHaveAttribute(
      "href",
      "/statistics/conversions?period=specific&from=2026-12-01&to=2026-12-19&advertiser=1&status=approved",
    );
    // Nothing leads to no conversions.
    expect(within(screen.getByRole("row", { name: /Bike World/ })).getAllByRole("link")).toHaveLength(1);
  });

  test("the statistics can begin at a lower level", async () => {
    const sent = answer({ "GET /session": MANAGER, "GET /statistics": statistics(["7", "Winter jackets"]) });
    const { user } = open("/statistics");
    await user.selectOptions(await screen.findByLabelText("Level"), "Campaigns");
    expect(await screen.findByRole("table", { name: "Campaigns" })).toBeVisible();
    expect(sent.at(-1)?.path).toContain("by=campaign");
  });

  test("the period stays the same from page to page", async () => {
    const sent = answer({ "GET /session": MANAGER, "GET /statistics": statistics(["1", "Daily News"]) });
    const { user } = open("/statistics");
    await user.click(await screen.findByRole("button", { name: "Custom" }));
    await user.click(await screen.findByRole("button", { name: "Last month" }));
    await user.click(screen.getByRole("link", { name: "Websites & zones" }));
    expect(await screen.findByRole("table", { name: "Websites" })).toBeVisible();
    // What is chosen stays visible without opening anything.
    const period = within(screen.getByRole("group", { name: "Period" }));
    expect(period.getByRole("button", { name: "Last month" })).toHaveAttribute("aria-pressed", "true");
    const { from, to } = periodOf("last_month", today(MANAGER.preferences.timezone), 0);
    // The period before, for comparison, may be asked for before or after it.
    const asked = () => sent.map(({ path }) => path);
    await waitFor(() => expect(asked()).toContain(`/statistics?from=${from}&to=${to}&by=website`));
  });

  test("both days of a period can be chosen one after the other", async () => {
    const of = { ...statistics(["2026-12-19", "2026-12-19"]), path: [{ kind: "campaign", id: 7, name: "Winter jackets" }] };
    const second = later<typeof of>();
    const sent = answer({
      "GET /session": MANAGER,
      "GET /statistics": ({ path }) => (path.includes("from=2026-11-02") ? second.promise : of),
    });
    const { user } = open("/statistics/campaigns/7?period=all");
    await user.click(await screen.findByRole("button", { name: "All statistics" }));
    const from = await screen.findByRole("textbox", { name: "From" });
    await user.type(from, "2026-11-02");
    await user.tab();
    const asked = (days: string) =>
      waitFor(() => expect(sent.map(({ path }) => path)).toContainEqual(expect.stringContaining(days)));
    await asked("from=2026-11-02");
    // Also while the numbers of the first day are still on their way.
    expect(from).toBeVisible();
    second.finish(of);
    await user.type(screen.getByRole("textbox", { name: "To" }), "2026-11-09");
    await user.tab();
    await asked("from=2026-11-02&to=2026-11-09");
    expect(from).toBeVisible();
  });

  test("what has no zone any more leads nowhere", async () => {
    const rows = statistics(["1", "Daily News"], ["0", "Direct selection"], ["-1", "Deleted websites"]);
    answer({ "GET /session": MANAGER, "GET /statistics": rows });
    open("/statistics/inventory");
    expect(await screen.findByRole("link", { name: "Daily News" })).toBeVisible();
    for (const name of ["Direct selection", "Deleted websites"]) {
      expect(screen.getByText(name)).toBeVisible();
      expect(screen.queryByRole("link", { name })).not.toBeInTheDocument();
      expect(screen.queryByRole("button", { name: `Zones of ${name}` })).not.toBeInTheDocument();
    }
  });
});

describe("conversions", () => {
  const CONVERSION = {
    id: 5,
    converted_at: "2026-12-19T12:00:00Z",
    status: "approved",
    kind: "sale",
    tracker_id: 1,
    tracker: "Checkout",
    campaign_id: 7,
    campaign: "Winter jackets",
    banner: "Jackets",
    website: "Daily News",
    zone: "Top",
    action: "click",
    action_at: "2026-12-17T07:00:00Z",
    ip: "",
    country: "SE",
    language: "sv-SE",
    host: "",
    browser: "Chrome 120.0",
    os: "",
    comment: "",
    values: [],
  };

  test("limits are shown and can be removed", async () => {
    const path = [{ kind: "campaign", id: 7, name: "Winter jackets" }];
    const sent = answer({
      "GET /session": MANAGER,
      "GET /conversions": ({ path: address }) => ({
        from: "2026-12-19",
        to: "2026-12-19",
        path: address.includes("campaign=7") ? path : [],
        rows: [CONVERSION],
        total: 1,
      }),
    });
    const { user } = open("/statistics/conversions?campaign=7&hour=9");
    const limit = await screen.findByRole("button", { name: "Remove Campaign: Winter jackets" });
    expect(sent.at(-1)?.path).toContain("campaign=7&hour=9");
    expect(screen.getByRole("button", { name: "Remove Hour: 09" })).toBeVisible();
    await user.click(limit);
    await waitFor(() => expect(limit).not.toBeInTheDocument());
    expect(sent.at(-1)?.path).not.toContain("campaign=");
    expect(sent.at(-1)?.path).toContain("hour=9");
  });

  test("the details say how long it took", async () => {
    answer({
      "GET /session": MANAGER,
      "GET /conversions": { from: "2026-12-19", to: "2026-12-19", path: [], rows: [CONVERSION], total: 1 },
    });
    const { user } = open("/statistics/conversions");
    await user.click(await screen.findByRole("button", { name: "Details of conversion 5" }));
    expect(screen.getByText("2 d 5 h")).toBeVisible();
    expect(screen.getByText("Sweden")).toBeVisible();
    expect(screen.getByText("Chrome 120.0")).toBeVisible();
    expect(screen.queryByText("Host name")).not.toBeInTheDocument();
  });
});

describe("tags", () => {
  test("only codes that are allowed are offered", async () => {
    const zone = (kind: string) => ({
      id: 1,
      website_id: 1,
      website: "Daily News",
      form: { name: "Top", description: "", kind, width: 468, height: 60, comments: "" },
      advanced: {},
    });
    const features = { ...MANAGER.features, disabled_tags: ["async" as const, "email" as const] };
    let kind = "banner";
    const sent = answer({
      "GET /session": { ...MANAGER, features },
      "GET /zones/1": () => zone(kind) as never,
      "GET /zones": [],
      "GET /zones/1/tags/javascript": { code: "<script></script>" },
    });
    const { unmount } = open("/zones/1/tags");
    const type = await screen.findByRole("combobox", { name: "Type" });
    expect(type).toHaveDisplayValue("JavaScript");
    expect(within(type).queryByRole("option", { name: "Asynchronous JavaScript" })).not.toBeInTheDocument();
    await waitFor(() => expect(sent.some(({ path }) => path.includes("/tags/javascript"))).toBe(true));
    unmount();
    kind = "email";
    open("/zones/1/tags");
    expect(await screen.findByText("No allowed codes")).toBeVisible();
    expect(sent.some(({ path }) => path.includes("/tags/async"))).toBe(false);
  });

  test("a code can only be copied once it has all options", async () => {
    const changed = later<object>();
    answer({
      "GET /session": MANAGER,
      "GET /zones/1": {
        id: 1,
        website_id: 1,
        website: "Daily News",
        form: { name: "Top", description: "", kind: "banner", width: 468, height: 60, comments: "" },
        advanced: {},
      },
      "GET /zones": [],
      "GET /zones/1/tags/async": ({ path }) =>
        path.includes("source=news") ? (changed.promise as Promise<Response>) : { code: "<ins></ins>" },
    });
    const { user } = open("/zones/1/tags");
    const copy = await screen.findByRole("button", { name: "Copy to clipboard" });
    expect(copy).toBeEnabled();
    await user.type(screen.getByLabelText("Source"), "news");
    expect(copy).toBeDisabled();
    changed.finish({ code: "<ins data-source=news></ins>" });
    await waitFor(() => expect(copy).toBeEnabled());
    expect(screen.getByRole("textbox", { name: "Code" })).toHaveValue("<ins data-source=news></ins>");
  });

  test("the script of asynchronous tags is apart from the code of the zone", async () => {
    answer({
      "GET /session": MANAGER,
      "GET /zones/1": {
        id: 1,
        website_id: 1,
        website: "Daily News",
        form: { name: "Top", description: "", kind: "banner", width: 468, height: 60, comments: "" },
        advanced: {},
      },
      "GET /zones": [],
      "GET /zones/1/tags/async": { header: "<script async></script>", code: "<ins></ins>" },
      "GET /zones/1/tags/iframe": { header: null, code: "<iframe></iframe>" },
    });
    const { user } = open("/zones/1/tags");
    expect(await screen.findByRole("heading", { name: "Once per page, in the head" })).toBeVisible();
    expect(screen.getByRole("textbox", { name: "Code for the head" })).toHaveValue("<script async></script>");
    expect(screen.getByRole("textbox", { name: "Code" })).toHaveValue("<ins></ins>");

    await user.selectOptions(screen.getByRole("combobox", { name: "Type" }), "iframe");
    await waitFor(() => expect(screen.getByRole("textbox", { name: "Code" })).toHaveValue("<iframe></iframe>"));
    expect(screen.queryByRole("heading", { name: "Once per page, in the head" })).not.toBeInTheDocument();
  });

  test("codes of other networks wait for a conversion unless told otherwise", async () => {
    const tracker = {
      id: 1,
      advertiser_id: 1,
      name: "Order",
      description: "",
      status: "approved",
      kind: "sale",
      view_window: 0,
      click_window: 0,
      link_campaigns: false,
      variable_method: "js",
    };
    answer({
      "GET /session": MANAGER,
      "GET /trackers/1": tracker,
      "GET /trackers": [tracker],
      "GET /advertisers/1": { id: 1, account_id: 3, name: "Alpine Outfitters" },
      "GET /trackers/1/codes": { codes: [{ code: "<i></i>", paused: false }] },
      "GET /trackers/1/tags/javascript": ({ path }) => ({
        code: path.includes("append=1") ? "always" : "after a conversion",
      }),
      "GET /trackers/1/tags/image": { code: "image" },
    });
    const { user } = open("/trackers/1/tags");
    expect(await screen.findByRole("textbox", { name: "Code" })).toHaveValue("after a conversion");
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    await user.click(screen.getByRole("checkbox", { name: "Append codes without a conversion too" }));
    await waitFor(() => expect(screen.getByRole("textbox", { name: "Code" })).toHaveValue("always"));

    await user.selectOptions(screen.getByRole("combobox", { name: "Type" }), "image");
    expect(await screen.findByRole("alert")).toHaveTextContent("Codes are only appended by the JavaScript tag");
    expect(screen.queryByRole("checkbox")).not.toBeInTheDocument();
  });
});

describe("what a form asks for", () => {
  test("an advertiser needs an address only for emails", async () => {
    const sent = answer({ "GET /session": MANAGER, "POST /advertisers": { id: 5 }, "GET /advertisers/5/campaigns": [] });
    const { user } = open("/advertisers/new");
    const email = await screen.findByRole("textbox", { name: /^Email/ });
    expect(email).not.toBeRequired();
    const report = screen.getByRole("checkbox", { name: "Email campaign delivery reports" });
    await user.click(screen.getByText("Email campaign delivery reports"));
    expect(report).toBeChecked();
    expect(email).toBeRequired();
    await user.click(report);
    expect(email).not.toBeRequired();
    expect(sent.some(({ method }) => method === "POST")).toBe(false);
  });

  test("a problem is shown at the field it is about, not at one with a similar name", async () => {
    const fields = { "video.alternatives.1.url": "Required", click_url: "Not valid", "video.duration_seconds": "Required" };
    answer({
      ...CAMPAIGN_PAGE,
      "GET /banners": [],
      "POST /banners": refusal(422, "Please check the marked fields", fields),
    });
    const { user } = open("/banners/new?campaign=7");
    await user.selectOptions(await screen.findByLabelText("Type"), "Overlay video");
    await user.click(screen.getByRole("radio", { name: "Video URL" }));
    await user.click(screen.getByRole("button", { name: "Add format" }));
    await user.click(screen.getByRole("button", { name: "Add format" }));
    await user.click(screen.getByRole("button", { name: "Add banner" }));
    const duration = screen.getByRole("textbox", { name: /^Duration/ });
    await waitFor(() => expect(duration).toBeInvalid());
    expect(screen.getByRole("textbox", { name: "URL of format 2" })).toBeInvalid();
    expect(screen.getByRole("textbox", { name: "URL of format 1" })).toBeValid();
    expect(screen.getByRole("textbox", { name: "Destination URL" })).toBeInvalid();
    expect(screen.getByRole("textbox", { name: "Destination URL of the video" })).toBeValid();
  });

  test("a video is uploaded, and says itself how long it is", async () => {
    const metadata = { duration: 12.4, videoWidth: 1280, videoHeight: 720 };
    for (const [name, value] of Object.entries(metadata)) {
      vi.spyOn(HTMLVideoElement.prototype, name as "duration", "get").mockReturnValue(value);
    }
    vi.spyOn(URL, "createObjectURL").mockReturnValue("blob:ad");
    vi.spyOn(URL, "revokeObjectURL").mockReturnValue();
    const create = vi.spyOn(document, "createElement");
    answer({ ...CAMPAIGN_PAGE, "GET /banners": [] });
    // Files of jsdom cannot be sent.
    const send = globalThis.fetch;
    let parts = new FormData();
    vi.spyOn(globalThis, "fetch").mockImplementation((path, init) => {
      if (!(init?.body instanceof FormData)) return send(path, init);
      parts = init.body;
      return Promise.resolve(Response.json({ message: "Enough", fields: {} }, { status: 422 }));
    });
    const { user } = open("/banners/new?campaign=7");
    await user.selectOptions(await screen.findByLabelText("Type"), "Inline video");
    const file = screen.getByLabelText(/^Video/, { selector: "input[type=file]" });
    expect(file).toBeRequired();
    await user.upload(file, new File(["x".repeat(1_550_000)], "ad.mp4", { type: "video/mp4" }));
    const index = create.mock.calls.findLastIndex(([tag]) => tag === "video");
    const video = create.mock.results[index]?.value as HTMLVideoElement;
    act(() => void video.dispatchEvent(new Event("loadedmetadata")));
    expect(screen.getByRole("textbox", { name: /^Duration/ })).toHaveValue("12");
    expect(screen.getByRole("textbox", { name: "Bitrate" })).toHaveValue("1000");
    expect(screen.getByRole("textbox", { name: "Width" })).toHaveValue("1280");
    await user.click(screen.getByRole("button", { name: "Add banner" }));
    await screen.findByText("Enough");
    expect(parts.get("video_file")).toHaveProperty("name", "ad.mp4");
    expect(JSON.parse(String(parts.get("form")))).toMatchObject({ video: { source: "upload", duration_seconds: 12 } });
  });
});

describe("geotargeting", () => {
  const ADMIN: Current = { ...MANAGER, account: { ...MANAGER.account, kind: "admin", entity_id: null }, is_admin: true };
  const NOTHING = { databases: [], account_id: "", has_license_key: false, checked_at: null, problem: "", is_fixed: false };

  test("an account at MaxMind is all it takes", async () => {
    const answers = {
      "GET /session": ADMIN,
      "GET /settings/geotargeting": NOTHING,
      "PUT /settings/geotargeting": refusal(422, "Please check the marked fields", { license_key: "Not accepted" }),
    };
    const sent = answer(answers);
    const { user, unmount } = open("/settings/geotargeting");
    expect(await screen.findByText("No databases")).toBeVisible();
    const key = screen.getByLabelText(/^License key/);
    expect(key).not.toBeRequired();
    await user.type(screen.getByRole("textbox", { name: /^Account ID/ }), "42");
    expect(key).toBeRequired();
    await user.type(key, "secret");
    await user.click(screen.getByRole("button", { name: "Save changes" }));
    expect(await screen.findByText("Not accepted")).toBeVisible();
    expect(sent.findLast(({ method }) => method === "PUT")?.body).toEqual({ account_id: "42", license_key: "secret" });
    unmount();

    const databases = [{ file: null, state: "open", kind: "GeoLite2-City", built_at: "2026-12-18T10:00:00Z" }];
    const problem = "MaxMind allows no more downloads today";
    const checked_at = "2026-12-20T10:00:00Z";
    answer({ ...answers, "GET /settings/geotargeting": { ...NOTHING, databases, account_id: "42", has_license_key: true, checked_at, problem } });
    open("/settings/geotargeting");
    expect(await screen.findByText("GeoLite2-City")).toBeVisible();
    expect(screen.getByText(/no more downloads today/)).toBeVisible();
    expect(screen.getByLabelText(/^License key/)).not.toBeRequired();
  });

  test("an account that comes with the server cannot be changed", async () => {
    const databases = [{ file: null, state: "open", kind: "GeoLite2-City", built_at: "2026-12-18T10:00:00Z" }];
    answer({
      "GET /session": ADMIN,
      "GET /settings/geotargeting": { ...NOTHING, databases, account_id: "42", has_license_key: true, is_fixed: true },
    });
    open("/settings/geotargeting");
    expect(await screen.findByText("GeoLite2-City")).toBeVisible();
    expect(screen.getByText("42")).toBeVisible();
    expect(screen.getByText("Set")).toBeVisible();
    expect(screen.queryByRole("textbox")).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Save changes" })).not.toBeInTheDocument();
  });

  test("without a database no rule about places is offered, and old ones are marked", async () => {
    const rules: Rule[] = [{ logical: "and", type: "country", op: "any_of", values: ["SE"] }];
    const session = { ...MANAGER, features: { ...MANAGER.features, geo: [] } };
    answer({
      ...CAMPAIGN_PAGE,
      "GET /session": session,
      "GET /banners/3": BANNER,
      "GET /banners": [],
      "GET /banners/3/rules": { rules, total_cap: 0, session_cap: 0, block_seconds: 0 },
    });
    open("/banners/3/rules");
    const add = await screen.findByRole("combobox", { name: "Add a rule" });
    expect(within(add).queryByRole("option", { name: "Country" })).not.toBeInTheDocument();
    expect(within(add).getByRole("option", { name: "Hostname" })).toBeInTheDocument();
    expect(screen.getByText("No geotargeting database")).toBeVisible();
  });
});
