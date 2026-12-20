import { screen, waitFor, within } from "@testing-library/react";
import { describe, expect, test } from "vitest";

import type { RuleSetView } from "@/api/types/RuleSetView";
import type { WebsiteItem } from "@/api/types/WebsiteItem";
import { answer, MANAGER, open, refusal } from "@/test/app";

const WEEKDAYS: RuleSetView = {
  id: 1,
  website_id: null,
  website: null,
  name: "Weekdays",
  description: "Monday to Friday",
  comments: "",
  rules: [{ logical: "and", type: "day", op: "any_of", values: [1, 2, 3, 4, 5], timezone: "Europe/Stockholm" }],
  used_by: 3,
};

const SPORTS: RuleSetView = {
  id: 2,
  website_id: 5,
  website: "Daily News",
  name: "Sports pages",
  description: "",
  comments: "",
  rules: [
    { logical: "and", type: "page_url", op: "contains", value: "/sport/" },
    { logical: "and", type: "hostname", op: "any_of", values: ["news.example"] },
  ],
  used_by: 0,
};

const RAIN: RuleSetView = { ...SPORTS, id: 3, website_id: 6, website: "Weather Today", name: "Rainy days", rules: [], used_by: 1 };

const website = (id: number, name: string): WebsiteItem => ({
  id,
  name,
  url: "https://news.example",
  zones: 0,
  updated_at: "2026-12-01T10:00:00Z",
});

const WEBSITES = [website(5, "Daily News"), website(6, "Weather Today")];

/** The names in the list, from top to bottom. */
function names() {
  return within(screen.getByRole("table", { name: "Delivery rule sets" }))
    .getAllByRole("row")
    .slice(1)
    .map((row) => within(row).getAllByRole("cell")[1]?.querySelector("[title]")?.textContent);
}

/** Says yes to the question that is open. */
async function agree(user: ReturnType<typeof open>["user"], action: string) {
  const dialog = await screen.findByRole("alertdialog");
  await user.click(within(dialog).getByRole("button", { name: action }));
}

describe("the list of delivery rule sets", () => {
  test("is narrowed to a website, which also has those of all websites", async () => {
    answer({ "GET /session": MANAGER, "GET /rule-sets": [WEEKDAYS, SPORTS, RAIN], "GET /websites": WEBSITES });
    const { user, router } = open("/rule-sets");
    await screen.findByRole("table", { name: "Delivery rule sets" });
    expect(names()).toEqual(["Rainy days", "Sports pages", "Weekdays"]);
    const page = within(screen.getByRole("main"));
    expect(page.getByRole("link", { name: "Add delivery rule set" })).toHaveAttribute("href", "/rule-sets/new");
    await user.selectOptions(page.getByRole("combobox", { name: "Website" }), "Daily News");
    expect(names()).toEqual(["Sports pages", "Weekdays"]);
    expect(router.state.location.search).toBe("?website=5");
    // What is added belongs to the website that is shown.
    expect(page.getByRole("link", { name: "Add delivery rule set" })).toHaveAttribute(
      "href",
      "/rule-sets/new?website=5",
    );
    await user.selectOptions(page.getByRole("combobox", { name: "Website" }), "All websites");
    expect(names()).toEqual(["Rainy days", "Sports pages", "Weekdays"]);
    expect(router.state.location.search).toBe("");
  });

  test("shows what each set is about, and is sorted by each column", async () => {
    answer({ "GET /session": MANAGER, "GET /rule-sets": [WEEKDAYS, SPORTS, RAIN], "GET /websites": WEBSITES });
    const { user } = open("/rule-sets");
    const table = within(await screen.findByRole("table", { name: "Delivery rule sets" }));
    expect(table.getByRole("link", { name: "Weekdays" })).toHaveAttribute("href", "/rule-sets/1");
    expect(table.getByText("Monday to Friday")).toBeVisible();
    expect(table.getByText("All websites")).toBeVisible();
    expect(table.getByRole("link", { name: "1 rule" })).toHaveAttribute("href", "/rule-sets/1/rules");
    expect(table.getByRole("link", { name: "2 rules" })).toHaveAttribute("href", "/rule-sets/2/rules");
    await user.click(table.getByRole("button", { name: "Website" }));
    expect(names()).toEqual(["Weekdays", "Sports pages", "Rainy days"]);
    await user.click(table.getByRole("button", { name: "Banners" }));
    expect(names()).toEqual(["Sports pages", "Rainy days", "Weekdays"]);
    await user.click(table.getByRole("button", { name: "Rules" }));
    expect(names()).toEqual(["Rainy days", "Weekdays", "Sports pages"]);
    await user.type(within(screen.getByRole("main")).getByRole("searchbox"), "snow");
    expect(screen.getByText("No matching delivery rule sets")).toBeVisible();
  });

  test("sets are deleted from the list", async () => {
    let sets = [WEEKDAYS, SPORTS];
    const sent = answer({
      "GET /session": MANAGER,
      "GET /rule-sets": () => sets,
      "GET /websites": WEBSITES,
      "DELETE /rule-sets/1": () => {
        sets = sets.filter(({ id }) => id !== 1);
        return {};
      },
    });
    const { user } = open("/rule-sets");
    await user.click(await screen.findByRole("checkbox", { name: "Weekdays" }));
    await user.click(within(screen.getByRole("group", { name: "Selection" })).getByRole("button", { name: "Delete" }));
    expect(await screen.findByRole("alertdialog")).toHaveTextContent("Delete delivery rule set?");
    await agree(user, "Delete");
    await waitFor(() => expect(names()).toEqual(["Sports pages"]));
    expect(screen.queryByRole("group", { name: "Selection" })).not.toBeInTheDocument();
    expect(sent.filter(({ method }) => method === "DELETE").map(({ path }) => path)).toEqual(["/rule-sets/1"]);
  });

  test("says when there are none yet, and still offers the websites", async () => {
    answer({ "GET /session": MANAGER, "GET /rule-sets": [], "GET /websites": WEBSITES });
    open("/rule-sets");
    expect(await screen.findByText("No delivery rule sets")).toBeVisible();
    expect(within(screen.getByRole("main")).getByRole("combobox", { name: "Website" })).toBeVisible();
  });
});

describe("a new delivery rule set", () => {
  test("belongs to the website it was added for, and then gets its rules", async () => {
    const sent = answer({
      "GET /session": MANAGER,
      "GET /websites": WEBSITES,
      "POST /rule-sets": { id: 9 },
      "GET /rule-sets/9": { ...SPORTS, id: 9, name: "Front page", rules: [] },
    });
    const { user, router } = open("/rule-sets/new?website=5");
    await user.type(await screen.findByRole("textbox", { name: /^Name/ }), "Front page");
    expect(screen.getByRole("combobox", { name: "Website" })).toHaveDisplayValue("Daily News");
    await user.type(screen.getByRole("textbox", { name: "Description" }), "Only the first page");
    await user.click(screen.getByRole("button", { name: "Add delivery rule set" }));
    expect(await screen.findByText("No rules")).toBeVisible();
    expect(router.state.location.pathname).toBe("/rule-sets/9/rules");
    expect(sent.find(({ method }) => method === "POST")?.body).toEqual({
      website_id: 5,
      name: "Front page",
      description: "Only the first page",
      comments: "",
    });
  });

  test("can be for all websites", async () => {
    const sent = answer({
      "GET /session": MANAGER,
      "GET /websites": WEBSITES,
      "POST /rule-sets": { id: 9 },
      "GET /rule-sets/9": { ...WEEKDAYS, id: 9, name: "Weekends", rules: [] },
    });
    const { user } = open("/rule-sets/new");
    await user.type(await screen.findByRole("textbox", { name: /^Name/ }), "Weekends");
    expect(screen.getByRole("combobox", { name: "Website" })).toHaveDisplayValue("All websites");
    await user.click(screen.getByRole("button", { name: "Add delivery rule set" }));
    expect(await screen.findByText("No rules")).toBeVisible();
    expect(sent.find(({ method }) => method === "POST")?.body).toEqual({
      website_id: null,
      name: "Weekends",
      description: "",
      comments: "",
    });
  });
});

describe("a delivery rule set", () => {
  test("is changed and duplicated", async () => {
    let set = WEEKDAYS;
    const sent = answer({
      "GET /session": MANAGER,
      "GET /rule-sets/1": () => set,
      "PUT /rule-sets/1": ({ body }) => {
        set = { ...set, ...(body as object) };
        return {};
      },
      "POST /rule-sets/1/copies": { id: 4 },
      "GET /rule-sets/4": { ...WEEKDAYS, id: 4, name: "Weekdays (copy)" },
    });
    const { user, router } = open("/rule-sets/1");
    const tabs = within(await screen.findByRole("navigation", { name: "Weekdays" }));
    expect(tabs.getByRole("link", { name: "Properties" })).toHaveAttribute("aria-current", "page");
    expect(tabs.getByRole("link", { name: "Delivery rules" })).toHaveAttribute("href", "/rule-sets/1/rules");
    const description = screen.getByRole("textbox", { name: "Description" });
    expect(description).toHaveValue("Monday to Friday");
    await user.clear(description);
    await user.type(description, "Work days");
    await user.type(screen.getByRole("textbox", { name: "Comments" }), "For the office");
    const save = screen.getByRole("button", { name: "Save changes" });
    await user.click(save);
    expect(await screen.findByText("Saved")).toBeVisible();
    await waitFor(() => expect(save).toBeEnabled());
    expect(sent.find(({ method }) => method === "PUT")?.body).toEqual({
      name: "Weekdays",
      description: "Work days",
      comments: "For the office",
    });

    await user.click(screen.getByRole("button", { name: "Duplicate" }));
    expect(await screen.findByRole("heading", { level: 1, name: "Weekdays (copy)" })).toBeVisible();
    expect(router.state.location.pathname).toBe("/rule-sets/4");
    expect(screen.getByText("Duplicated")).toBeVisible();
  });

  test("is deleted on its page", async () => {
    let isDeleted = false;
    const sent = answer({
      "GET /session": MANAGER,
      "GET /rule-sets/1": () => (isDeleted ? refusal(404, "Not found") : WEEKDAYS),
      "DELETE /rule-sets/1": () => {
        isDeleted = true;
        return {};
      },
      "GET /rule-sets": () => (isDeleted ? [SPORTS] : [WEEKDAYS, SPORTS]),
      "GET /websites": WEBSITES,
    });
    const { user, router } = open("/rule-sets/1");
    await screen.findByRole("heading", { level: 1, name: "Weekdays" });
    await user.click(screen.getByRole("button", { name: "Delete" }));
    const dialog = await screen.findByRole("alertdialog");
    expect(dialog).toHaveTextContent("Delete delivery rule set?");
    expect(dialog).toHaveTextContent("Weekdays");
    await agree(user, "Delete");
    await waitFor(() => expect(router.state.location.pathname).toBe("/rule-sets"));
    await waitFor(() => expect(names()).toEqual(["Sports pages"]));
    expect(sent.filter(({ method }) => method === "DELETE").map(({ path }) => path)).toEqual(["/rule-sets/1"]);
  });

  test("has rules of its own, but none that refer to other sets", async () => {
    const sent = answer({ "GET /session": MANAGER, "GET /rule-sets/1": { ...WEEKDAYS, rules: [] }, "PUT /rule-sets/1/rules": {} });
    const { user } = open("/rule-sets/1/rules");
    const add = await screen.findByRole("combobox", { name: "Add a rule" });
    expect(within(add).queryByRole("option", { name: "Delivery rule set" })).not.toBeInTheDocument();
    await user.selectOptions(add, "Hostname");
    await user.type(screen.getByRole("textbox", { name: "Hostname, one per line" }), "news.example");
    const save = screen.getByRole("button", { name: "Save changes" });
    await user.click(save);
    expect(await screen.findByText("Saved")).toBeVisible();
    await waitFor(() => expect(save).toBeEnabled());
    expect(sent.find(({ method }) => method === "PUT")?.body).toEqual({
      rules: [{ logical: "and", type: "hostname", op: "any_of", values: ["news.example"] }],
    });
  });
});
