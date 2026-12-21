import { screen, waitFor, within } from "@testing-library/react";
import { describe, expect, test } from "vitest";

import type { AdvertiserView } from "@/api/types/AdvertiserView";
import type { TrackerView } from "@/api/types/TrackerView";
import type { VariableForm } from "@/api/types/VariableForm";
import { answer, MANAGER, open } from "@/test/app";

const ALPINE: AdvertiserView = {
  id: 1,
  account_id: 7,
  name: "Alpine Outfitters",
  contact: "",
  email: "",
  report: false,
  report_interval: 7,
  report_last_date: null,
  report_status_changes: false,
  one_campaign_per_page: false,
  comments: "",
};

const CHECKOUT: TrackerView = {
  id: 1,
  advertiser_id: 1,
  name: "Checkout",
  description: "",
  status: "approved",
  kind: "sale",
  view_window: 3600,
  click_window: 3600,
  link_campaigns: false,
  variable_method: "default",
};

/** What every page of the tracker asks for. */
const TRACKER_PAGE = {
  "GET /session": MANAGER,
  "GET /trackers/1": CHECKOUT,
  "GET /trackers": [CHECKOUT],
  "GET /advertisers/1": ALPINE,
};

/** What was sent last with this method. */
const last = (sent: ReturnType<typeof answer>, method: string) => sent.findLast((call) => call.method === method)?.body;

describe("trackers of an advertiser", () => {
  test("are sorted, lead to their pages and are deleted together", async () => {
    let trackers = [CHECKOUT, { ...CHECKOUT, id: 2, name: "Newsletter", kind: "signup" as const, status: "pending" as const, description: "Footer form" }];
    const sent = answer({
      "GET /session": MANAGER,
      "GET /advertisers/1": ALPINE,
      "GET /trackers": () => trackers,
      "DELETE /trackers/1": () => {
        trackers = trackers.slice(1);
        return {};
      },
    });
    const { user } = open("/advertisers/1/trackers");
    expect(await screen.findByRole("link", { name: "Add tracker" })).toHaveAttribute("href", "/trackers/new?advertiser=1");
    expect(await screen.findByText("Footer form")).toBeVisible();
    const order = () => screen.getAllByRole("link", { name: /^(Checkout|Newsletter)$/ }).map(({ textContent }) => textContent);
    await user.click(screen.getByRole("button", { name: "Type" }));
    expect(order()).toEqual(["Checkout", "Newsletter"]);
    await user.click(screen.getByRole("button", { name: "Default status" }));
    expect(order()).toEqual(["Checkout", "Newsletter"]);
    await user.click(screen.getByRole("button", { name: "Default status" }));
    expect(order()).toEqual(["Newsletter", "Checkout"]);
    await user.click(screen.getByRole("button", { name: "More actions for Checkout" }));
    const menu = within(await screen.findByRole("menu"));
    expect(menu.getAllByRole("menuitem").map(({ textContent }) => textContent)).toEqual(["Linked campaigns", "Invocation code"]);
    await user.keyboard("{Escape}");
    await user.click(screen.getByRole("checkbox", { name: "Checkout" }));
    await user.click(within(screen.getByRole("group", { name: "Selection" })).getByRole("button", { name: "Delete" }));
    await user.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: "Delete" }));
    await waitFor(() => expect(screen.queryByRole("link", { name: "Checkout" })).not.toBeInTheDocument());
    expect(sent.some(({ method }) => method === "DELETE")).toBe(true);
  });

  test("cannot be deleted without the permission", async () => {
    answer({ "GET /session": { ...MANAGER, permissions: [] }, "GET /advertisers/1": ALPINE, "GET /trackers": [] });
    open("/advertisers/1/trackers");
    expect(await screen.findByText("No trackers")).toBeVisible();
    expect(screen.queryByRole("checkbox", { name: "Select all trackers" })).not.toBeInTheDocument();
  });
});

describe("a new tracker", () => {
  test("starts with the preferences, and then gets campaigns", async () => {
    const sent = answer({
      ...TRACKER_PAGE,
      "GET /session": {
        ...MANAGER,
        preferences: { ...MANAGER.preferences, tracker_default_status: "pending", tracker_default_kind: "lead", tracker_link_campaigns: true },
      },
      "POST /trackers": { id: 1 },
      "GET /trackers/1/campaigns": [],
    });
    const { user, router } = open("/trackers/new?advertiser=1");
    await user.type(await screen.findByLabelText(/^Name/), "Checkout");
    expect(screen.getByRole("combobox", { name: "Conversion type" })).toHaveDisplayValue("Lead");
    expect(screen.getByRole("combobox", { name: "Default status" })).toHaveDisplayValue("Pending");
    const views = within(screen.getByRole("group", { name: "Count views as a conversion within" }));
    const hours = views.getByRole("textbox", { name: "hours" });
    expect(hours).toHaveValue("72");
    await user.clear(hours);
    await user.type(hours, "1");
    await user.type(views.getByRole("textbox", { name: "minutes" }), "{Backspace}30");
    await user.click(screen.getByRole("button", { name: "Add tracker" }));
    expect(await screen.findByText("No campaigns")).toBeVisible();
    expect(router.state.location.pathname).toBe("/trackers/1/campaigns");
    expect(last(sent, "POST")).toEqual({
      advertiser_id: 1,
      name: "Checkout",
      description: "",
      status: "pending",
      kind: "lead",
      view_window: 5400,
      click_window: 259_200,
      link_campaigns: true,
    });
  });

  test("belongs to an advertiser", async () => {
    answer({ "GET /session": MANAGER, "GET /advertisers": [] });
    const { router } = open("/trackers/new");
    expect(await screen.findByText("No advertisers")).toBeVisible();
    expect(router.state.location.pathname).toBe("/advertisers");
  });
});

describe("a tracker", () => {
  test("is changed, duplicated and deleted", async () => {
    const sent = answer({
      ...TRACKER_PAGE,
      "PUT /trackers/1": {},
      "POST /trackers/1/copies": { id: 2 },
      "GET /trackers/2": { ...CHECKOUT, id: 2, name: "Checkout (copy)" },
      "DELETE /trackers/2": {},
    });
    const { user, router } = open("/trackers/1");
    expect(await screen.findByRole("link", { name: "Alpine Outfitters" })).toHaveAttribute("href", "/advertisers/1/trackers");
    await user.selectOptions(screen.getByRole("combobox", { name: "Default status" }), "Ignored");
    await user.click(screen.getByRole("button", { name: "Save changes" }));
    await screen.findByText("Saved");
    expect(last(sent, "PUT")).toMatchObject({ name: "Checkout", status: "ignored" });
    await user.click(screen.getByRole("button", { name: "Duplicate" }));
    expect(await screen.findByRole("heading", { level: 1, name: "Checkout (copy)" })).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Delete" }));
    await user.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: "Delete" }));
    await waitFor(() => expect(router.state.location.pathname).toBe("/advertisers/1/trackers"));
  });

  test("moves to another advertiser, unless the move is cancelled", async () => {
    const sent = answer({
      ...TRACKER_PAGE,
      "GET /advertisers": [
        { id: 1, name: "Alpine Outfitters", campaigns: 1, running_campaigns: 1, updated_at: "2026-12-01T10:00:00Z" },
        { id: 2, name: "Nordic Coffee", campaigns: 0, running_campaigns: 0, updated_at: "2026-12-01T10:00:00Z" },
      ],
      "PUT /trackers/1/advertiser": {},
    });
    const { user } = open("/trackers/1");
    await user.click(await screen.findByRole("button", { name: "Move to another advertiser" }));
    const cancelled = await screen.findByRole("dialog", { name: "Move to another advertiser" });
    await user.click(within(cancelled).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    await user.click(screen.getByRole("button", { name: "Move to another advertiser" }));
    const dialog = within(await screen.findByRole("dialog", { name: "Move to another advertiser" }));
    await user.click(dialog.getByRole("button", { name: "Advertiser" }));
    expect(screen.queryByRole("option", { name: "Alpine Outfitters" })).not.toBeInTheDocument();
    await user.click(await screen.findByRole("option", { name: "Nordic Coffee" }));
    await user.click(dialog.getByRole("button", { name: "Move" }));
    expect(await screen.findByText("Moved")).toBeVisible();
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(last(sent, "PUT")).toEqual({ advertiser_id: 2 });
  });

  test("links campaigns, each with the status of its new conversions", async () => {
    const sent = answer({
      ...TRACKER_PAGE,
      "GET /trackers/1/campaigns": [
        { id: 7, name: "Winter jackets", linked: true, status: "approved" },
        { id: 8, name: "Summer shirts", linked: false, status: "pending" },
      ],
      "PUT /trackers/1/campaigns": {},
    });
    const { user } = open("/trackers/1/campaigns");
    const summer = await screen.findByRole("combobox", { name: "Status of new conversions of Summer shirts" });
    expect(summer).toBeDisabled();
    expect(screen.getByRole("link", { name: "Summer shirts" })).toHaveAttribute("href", "/campaigns/8");
    await user.click(screen.getByRole("checkbox", { name: "Summer shirts" }));
    await user.selectOptions(summer, "Ignored");
    await user.click(screen.getByRole("checkbox", { name: "Winter jackets" }));
    await user.click(screen.getByRole("button", { name: "Save changes" }));
    await screen.findByText("Saved");
    expect(last(sent, "PUT")).toEqual({ links: [{ id: 8, status: "ignored" }] });
  });
});

describe("variables of a tracker", () => {
  const variable = (id: number, name: string, more: Partial<VariableForm> = {}): VariableForm => ({
    id,
    name,
    description: "",
    data_type: "numeric",
    purpose: null,
    reject_if_empty: false,
    is_unique: false,
    unique_window: 0,
    code: "",
    hidden: false,
    websites: [],
    ...more,
  });

  test("are added, changed and removed", async () => {
    const sent = answer({
      ...TRACKER_PAGE,
      "GET /trackers/1/variables": {
        variable_method: "default",
        variables: [variable(1, "total", { purpose: "basket_value" }), variable(2, "coupon", { data_type: "string" })],
      },
      "GET /websites": [
        { id: 5, name: "Daily News", url: "", zones: 0, updated_at: "2026-12-01T10:00:00Z" },
        { id: 6, name: "Evening News", url: "", zones: 0, updated_at: "2026-12-01T10:00:00Z" },
      ],
      "PUT /trackers/1/variables": {},
    });
    const { user } = open("/trackers/1/variables");
    const coupon = within(await screen.findByRole("region", { name: "coupon" }));
    await user.click(coupon.getByRole("button", { name: "Remove" }));
    expect(screen.queryByRole("region", { name: "coupon" })).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Add variable" }));
    const added = within(screen.getByRole("region", { name: "Variable 2" }));
    expect(added.queryByRole("group", { name: "Duplicates within" })).not.toBeInTheDocument();
    await user.click(added.getByRole("checkbox", { name: "Conversions with the same value are duplicates" }));
    const window = within(added.getByRole("group", { name: "Duplicates within" }));
    await user.type(window.getByRole("textbox", { name: "hours" }), "{Backspace}2");
    expect(added.queryByRole("textbox", { name: "JavaScript" })).not.toBeInTheDocument();
    await user.selectOptions(screen.getByRole("combobox", { name: "Values come from" }), "Own JavaScript");
    await user.type(added.getByRole("textbox", { name: "JavaScript" }), "return 1;");
    await user.click(added.getByRole("button", { name: "Websites" }));
    await user.click(await screen.findByRole("option", { name: "Daily News" }));
    await user.click(screen.getByRole("option", { name: "Evening News" }));
    await user.keyboard("{Escape}");
    await user.click(added.getByRole("button", { name: "Remove Evening News" }));
    await user.type(added.getByRole("textbox", { name: /^Name/ }), "items");
    expect(screen.getByRole("region", { name: "items" })).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Save changes" }));
    await screen.findByText("Saved");
    expect(last(sent, "PUT")).toEqual({
      variable_method: "custom",
      variables: [
        variable(1, "total", { purpose: "basket_value" }),
        variable(0, "items", { id: null, is_unique: true, unique_window: 7200, code: "return 1;", websites: [5] }),
      ],
    });
  });

  test("keep what is typed while they are saved, and get their ids", async () => {
    let stored = { variable_method: "default", variables: [variable(1, "total")] };
    let finish = () => {};
    const sent = answer({
      ...TRACKER_PAGE,
      "GET /trackers/1/variables": () => stored,
      "GET /websites": [],
      "PUT /trackers/1/variables": async () => {
        await new Promise<void>((resolve) => (finish = resolve));
        stored = { variable_method: "default", variables: [variable(1, "total"), variable(2, "items")] };
        return stored;
      },
    });
    const { user } = open("/trackers/1/variables");
    await screen.findByRole("region", { name: "total" });
    await user.click(screen.getByRole("button", { name: "Add variable" }));
    const added = within(screen.getByRole("region", { name: "Variable 2" }));
    await user.type(added.getByRole("textbox", { name: /^Name/ }), "items");
    await user.click(screen.getByRole("button", { name: "Save changes" }));
    await waitFor(() => expect(last(sent, "PUT")).toBeDefined());
    const description = () => within(screen.getByRole("region", { name: "total" })).getByRole("textbox", { name: "Description" });
    await user.type(description(), "Basket");
    finish();
    await screen.findByText("Saved");
    await waitFor(() => expect(screen.getByRole("button", { name: "Save changes" })).not.toHaveAttribute("aria-busy"));
    expect(description()).toHaveValue("Basket");
    await user.click(screen.getByRole("button", { name: "Save changes" }));
    await waitFor(() => expect(sent.filter(({ method }) => method === "PUT")).toHaveLength(2));
    expect(last(sent, "PUT")).toEqual({
      variable_method: "default",
      variables: [variable(1, "total", { description: "Basket" }), variable(2, "items")],
    });
  });

  test("say when there are none", async () => {
    answer({ ...TRACKER_PAGE, "GET /trackers/1/variables": { variable_method: "js", variables: [] }, "GET /websites": [] });
    open("/trackers/1/variables");
    expect(await screen.findByText("No variables")).toBeVisible();
  });
});

describe("codes that a tracker appends", () => {
  test("are added, ordered, paused and removed", async () => {
    const sent = answer({
      ...TRACKER_PAGE,
      "GET /trackers/1/codes": { codes: [] },
      "PUT /trackers/1/codes": {},
    });
    const { user } = open("/trackers/1/codes");
    expect(await screen.findByText("No code")).toBeVisible();
    for (const code of ["<img src=a>", "<img src=b>", "<img src=c>"]) {
      await user.click(screen.getByRole("button", { name: "Add code" }));
      const boxes = screen.getAllByRole("textbox", { name: "HTML or JavaScript" });
      await user.type(boxes[boxes.length - 1]!, code);
    }
    expect(screen.getByRole("button", { name: "Move code 1 up" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Move code 3 down" })).toBeDisabled();
    await user.click(screen.getByRole("button", { name: "Move code 1 down" }));
    await user.click(screen.getByRole("button", { name: "Move code 3 up" }));
    await user.click(screen.getByRole("button", { name: "Remove code 1" }));
    await user.click(within(screen.getByRole("region", { name: "Code 1" })).getByRole("checkbox", { name: "Paused" }));
    await user.click(screen.getByRole("button", { name: "Save changes" }));
    await screen.findByText("Saved");
    expect(last(sent, "PUT")).toEqual({
      codes: [
        { code: "<img src=c>", paused: true },
        { code: "<img src=a>", paused: false },
      ],
    });
  });
});

describe("the invocation code of a tracker", () => {
  test("can append codes, which only the JavaScript tag does", async () => {
    const sent = answer({
      ...TRACKER_PAGE,
      "GET /trackers/1/codes": { codes: [{ code: "<img src=a>", paused: false }] },
      "GET /trackers/1/tags/javascript": ({ path }) => ({
        header: null,
        code: path.endsWith("?append=1") ? "<script>with codes</script>" : "<script>plain</script>",
      }),
      "GET /trackers/1/tags/image": { header: null, code: "<img src=tracker>" },
    });
    const { user } = open("/trackers/1/tags");
    const code = await screen.findByRole("textbox", { name: "Code" });
    await waitFor(() => expect(code).toHaveValue("<script>plain</script>"));
    await user.click(screen.getByRole("checkbox", { name: "Append codes without a conversion too" }));
    await waitFor(() => expect(screen.getByRole("textbox", { name: "Code" })).toHaveValue("<script>with codes</script>"));
    expect(screen.queryByText("Codes are only appended by the JavaScript tag")).not.toBeInTheDocument();
    await user.selectOptions(screen.getByRole("combobox", { name: "Type" }), "Image");
    expect(screen.queryByRole("checkbox", { name: "Append codes without a conversion too" })).not.toBeInTheDocument();
    expect(await screen.findByText("Codes are only appended by the JavaScript tag")).toBeVisible();
    await waitFor(() => expect(screen.getByRole("textbox", { name: "Code" })).toHaveValue("<img src=tracker>"));
    expect(sent.map(({ path }) => path)).toContain("/trackers/1/tags/javascript?append=1");
  });
});
