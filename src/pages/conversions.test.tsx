import { screen, waitFor, within } from "@testing-library/react";
import { describe, expect, test } from "vitest";

import type { ConversionPage } from "@/api/types/ConversionPage";
import type { ConversionView } from "@/api/types/ConversionView";
import type { Current } from "@/api/types/Current";
import { answer, MANAGER, open } from "@/test/app";

const conversion = (id: number, more: Partial<ConversionView> = {}): ConversionView => ({
  id,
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
  ...more,
});

const page = (rows: ConversionView[], more: Partial<ConversionPage> = {}): ConversionPage => ({
  from: "2026-12-19",
  to: "2026-12-19",
  path: [],
  rows,
  total: rows.length,
  ...more,
});

/** The conversions that were asked for, each once. */
const asked = (sent: ReturnType<typeof answer>) => [
  ...new Set(sent.filter(({ path }) => path.startsWith("/conversions?")).map(({ path }) => path)),
];

/** Something that happens when the test says so. */
function later<T>() {
  let finish: (value: T) => void = () => {};
  const promise = new Promise<T>((resolve) => (finish = resolve));
  return { promise, finish };
}

const ADVERTISER: Current = {
  ...MANAGER,
  account: { id: 5, kind: "advertiser", name: "Alpine Outfitters", entity_id: 1, has_other_accounts: false },
  permissions: [],
};

describe("conversions", () => {
  test("are paged, sorted and filtered by status", async () => {
    const sent = answer({
      "GET /session": MANAGER,
      "GET /conversions": page([conversion(5)], { total: 30 }),
    });
    const { user, router } = open("/statistics/conversions?period=all");
    const date = await screen.findByRole("button", { name: "Date" });
    expect(screen.getByRole("columnheader", { name: "Date" })).toHaveAttribute("aria-sort", "descending");
    await user.click(date);
    await waitFor(() => expect(router.state.location.search).toBe("?period=all&oldest=1"));
    // The table comes back with the answer for the new order.
    const header = () => screen.getByRole("columnheader", { name: "Date" });
    await waitFor(() => expect(header()).toHaveAttribute("aria-sort", "ascending"));
    await user.click(screen.getByRole("button", { name: "Date" }));
    await waitFor(() => expect(router.state.location.search).toBe("?period=all"));
    await user.click(screen.getByRole("button", { name: "Next" }));
    await waitFor(() => expect(router.state.location.search).toBe("?period=all&per_page=25&page=2"));
    expect(await screen.findByText("2 / 2")).toBeVisible();
    await user.selectOptions(screen.getByRole("combobox", { name: "Items per page" }), "50");
    await waitFor(() => expect(router.state.location.search).toBe("?period=all&per_page=50"));
    await screen.findByText("1 / 1");
    const status = screen.getByRole("combobox", { name: "Status" });
    await user.selectOptions(status, "Pending");
    await waitFor(() => expect(router.state.location.search).toBe("?period=all&per_page=50&status=pending"));
    await waitFor(() => expect(asked(sent)).toHaveLength(5));
    await user.selectOptions(status, "All statuses");
    await waitFor(() => expect(router.state.location.search).toBe("?period=all&per_page=50"));
    expect(await screen.findByRole("combobox", { name: "Status of conversion 5" })).toBeVisible();
    expect(asked(sent)).toEqual([
      "/conversions?page=1&per_page=25",
      "/conversions?oldest_first=true&page=1&per_page=25",
      "/conversions?page=2&per_page=25",
      "/conversions?page=1&per_page=50",
      "/conversions?status=pending&page=1&per_page=50",
    ]);
  });

  test("get a new status, and what is changed again while saving stays to be saved", async () => {
    const saved = later<object>();
    let rows = [conversion(5), conversion(6, { status: "pending" })];
    const sent = answer({
      "GET /session": MANAGER,
      "GET /conversions": () => page(rows),
      "PUT /conversions/status": async ({ body }) => {
        const changes = body as { id: number; status: ConversionView["status"] }[];
        if (changes.length > 1) await saved.promise;
        rows = rows.map((row) => ({ ...row, status: changes.find(({ id }) => id === row.id)?.status ?? row.status }));
        return {};
      },
    });
    const { user } = open("/statistics/conversions?period=all");
    const first = await screen.findByRole("combobox", { name: "Status of conversion 5" });
    const second = screen.getByRole("combobox", { name: "Status of conversion 6" });
    expect(screen.queryByRole("button", { name: "Save changes" })).not.toBeInTheDocument();
    await user.selectOptions(first, "Pending");
    expect(screen.getByRole("button", { name: "Save changes" })).toBeVisible();
    await user.selectOptions(first, "Approved");
    expect(screen.queryByRole("button", { name: "Save changes" })).not.toBeInTheDocument();
    await user.selectOptions(first, "Disapproved");
    await user.selectOptions(second, "On hold");
    await user.click(screen.getByRole("button", { name: "Save changes" }));
    const save = screen.getByRole("button", { name: "Save changes" });
    await waitFor(() => expect(save).toBeDisabled());
    // The old status of the second one is chosen again while the first change is on its way.
    await user.selectOptions(second, "Pending");
    saved.finish({});
    expect(await screen.findByText("Saved")).toBeVisible();
    await waitFor(() => expect(save).toBeEnabled());
    expect(first).toHaveDisplayValue("Disapproved");
    expect(second).toHaveDisplayValue("Pending");
    await user.click(save);
    await waitFor(() => expect(screen.queryByRole("button", { name: "Save changes" })).not.toBeInTheDocument());
    expect(sent.filter(({ method }) => method === "PUT").map(({ body }) => body)).toEqual([
      [
        { id: 5, status: "disapproved" },
        { id: 6, status: "on_hold" },
      ],
      [{ id: 6, status: "pending" }],
    ]);
  });

  test("changes that are not saved can be cancelled", async () => {
    const sent = answer({ "GET /session": MANAGER, "GET /conversions": page([conversion(5)]) });
    const { user } = open("/statistics/conversions?period=all");
    const status = await screen.findByRole("combobox", { name: "Status of conversion 5" });
    await user.selectOptions(status, "Duplicate");
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(status).toHaveDisplayValue("Approved");
    expect(screen.queryByRole("button", { name: "Save changes" })).not.toBeInTheDocument();
    expect(sent.some(({ method }) => method === "PUT")).toBe(false);
  });

  test("have details about the view or click and the visitor", async () => {
    answer({
      "GET /session": MANAGER,
      "GET /conversions": page([
        conversion(5, {
          action: "view",
          ip: "192.0.2.1",
          country: "XX",
          host: "visitor.example",
          os: "Linux",
          website: null,
          zone: null,
          comment: "Paid by invoice",
          values: [
            { name: "total", value: "99.50" },
            { name: "coupon", value: "" },
          ],
        }),
        conversion(6),
      ]),
    });
    const { user } = open("/statistics/conversions?period=all");
    const details = await screen.findByRole("button", { name: "Details of conversion 5" });
    expect(details).toHaveAttribute("aria-expanded", "false");
    const row = screen.getAllByRole("row")[1]!;
    expect(within(row).getByRole("link", { name: "Winter jackets" })).toHaveAttribute("href", "/statistics/campaigns/7");
    expect(row).toHaveTextContent("-Checkout");
    await user.click(details);
    expect(details).toHaveAttribute("aria-expanded", "true");
    const terms = () => screen.queryAllByRole("term").map(({ textContent }) => textContent);
    const definitions = () => screen.queryAllByRole("definition").map(({ textContent }) => textContent);
    expect(terms()).toEqual([
      "Id",
      "Type",
      "Viewed",
      "Time until then",
      "IP address",
      "Host name",
      "Country",
      "Language",
      "Operating system",
      "Browser",
      "Comment",
      "total",
      "coupon",
    ]);
    expect(definitions()).toEqual([
      "5",
      "Sale",
      "2026-12-17 08:00",
      "2 d 5 h",
      "192.0.2.1",
      "visitor.example",
      "XX",
      "sv-SE",
      "Linux",
      "Chrome 120.0",
      "Paid by invoice",
      "99.50",
      "-",
    ]);
    await user.click(screen.getByRole("button", { name: "Details of conversion 6" }));
    expect(terms()).toContain("Clicked");
    expect(definitions()).toContain("Sweden");
    await user.click(details);
    expect(details).toHaveAttribute("aria-expanded", "false");
    expect(terms()).not.toContain("Viewed");
    expect(terms()).toContain("Clicked");
  });

  test("are limited to what the address says, until a limit is removed", async () => {
    const sent = answer({
      "GET /session": MANAGER,
      "GET /conversions": ({ path }) =>
        page([], { path: path.includes("campaign=7") ? [{ kind: "campaign", id: 7, name: "Winter jackets" }] : [] }),
    });
    const { user, router } = open("/statistics/conversions?period=all&campaign=7&hour=9");
    expect(await screen.findByText("No conversions")).toBeVisible();
    await user.click(await screen.findByRole("button", { name: "Remove Hour: 09" }));
    await waitFor(() => expect(router.state.location.search).toBe("?period=all&campaign=7"));
    await user.click(await screen.findByRole("button", { name: "Remove Campaign: Winter jackets" }));
    await waitFor(() => expect(router.state.location.search).toBe("?period=all"));
    await waitFor(() =>
      expect(screen.queryByRole("button", { name: "Remove Campaign: Winter jackets" })).not.toBeInTheDocument(),
    );
    expect(asked(sent)).toEqual([
      "/conversions?campaign=7&hour=9&page=1&per_page=25",
      "/conversions?campaign=7&page=1&per_page=25",
      "/conversions?page=1&per_page=25",
    ]);
  });

  test("of an advertiser show their status without changing it", async () => {
    answer({ "GET /session": ADVERTISER, "GET /conversions": page([conversion(5, { status: "on_hold" })]) });
    open("/statistics/conversions?period=all");
    await screen.findByRole("button", { name: "Details of conversion 5" });
    const row = screen.getAllByRole("row")[1]!;
    expect(within(row).getByText("On hold")).toBeVisible();
    expect(within(row).queryByRole("combobox")).not.toBeInTheDocument();
  });
});
