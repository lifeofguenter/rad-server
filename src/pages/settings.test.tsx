import { screen, waitFor, within } from "@testing-library/react";
import { describe, expect, test } from "vitest";

import type { Current } from "@/api/types/Current";
import type { GeotargetingView } from "@/api/types/GeotargetingView";
import type { Settings } from "@/api/types/Settings";
import type { SettingsView } from "@/api/types/SettingsView";
import { answer, MANAGER, open, refusal, type Sent } from "@/test/app";

const ADMIN: Current = {
  ...MANAGER,
  is_admin: true,
  account: { id: 1, kind: "admin", name: "Administrator account", entity_id: null, has_other_accounts: true },
};

/** What the frame of an administrator asks for. */
const AS_ADMIN = { "GET /session": ADMIN, "GET /session/accounts": [] };

const SETTINGS: Settings = {
  delivery: {
    check_direct: false,
    offer_direct: true,
    ecpm_selection_rate: 0.5,
    control_on_pure_cpm: false,
    click_url_validity: 0,
    view_url_validity: 0,
    link_rel: "nofollow",
  },
  banners: { disabled_kinds: ["text"], disabled_tags: [] },
  logging: {
    requests: true,
    impressions: true,
    clicks: true,
    conversions: true,
    view_window: 3600,
    click_window: 86_400,
    click_block_seconds: 0,
    block_inactive: false,
    reverse_lookup: false,
    anonymise_ip: false,
    identify_viewers: true,
    ignore_hosts: [],
    ignore_user_agents: [],
    only_user_agents: [],
  },
  priority: {
    interval_minutes: 60,
    overdelivery_percent: 10,
    default_click_ratio: 0.005,
    default_conversion_ratio: 0.0001,
    ratio_impressions: 10_000,
    ratio_days: 7,
  },
  cookies: { enabled: true, domain: "", lifetime_seconds: 2_592_000, max_size: 2048 },
  fallback: { image_url: "", unknown_zone_html: "", paused_account_html: "", inactive_account_html: "" },
  email: {
    from_name: "Ad Operations",
    from_address: "ads@example.com",
    from_company: "",
    use_manager_details: true,
    log_outgoing: false,
    enabled: true,
  },
  security: { password_min_length: 12, link_existing_users: false },
  interface: { application_name: "", support_url: "" },
};

const VIEW: SettingsView = {
  settings: SETTINGS,
  delivery_url: "https://ads.example",
  admin_url: "https://admin.example",
  can_send_email: true,
  fixed_sender: null,
};

type User = ReturnType<typeof open>["user"];

/** Saves the form, and gives what was sent once everything is loaded again. */
async function save(user: User, sent: Sent[]) {
  const saves = () => sent.filter(({ method }) => method === "PUT");
  const before = saves().length;
  const button = screen.getByRole("button", { name: "Save changes" });
  await user.click(button);
  await waitFor(() => expect(saves()).toHaveLength(before + 1));
  await waitFor(() => expect(button).toBeEnabled());
  return saves().at(-1)?.body;
}

async function retype(user: User, field: HTMLElement, text: string) {
  await user.clear(field);
  await user.type(field, text);
}

describe("global settings", () => {
  test("begin with the delivery, and only send the section that is shown", async () => {
    const sent = answer({ ...AS_ADMIN, "GET /settings": VIEW, "PUT /settings": {} });
    const { user, router } = open("/settings");
    expect(await screen.findByRole("heading", { level: 1, name: "Banner delivery" })).toBeVisible();
    expect(router.state.location.pathname).toBe("/settings/delivery");
    expect(screen.getByText("https://ads.example")).toBeVisible();
    await retype(user, screen.getByRole("textbox", { name: "Rel attribute of links" }), "sponsored");
    await retype(user, screen.getByRole("textbox", { name: "Share of requests ordered by eCPM" }), "0.25");
    await user.type(screen.getByRole("textbox", { name: "Default image URL" }), "https://ads.example/blank.gif");
    await user.type(screen.getByRole("textbox", { name: "Domain" }), "example.com");
    expect(await save(user, sent)).toEqual({
      delivery: { ...SETTINGS.delivery, link_rel: "sponsored", ecpm_selection_rate: 0.25 },
      fallback: { ...SETTINGS.fallback, image_url: "https://ads.example/blank.gif" },
      cookies: { ...SETTINGS.cookies, domain: "example.com" },
    });
  });

  test("allow every type of banner and code that is not stored as disabled", async () => {
    const sent = answer({ ...AS_ADMIN, "GET /settings": VIEW, "PUT /settings": {} });
    const { user } = open("/settings/banners");
    const kinds = within(await screen.findByRole("group", { name: "Allowed banner types" }));
    expect(kinds.getByRole("checkbox", { name: "Generic text" })).not.toBeChecked();
    expect(kinds.getByRole("checkbox", { name: "HTML5" })).toBeChecked();
    await user.click(kinds.getByRole("checkbox", { name: "Generic text" }));
    await user.click(kinds.getByRole("checkbox", { name: "HTML5" }));
    const tags = within(screen.getByRole("group", { name: "Allowed invocation codes" }));
    await user.click(tags.getByRole("checkbox", { name: "VAST" }));
    expect(await save(user, sent)).toEqual({ banners: { disabled_kinds: ["html5"], disabled_tags: ["vast"] } });
  });

  test("say at the types which of them the server refuses", async () => {
    const problem = { disabled_kinds: "At least one is needed", disabled_tags: "Not this one" };
    answer({ ...AS_ADMIN, "GET /settings": VIEW, "PUT /settings": refusal(422, "Please check the marked fields", problem) });
    const { user } = open("/settings/banners");
    const kinds = within(await screen.findByRole("group", { name: "Allowed banner types" }));
    await user.click(screen.getByRole("button", { name: "Save changes" }));
    expect(await kinds.findByText("At least one is needed")).toBeVisible();
    const tags = within(screen.getByRole("group", { name: "Allowed invocation codes" }));
    expect(tags.getByText("Not this one")).toBeVisible();
  });

  test("of the logging take periods and lists of lines", async () => {
    const sent = answer({ ...AS_ADMIN, "GET /settings": VIEW, "PUT /settings": {} });
    const { user } = open("/settings/logging");
    const views = within(await screen.findByRole("group", { name: "Count views as a conversion within" }));
    expect(views.getByRole("textbox", { name: "hours" })).toHaveValue("1");
    await retype(user, views.getByRole("textbox", { name: "minutes" }), "30");
    await user.click(screen.getByRole("checkbox", { name: "Anonymise IP addresses" }));
    await user.type(screen.getByRole("textbox", { name: "IP addresses and host names" }), "192.0.2.1{Enter}bot.example");
    await user.type(screen.getByRole("textbox", { name: "Only log these user agents" }), "Firefox");
    expect(await save(user, sent)).toEqual({
      logging: {
        ...SETTINGS.logging,
        view_window: 5400,
        anonymise_ip: true,
        ignore_hosts: ["192.0.2.1", "bot.example"],
        only_user_agents: ["Firefox"],
      },
    });
  });

  test("of emails say whether a mail server is there", async () => {
    const sent = answer({ ...AS_ADMIN, "GET /settings": VIEW, "PUT /settings": {} });
    const { user, unmount } = open("/settings/email");
    const name = await screen.findByRole("textbox", { name: "From name" });
    expect(screen.getByText("Configured")).toBeVisible();
    await retype(user, name, "Ads");
    await user.type(screen.getByRole("textbox", { name: "From company" }), "Northern Media");
    expect(await save(user, sent)).toEqual({
      email: { ...SETTINGS.email, from_name: "Ads", from_company: "Northern Media" },
    });
    unmount();

    const fixed_sender = "Ad Server <noreply@example.com>";
    answer({ ...AS_ADMIN, "GET /settings": { ...VIEW, can_send_email: false, fixed_sender } });
    open("/settings/email");
    expect(await screen.findByText(fixed_sender)).toBeVisible();
    expect(screen.getByText("Missing")).toBeVisible();
    expect(screen.queryByRole("textbox", { name: "From name" })).not.toBeInTheDocument();
    expect(screen.queryByRole("textbox", { name: "From address" })).not.toBeInTheDocument();
  });

  test("of the maintenance send the interval as a number", async () => {
    const sent = answer({ ...AS_ADMIN, "GET /settings": VIEW, "PUT /settings": {} });
    const { user } = open("/settings/maintenance");
    const interval = await screen.findByRole("combobox", { name: "Operation interval in minutes" });
    expect(interval).toHaveDisplayValue("60");
    await user.selectOptions(interval, "15");
    await retype(user, screen.getByRole("textbox", { name: "Days used for own ratios" }), "14");
    expect(await save(user, sent)).toEqual({ priority: { ...SETTINGS.priority, interval_minutes: 15, ratio_days: 14 } });
  });

  test("of security and the interface are saved by section", async () => {
    const sent = answer({ ...AS_ADMIN, "GET /settings": VIEW, "PUT /settings": {} });
    const { user, router } = open("/settings/security");
    await retype(user, await screen.findByRole("textbox", { name: "Minimum length of passwords" }), "16");
    await user.click(screen.getByRole("checkbox", { name: "Let managers add users of other accounts to their own" }));
    expect(await save(user, sent)).toEqual({ security: { password_min_length: 16, link_existing_users: true } });

    await router.navigate("/settings/interface");
    expect(await screen.findByText("https://admin.example")).toBeVisible();
    await user.type(screen.getByRole("textbox", { name: "Application name" }), "Northern Ads");
    expect(await save(user, sent)).toEqual({ interface: { application_name: "Northern Ads", support_url: "" } });
  });
});

describe("geotargeting", () => {
  const NOTHING: GeotargetingView = {
    databases: [],
    account_id: "",
    has_license_key: false,
    checked_at: null,
    problem: "",
    is_fixed: false,
  };

  test("lists the databases and what became of each of them", async () => {
    answer({
      ...AS_ADMIN,
      "GET /settings/geotargeting": {
        ...NOTHING,
        databases: [
          { file: "/data/GeoLite2-City.mmdb", state: "open", kind: "GeoLite2-City", built_at: "2026-12-18T10:00:00Z" },
          { file: "/data/GeoIP2-ISP.mmdb", state: "missing", kind: null, built_at: null },
          { file: null, state: "unreadable", kind: "GeoLite2-ASN", built_at: null },
        ],
        problem: "The license key was not accepted",
      },
    });
    open("/settings/geotargeting");
    const databases = within(await screen.findByRole("region", { name: "Databases" }));
    /** What is said about a database, next to its name. */
    const about = (name: string) => databases.getByText(name).nextElementSibling?.textContent;
    expect(about("GeoLite2-City")).toBe("In use /data/GeoLite2-City.mmdb (2026-12-18 10:00)");
    // A database that is not there has no name of its own.
    expect(about("Database")).toBe("Missing /data/GeoIP2-ISP.mmdb ");
    expect(about("GeoLite2-ASN")).toBe("Cannot be read  ");
    // There is no time for a problem that was never checked.
    expect(screen.getByRole("alert")).toHaveTextContent(/^The license key was not accepted$/);
  });

  test("a saved key is kept unless another one is typed", async () => {
    const sent = answer({
      ...AS_ADMIN,
      "GET /settings/geotargeting": { ...NOTHING, has_license_key: true },
      "PUT /settings/geotargeting": NOTHING,
    });
    const { user } = open("/settings/geotargeting");
    expect(await screen.findByText("No databases")).toBeVisible();
    const account = screen.getByRole("textbox", { name: "Account ID" });
    const key = screen.getByLabelText("License key");
    expect(key).toHaveAttribute("placeholder", "Saved");
    // A key needs an account, but the account can use the key that is there.
    await user.type(key, "secret");
    expect(account).toBeRequired();
    await user.clear(key);
    expect(account).not.toBeRequired();
    await user.type(account, "42");
    expect(key).not.toBeRequired();
    expect(await save(user, sent)).toEqual({ account_id: "42", license_key: "" });
    await user.type(key, "another secret");
    expect(await save(user, sent)).toEqual({ account_id: "42", license_key: "another secret" });
    expect(key).toHaveValue("");
  });

  test("a problem says when it was found", async () => {
    answer({
      ...AS_ADMIN,
      "GET /settings/geotargeting": {
        ...NOTHING,
        problem: "MaxMind allows no more downloads today",
        checked_at: "2026-12-20T10:00:00Z",
      },
    });
    open("/settings/geotargeting");
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "MaxMind allows no more downloads today (2026-12-20 10:00)",
    );
  });

  test("an account that comes with the server cannot be changed", async () => {
    answer({
      ...AS_ADMIN,
      "GET /settings/geotargeting": { ...NOTHING, account_id: "42", has_license_key: true, is_fixed: true },
    });
    open("/settings/geotargeting");
    const account = within(await screen.findByRole("region", { name: "MaxMind account" }));
    expect(account.getByText("Account ID").nextElementSibling).toHaveTextContent("42");
    expect(account.getByText("License key").nextElementSibling).toHaveTextContent("Set");
    expect(screen.queryByRole("textbox")).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Save changes" })).not.toBeInTheDocument();
  });

  test("a server problem is shown instead of the databases", async () => {
    answer({ ...AS_ADMIN, "GET /settings/geotargeting": refusal(403, "Only for administrators") });
    open("/settings/geotargeting");
    expect(await screen.findByText("Only for administrators")).toBeVisible();
    expect(screen.queryByRole("region", { name: "Databases" })).not.toBeInTheDocument();
  });
});
