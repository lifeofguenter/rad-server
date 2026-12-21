import { screen, waitFor, within } from "@testing-library/react";
import { describe, expect, test } from "vitest";

import type { Rule } from "@/api/types/Rule";
import { answer, CAMPAIGN, MANAGER, open } from "@/test/app";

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

type Sent = ReturnType<typeof answer>;
type User = ReturnType<typeof open>["user"];

/** Opens the rules of a banner that has these, and returns what is sent. */
function openRules(rules: Rule[] = [], session = MANAGER): { sent: Sent; user: User } {
  const sent = answer({
    "GET /session": session,
    "GET /campaigns/7": CAMPAIGN,
    "GET /campaigns": [CAMPAIGN],
    "GET /banners/3": BANNER,
    "GET /banners": [],
    "GET /banners/3/rules": { rules, total_cap: 0, session_cap: 0, block_seconds: 0 },
    "PUT /banners/3/rules": {},
    "GET /rule-sets": [
      { id: 1, name: "Weekdays", website: null, website_id: null, rules: 2, updated_at: "2026-12-01T10:00:00Z" },
      { id: 2, name: "Sports pages", website: "Daily News", website_id: 5, rules: 1, updated_at: "2026-12-01T10:00:00Z" },
    ],
  });
  const { user } = open("/banners/3/rules");
  return { sent, user };
}

/** Adds a rule of this kind, and gives the part of the page that is about it. */
async function add(user: User, label: string) {
  await user.selectOptions(await screen.findByRole("combobox", { name: "Add a rule" }), label);
  const rules = screen.getAllByRole("listitem", { name: (name) => name.endsWith(label) });
  return within(rules[rules.length - 1]!);
}

/** Chooses from a box with a search, and closes it. */
async function choose(user: User, box: HTMLElement, ...names: string[]) {
  await user.click(box);
  for (const name of names) await user.click(await screen.findByRole("option", { name }));
  if (screen.queryAllByRole("option").length > 0) await user.keyboard("{Escape}");
}

async function save(user: User, sent: Sent): Promise<Rule[]> {
  const saves = () => sent.filter(({ method }) => method === "PUT");
  const before = saves().length;
  const button = screen.getByRole("button", { name: "Save changes" });
  // The save before is over once the form has what the server made of it.
  await waitFor(() => expect(button).toBeEnabled());
  await user.click(button);
  await waitFor(() => expect(saves()).toHaveLength(before + 1));
  return (saves()[before]!.body as { rules: Rule[] }).rules;
}

describe("the rule editor", () => {
  test("sends rules about the client as delivery reads them", async () => {
    const { sent, user } = openRules();
    const browser = await add(user, "Browser and version");
    await user.selectOptions(browser.getByRole("combobox", { name: "Name" }), "Firefox");
    expect(browser.queryByRole("textbox", { name: "Version number" })).not.toBeInTheDocument();
    await user.selectOptions(browser.getByRole("combobox", { name: "Version" }), "Is greater than");
    await user.type(browser.getByRole("textbox", { name: "Version number" }), "100");
    const os = await add(user, "Operating system and version");
    await user.selectOptions(os.getByRole("combobox", { name: "Name" }), "macOS");
    await user.selectOptions(os.getByRole("combobox", { name: "Version" }), "Is less than");
    await user.type(os.getByRole("textbox", { name: "Version number" }), "14");
    await user.selectOptions(os.getByRole("combobox", { name: "Version" }), "Any version");
    expect(os.queryByRole("textbox", { name: "Version number" })).not.toBeInTheDocument();
    const domain = await add(user, "Domain");
    await user.selectOptions(domain.getByRole("combobox", { name: "Comparison" }), "Does not contain");
    await user.type(domain.getByRole("textbox", { name: "Domain" }), "example.com");
    const ip = await add(user, "IP address");
    await user.selectOptions(ip.getByRole("combobox", { name: "Comparison" }), "Is outside");
    await user.type(ip.getByRole("textbox", { name: "IP address" }), "192.0.2.0/24");
    const language = await add(user, "Language");
    await user.selectOptions(language.getByRole("combobox", { name: "Comparison" }), "Is none of");
    await choose(user, language.getByRole("button", { name: "Language" }), "Swedish", "German");
    await user.click(language.getByRole("button", { name: "Remove German" }));
    const agent = await add(user, "User agent");
    await user.type(agent.getByRole("textbox", { name: "User agent" }), "Bot");
    expect(await save(user, sent)).toEqual([
      { logical: "and", type: "browser", name: "Firefox", op: "greater", version: "100" },
      { logical: "and", type: "os", name: "macOS", op: null, version: "" },
      { logical: "and", type: "client_domain", op: "not_contains", value: "example.com" },
      { logical: "and", type: "ip", op: "outside", value: "192.0.2.0/24" },
      { logical: "and", type: "language", op: "none_of", values: ["sv"] },
      { logical: "and", type: "user_agent", op: "contains", value: "Bot" },
    ]);
  });

  test("sends rules about places as delivery reads them", async () => {
    const geo = ["country", "city", "organisation", "connection_type"] as const;
    const { sent, user } = openRules([], { ...MANAGER, features: { ...MANAGER.features, geo: [...geo] } });
    const continent = await add(user, "Continent");
    await choose(user, continent.getByRole("button", { name: "Continent" }), "Europe");
    const country = await add(user, "Country");
    await choose(user, country.getByRole("button", { name: "Country" }), "Sweden");
    const first = await add(user, "Region (first level)");
    // The regions are loaded once they are needed.
    expect(await first.findByRole("button", { name: "Country: United States of America" })).toBeVisible();
    await choose(user, first.getByRole("button", { name: "Regions" }), "Alaska");
    await choose(user, first.getByRole("button", { name: "Country: United States of America" }), "Germany");
    expect(first.queryByRole("button", { name: "Remove Alaska" })).not.toBeInTheDocument();
    await choose(user, first.getByRole("button", { name: "Regions" }), "Bayern");
    const second = await add(user, "Region (second level)");
    await choose(user, second.getByRole("button", { name: "Regions" }), "Aberdeen City");
    const city = await add(user, "City");
    expect(city.getByRole("button", { name: "Country: Any country" })).toBeVisible();
    await choose(user, city.getByRole("button", { name: "Country: Any country" }), "Sweden");
    await user.type(city.getByRole("textbox", { name: "Cities, one per line" }), "Malmö\nLund");
    const postal = await add(user, "Postal code");
    await user.selectOptions(postal.getByRole("combobox", { name: "Comparison" }), "Matches the regular expression");
    await user.type(postal.getByRole("textbox", { name: "Postal code" }), "^2");
    const area = await add(user, "Latitude and longitude");
    await user.type(area.getByRole("textbox", { name: "South" }), "{Backspace}55.3");
    await user.type(area.getByRole("textbox", { name: "North" }), "{Backspace}56");
    await user.type(area.getByRole("textbox", { name: "West" }), "{Backspace}12.5");
    await user.type(area.getByRole("textbox", { name: "East" }), "{Backspace}200");
    const metro = await add(user, "US metro area");
    await choose(user, metro.getByRole("button", { name: "US metro area" }), "Albany, GA");
    const organisation = await add(user, "Organisation or ISP");
    await user.type(organisation.getByRole("textbox", { name: "Organisation or ISP" }), "Telia");
    const connection = await add(user, "Connection type");
    await choose(user, connection.getByRole("button", { name: "Connection type" }), "Cellular");
    expect(await save(user, sent)).toEqual([
      { logical: "and", type: "continent", op: "any_of", values: ["EU"] },
      { logical: "and", type: "country", op: "any_of", values: ["SE"] },
      { logical: "and", type: "subdivision1", op: "any_of", country: "DE", values: ["BY"] },
      { logical: "and", type: "subdivision2", op: "any_of", country: "GB", values: ["ABE"] },
      { logical: "and", type: "city", op: "any_of", country: "SE", values: ["Malmö", "Lund"] },
      { logical: "and", type: "postal_code", op: "matches", value: "^2" },
      { logical: "and", type: "lat_long", op: "within", south: 55.3, north: 56, west: 12.5, east: 180 },
      { logical: "and", type: "us_metro", op: "any_of", values: ["525"] },
      { logical: "and", type: "organisation", op: "is", value: "Telia" },
      { logical: "and", type: "connection_type", op: "any_of", values: ["cellular"] },
    ]);
  });

  test("sends rules about the page and time as delivery reads them", async () => {
    const { sent, user } = openRules([], { ...MANAGER, preferences: { ...MANAGER.preferences, week_start_day: 0 } });
    const sets = await add(user, "Delivery rule set");
    await user.selectOptions(sets.getByRole("combobox", { name: "Comparison" }), "Matches none of");
    await choose(user, sets.getByRole("button", { name: "Delivery rule sets" }), "Sports pages");
    const hosts = await add(user, "Hostname");
    await user.type(hosts.getByRole("textbox", { name: "Hostname, one per line" }), "news.example");
    const page = await add(user, "Page URL");
    await user.type(page.getByRole("textbox", { name: "Page URL" }), "/sport/");
    const variable = await add(user, "Variable");
    await user.type(variable.getByRole("textbox", { name: "Name of the variable" }), "section");
    await user.selectOptions(variable.getByRole("combobox", { name: "Comparison" }), "Is greater than or equal to");
    await user.type(variable.getByRole("textbox", { name: "Value" }), "3");
    const date = await add(user, "Date");
    await user.selectOptions(date.getByRole("combobox", { name: "Comparison" }), "Is on or after");
    await user.type(date.getByRole("textbox", { name: "Date" }), "2027-01-15");
    await user.tab();
    await choose(user, date.getByRole("button", { name: "Timezone: Europe/Stockholm" }), "UTC");
    const day = await add(user, "Day of the week");
    expect(day.getAllByRole("checkbox").map((box) => box.closest("label")?.textContent)).toEqual([
      "Sunday",
      "Monday",
      "Tuesday",
      "Wednesday",
      "Thursday",
      "Friday",
      "Saturday",
    ]);
    await user.click(day.getByRole("checkbox", { name: "Saturday" }));
    await user.click(day.getByRole("checkbox", { name: "Monday" }));
    await user.click(day.getByRole("checkbox", { name: "Sunday" }));
    await user.click(day.getByRole("checkbox", { name: "Saturday" }));
    const hour = await add(user, "Hour of the day");
    await user.selectOptions(hour.getByRole("combobox", { name: "Comparison" }), "Is none of");
    await user.click(hour.getByRole("checkbox", { name: "23-24" }));
    await user.click(hour.getByRole("checkbox", { name: "00-01" }));
    expect(await save(user, sent)).toEqual([
      { logical: "and", type: "rule_set", op: "none_of", ids: [2] },
      { logical: "and", type: "hostname", op: "any_of", values: ["news.example"] },
      { logical: "and", type: "page_url", op: "contains", value: "/sport/" },
      { logical: "and", type: "variable", name: "section", op: "greater_or_equal", value: "3" },
      { logical: "and", type: "date", op: "greater_or_equal", date: "2027-01-15", timezone: "UTC" },
      { logical: "and", type: "day", op: "any_of", values: [0, 1], timezone: "Europe/Stockholm" },
      { logical: "and", type: "hour", op: "none_of", values: [0, 23], timezone: "Europe/Stockholm" },
    ]);
  });

  test("joins, orders and removes rules", async () => {
    const host = (value: string): Rule => ({ logical: "and", type: "hostname", op: "any_of", values: [value] });
    const source = (value: string): Rule => ({ logical: "and", type: "source", op: "is", value });
    const { sent, user } = openRules([host("a.example"), source("newsletter"), host("b.example")]);
    const joins = await screen.findAllByRole("combobox", { name: "Joined to the rules above by" });
    expect(joins).toHaveLength(2);
    await user.selectOptions(joins[1]!, "OR");
    const [firstUp] = screen.getAllByRole("button", { name: "Move Hostname up" });
    expect(firstUp).toBeDisabled();
    const [, lastDown] = screen.getAllByRole("button", { name: "Move Hostname down" });
    expect(lastDown).toBeDisabled();
    await user.click(screen.getByRole("button", { name: "Move Source down" }));
    await user.click(screen.getByRole("button", { name: "Remove Source" }));
    const movable = screen.getAllByRole("button", { name: "Move Hostname up" }).filter((button) => !button.hasAttribute("disabled"));
    expect(movable).toHaveLength(1);
    await user.click(movable[0]!);
    expect(await save(user, sent)).toEqual([
      { ...host("b.example"), logical: "or" },
      host("a.example"),
    ]);
    await user.click(screen.getByRole("button", { name: "Remove all" }));
    await user.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: "Remove" }));
    expect(await screen.findByText("No rules")).toBeVisible();
    expect(await save(user, sent)).toEqual([]);
  });

  test("changes the comparisons and timezones of saved rules", async () => {
    const { sent, user } = openRules([
      { logical: "and", type: "subdivision2", op: "any_of", country: "GB", values: ["ABE"] },
      { logical: "and", type: "city", op: "any_of", country: "SE", values: ["Lund"] },
      { logical: "and", type: "hostname", op: "any_of", values: ["news.example"] },
      { logical: "and", type: "lat_long", op: "within", south: 55, north: 56, west: 12, east: 13 },
      { logical: "and", type: "date", op: "equal", date: "2027-01-15", timezone: "UTC" },
      { logical: "and", type: "day", op: "any_of", values: [1], timezone: "UTC" },
      { logical: "and", type: "hour", op: "any_of", values: [9], timezone: "UTC" },
    ]);
    const rule = async (label: string) => within(await screen.findByRole("listitem", { name: (name) => name.endsWith(label) }));
    const region = await rule("Region (second level)");
    // The regions are loaded once they are needed.
    expect(await region.findByRole("button", { name: /^Country: United Kingdom/ })).toBeVisible();
    expect(region.getByRole("button", { name: "Remove Aberdeen City" })).toBeVisible();
    await user.selectOptions(region.getByRole("combobox", { name: "Comparison" }), "Is none of");
    await user.selectOptions((await rule("City")).getByRole("combobox", { name: "Comparison" }), "Is none of");
    await user.selectOptions((await rule("Hostname")).getByRole("combobox", { name: "Comparison" }), "Is none of");
    const area = await rule("Latitude and longitude");
    await user.selectOptions(area.getByRole("combobox", { name: "Comparison" }), "Is outside");
    await user.clear((await rule("Date")).getByRole("textbox", { name: "Date" }));
    const day = await rule("Day of the week");
    await user.selectOptions(day.getByRole("combobox", { name: "Comparison" }), "Is none of");
    await choose(user, day.getByRole("button", { name: "Timezone: UTC" }), "Europe/Stockholm");
    await choose(user, (await rule("Hour of the day")).getByRole("button", { name: "Timezone: UTC" }), "Europe/Stockholm");
    expect(await save(user, sent)).toEqual([
      { logical: "and", type: "subdivision2", op: "none_of", country: "GB", values: ["ABE"] },
      { logical: "and", type: "city", op: "none_of", country: "SE", values: ["Lund"] },
      { logical: "and", type: "hostname", op: "none_of", values: ["news.example"] },
      { logical: "and", type: "lat_long", op: "outside", south: 55, north: 56, west: 12, east: 13 },
      { logical: "and", type: "date", op: "equal", date: "", timezone: "UTC" },
      { logical: "and", type: "day", op: "none_of", values: [1], timezone: "Europe/Stockholm" },
      { logical: "and", type: "hour", op: "any_of", values: [9], timezone: "Europe/Stockholm" },
    ]);
  });

  test("marks saved rules that no database can answer", async () => {
    openRules(
      [
        { logical: "and", type: "country", op: "any_of", values: ["SE"] },
        { logical: "and", type: "hostname", op: "any_of", values: ["news.example"] },
      ],
      { ...MANAGER, features: { ...MANAGER.features, geo: [] } },
    );
    const country = within(await screen.findByRole("listitem", { name: /Country$/ }));
    expect(country.getByText("No geotargeting database")).toBeVisible();
    const hosts = within(screen.getByRole("listitem", { name: /Hostname$/ }));
    expect(hosts.queryByText("No geotargeting database")).not.toBeInTheDocument();
  });

  test("keeps the rules when removing all of them is cancelled", async () => {
    const { user } = openRules([{ logical: "and", type: "source", op: "is", value: "newsletter" }]);
    await user.click(await screen.findByRole("button", { name: "Remove all" }));
    await user.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument());
    expect(screen.getByRole("textbox", { name: "Source" })).toHaveValue("newsletter");
  });
});
