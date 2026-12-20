import { screen, waitFor, within } from "@testing-library/react";
import { describe, expect, test } from "vitest";

import type { AccountPreferences } from "@/api/types/AccountPreferences";
import type { Preferences } from "@/api/types/Preferences";
import { answer, MANAGER, open, type Sent } from "@/test/app";

const VALUES: Preferences = MANAGER.preferences;

const EVERYTHING = Object.keys(VALUES);

const preferences = (editable = EVERYTHING): AccountPreferences => ({
  values: VALUES,
  editable,
  timezones: ["Europe/Stockholm", "UTC"],
});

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

/** The statistics columns, in their order, and which of them are shown. */
function columns() {
  const list = screen.getByText("Statistics columns").nextElementSibling as HTMLElement;
  return within(list)
    .getAllByRole("checkbox")
    .map((box) => `${(box as HTMLInputElement).checked ? "+" : "-"} ${box.closest("label")?.textContent}`);
}

describe("account preferences", () => {
  test("begin with the user interface, where the statistics columns are put in order", async () => {
    const sent = answer({ "GET /session": MANAGER, "GET /preferences": preferences(), "PUT /preferences": {} });
    const { user, router } = open("/preferences");
    expect(await screen.findByRole("heading", { level: 1, name: "User interface" })).toBeVisible();
    expect(router.state.location.pathname).toBe("/preferences/interface");
    await screen.findByText("Statistics columns");
    expect(columns().slice(0, 4)).toEqual(["+ Impressions", "+ Clicks", "+ Click-through ratio", "- Requests"]);
    expect(screen.getByRole("button", { name: "Move Impressions up" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Move Click-through ratio down" })).toBeDisabled();
    // Columns that are not shown have no place.
    expect(screen.queryByRole("button", { name: "Move Requests up" })).not.toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Move Clicks up" }));
    await user.click(screen.getByRole("button", { name: "Move Impressions down" }));
    await user.click(screen.getByRole("checkbox", { name: "Requests" }));
    await user.click(screen.getByRole("checkbox", { name: "Click-through ratio" }));
    expect(columns().slice(0, 4)).toEqual(["+ Clicks", "+ Impressions", "+ Requests", "- Click-through ratio"]);

    await user.selectOptions(screen.getByRole("combobox", { name: "First day of the week" }), "Sunday");
    const decimals = screen.getByRole("textbox", { name: "Decimals of percentages" });
    await user.clear(decimals);
    await user.type(decimals, "1");
    await user.click(screen.getByRole("checkbox", { name: "Hide inactive items by default" }));
    // Only what is on the page is sent.
    expect(await save(user, sent)).toEqual({
      show_entity_id: false,
      hide_inactive: true,
      week_start_day: 0,
      percentage_decimals: 1,
      statistics_columns: ["clicks", "impressions", "requests"],
    });
  });

  test("leave out what the account cannot change", async () => {
    const editable = EVERYTHING.filter(
      (name) =>
        ![
          "statistics_columns",
          "default_banner_weight",
          "contract_ecpm_enabled",
          "warn_email_admin",
          "warn_email_manager",
        ].includes(name),
    );
    const sent = answer({ "GET /session": MANAGER, "GET /preferences": preferences(editable), "PUT /preferences": {} });
    const { user, router } = open("/preferences/interface");
    expect(await screen.findByRole("textbox", { name: "Decimals of percentages" })).toBeVisible();
    expect(screen.queryByText("Statistics columns")).not.toBeInTheDocument();
    expect(await save(user, sent)).toEqual({
      show_entity_id: false,
      hide_inactive: false,
      week_start_day: 1,
      percentage_decimals: 2,
    });

    await router.navigate("/preferences/banners");
    const image = await screen.findByRole("textbox", { name: "Default image URL" });
    expect(screen.queryByRole("textbox", { name: "Default banner weight" })).not.toBeInTheDocument();
    await user.type(image, "https://ads.example/blank.gif");
    expect(await save(user, sent)).toEqual({
      default_banner_image_url: "https://ads.example/blank.gif",
      default_banner_destination_url: "",
    });

    await router.navigate("/preferences/campaigns");
    expect(await screen.findByRole("textbox", { name: "Default campaign weight" })).toBeVisible();
    expect(screen.queryByRole("checkbox", { name: /eCPM/ })).not.toBeInTheDocument();

    await router.navigate("/preferences/email");
    expect(await screen.findByRole("region", { name: "Advertiser email warnings" })).toBeVisible();
    expect(screen.queryByRole("region", { name: "Administrator email warnings" })).not.toBeInTheDocument();
    expect(screen.queryByRole("region", { name: "Manager email warnings" })).not.toBeInTheDocument();
  });

  test("of banners, campaigns and emails are saved by section", async () => {
    const sent = answer({ "GET /session": MANAGER, "GET /preferences": preferences(), "PUT /preferences": {} });
    const { user, router } = open("/preferences/banners");
    const weight = await screen.findByRole("textbox", { name: "Default banner weight" });
    await user.clear(weight);
    await user.type(weight, "3");
    expect(await save(user, sent)).toEqual({
      default_banner_image_url: "",
      default_banner_destination_url: "",
      default_banner_weight: 3,
    });

    await router.navigate("/preferences/campaigns");
    expect(await screen.findByRole("heading", { level: 1, name: "Campaigns" })).toBeVisible();
    await user.click(
      screen.getByRole("checkbox", { name: "Let remaining contract impressions compete with remnant campaigns by eCPM" }),
    );
    expect(await save(user, sent)).toEqual({ default_campaign_weight: 1, contract_ecpm_enabled: true });

    await router.navigate("/preferences/email");
    const manager = within(await screen.findByRole("region", { name: "Manager email warnings" }));
    expect(screen.getByRole("region", { name: "Administrator email warnings" })).toBeVisible();
    expect(screen.getByRole("region", { name: "Advertiser email warnings" })).toBeVisible();
    await user.click(manager.getByRole("checkbox", { name: "Warn when a campaign is about to end" }));
    const days = manager.getByRole("textbox", { name: "Days left" });
    await user.clear(days);
    await user.type(days, "3");
    expect(await save(user, sent)).toEqual({
      warn_email_admin: false,
      warn_email_admin_impression_limit: 100,
      warn_email_admin_day_limit: 1,
      warn_email_manager: true,
      warn_email_manager_impression_limit: 100,
      warn_email_manager_day_limit: 3,
      warn_email_advertiser: false,
      warn_email_advertiser_impression_limit: 100,
      warn_email_advertiser_day_limit: 1,
    });
  });

  test("of trackers and the timezone are saved by section", async () => {
    const sent = answer({ "GET /session": MANAGER, "GET /preferences": preferences(), "PUT /preferences": {} });
    const { user, router } = open("/preferences/trackers");
    const status = await screen.findByRole("combobox", { name: "Default status" });
    expect(within(status).getAllByRole("option").map(({ textContent }) => textContent)).toEqual([
      "Ignored",
      "Pending",
      "Approved",
    ]);
    await user.selectOptions(status, "Pending");
    await user.selectOptions(screen.getByRole("combobox", { name: "Default type" }), "Lead");
    await user.click(screen.getByRole("checkbox", { name: "Link new campaigns to trackers by default" }));
    expect(await save(user, sent)).toEqual({
      tracker_default_status: "pending",
      tracker_default_kind: "lead",
      tracker_link_campaigns: true,
    });

    await router.navigate("/preferences/timezone");
    await user.selectOptions(await screen.findByRole("combobox", { name: "Timezone" }), "UTC");
    expect(await save(user, sent)).toEqual({ timezone: "UTC" });
  });
});
