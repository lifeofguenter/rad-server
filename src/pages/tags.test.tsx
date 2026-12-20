import { screen, waitFor, within } from "@testing-library/react";
import { describe, expect, test } from "vitest";

import type { BannerItem } from "@/api/types/BannerItem";
import type { Current } from "@/api/types/Current";
import type { WebsiteView } from "@/api/types/WebsiteView";
import type { ZoneTag } from "@/api/types/ZoneTag";
import { answer, CAMPAIGN, MANAGER, open, refusal } from "@/test/app";

const DAILY_NEWS: WebsiteView = {
  id: 5,
  account_id: 8,
  name: "Daily News",
  url: "https://news.example",
  contact: "",
  email: "",
  comments: "",
};

const zoneTag = (id: number, name: string, more: Partial<ZoneTag> = {}): ZoneTag => ({
  id,
  name,
  kind: "banner",
  width: 468,
  height: 60,
  code: `<ins data-zone="${id}"></ins>`,
  ...more,
});

const WEBSITE: Current = {
  ...MANAGER,
  account: { id: 8, kind: "website", name: "Daily News", entity_id: 5, has_other_accounts: false },
  permissions: ["zone_invocation"],
};

/** A code that says which address it came from. */
const echo = ({ path }: { path: string }) => ({ header: null, code: path });

describe("invocation codes of a website", () => {
  test("have the script once and the code of every zone, by type and source", async () => {
    const sent = answer({
      "GET /session": MANAGER,
      "GET /websites/5": DAILY_NEWS,
      "GET /websites/5/tags/async": {
        header: "<script async src=x></script>",
        zones: [zoneTag(1, "Top"), zoneTag(2, "Side", { kind: "text", width: null, height: null })],
      },
      "GET /websites/5/tags/page": { header: "<script src=page></script>", zones: [] },
    });
    const { user } = open("/websites/5/tags");
    expect(await screen.findByRole("textbox", { name: "Code for the head" })).toHaveValue("<script async src=x></script>");
    expect(screen.getByRole("textbox", { name: "Code of Top" })).toHaveValue('<ins data-zone="1"></ins>');
    expect(screen.getByText("468 x 60")).toBeVisible();
    expect(screen.getByText("Text ad")).toBeVisible();
    await user.type(screen.getByRole("textbox", { name: "Source" }), " news ");
    await user.tab();
    await waitFor(() => expect(sent.at(-1)?.path).toBe("/websites/5/tags/async?source=news"));
    await user.selectOptions(screen.getByRole("combobox", { name: "Type" }), "All zones in one request");
    expect(await screen.findByText("No zones")).toBeVisible();
    expect(screen.getByRole("textbox", { name: "Code for the head" })).toHaveValue("<script src=page></script>");
    expect(sent.at(-1)?.path).toBe("/websites/5/tags/page?source=news");
  });

  test("are all in one request when asynchronous tags are not allowed", async () => {
    const features = { ...MANAGER.features, disabled_tags: ["async" as const] };
    const sent = answer({
      "GET /session": { ...MANAGER, features },
      "GET /websites/5": DAILY_NEWS,
      "GET /websites/5/tags/page": { header: "<script src=page></script>", zones: [] },
    });
    open("/websites/5/tags");
    expect(await screen.findByText("No zones")).toBeVisible();
    const type = screen.getByRole("combobox", { name: "Type" });
    expect(within(type).getAllByRole("option").map(({ textContent }) => textContent)).toEqual(["All zones in one request"]);
    expect(sent.at(-1)?.path).toBe("/websites/5/tags/page");
  });

  test("are those of its own website for somebody who works as one", async () => {
    answer({
      "GET /session": WEBSITE,
      "GET /websites/5/tags/async": { header: "<script></script>", zones: [zoneTag(1, "Top")] },
    });
    open("/invocation");
    expect(await screen.findByRole("heading", { level: 1, name: "Invocation codes" })).toBeVisible();
    expect(await screen.findByRole("textbox", { name: "Code of Top" })).toHaveValue('<ins data-zone="1"></ins>');
  });

  test("lead home for an account that is no website", async () => {
    answer({
      "GET /session": { ...MANAGER, account: { ...MANAGER.account, entity_id: null } },
      "GET /dashboard": refusal(404, "Not here"),
    });
    const { router } = open("/invocation");
    expect(await screen.findByText("Not here")).toBeVisible();
    expect(router.state.location.pathname).toBe("/");
  });
});

describe("codes that choose the ads themselves", () => {
  const banner: BannerItem = {
    id: 3,
    campaign_id: 7,
    campaign: "Winter jackets",
    advertiser_id: 1,
    name: "Jackets",
    kind: "image",
    status: "running",
    width: 468,
    height: 60,
    weight: 1,
    has_rules: false,
    has_caps: false,
    image_url: null,
    click_url: "",
    updated_at: "2026-12-01T10:00:00Z",
  };

  test("name a banner, a campaign or keywords", async () => {
    const sent = answer({
      "GET /session": MANAGER,
      "GET /banners": [banner],
      "GET /campaigns": [CAMPAIGN],
      "GET /tags/async": echo,
      "GET /tags/email": echo,
    });
    const { user } = open("/tags");
    const type = await screen.findByRole("combobox", { name: "Type" });
    expect(screen.queryByRole("textbox", { name: "Code" })).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Banner" }));
    await user.click(await screen.findByRole("option", { name: "Jackets" }));
    const code = await screen.findByRole("textbox", { name: "Code" });
    await waitFor(() => expect(code).toHaveValue("/tags/async?bannerid=3"));
    await user.selectOptions(type, "Email or newsletter");
    await waitFor(() => expect(screen.getByRole("textbox", { name: "Code" })).toHaveValue("/tags/email?bannerid=3"));

    // Emails only work with a certain banner.
    await user.selectOptions(screen.getByRole("combobox", { name: "Select by" }), "Campaign");
    expect(within(type).queryByRole("option", { name: "Email or newsletter" })).not.toBeInTheDocument();
    expect(type).toHaveDisplayValue("Asynchronous JavaScript");
    expect(screen.queryByRole("textbox", { name: "Code" })).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Campaign" }));
    await user.click(await screen.findByRole("option", { name: "Winter jackets" }));
    await waitFor(() => expect(screen.getByRole("textbox", { name: "Code" })).toHaveValue("/tags/async?campaignid=7"));

    await user.selectOptions(screen.getByRole("combobox", { name: "Select by" }), "Keywords");
    await user.type(screen.getByRole("textbox", { name: "Keywords" }), " jackets ");
    await waitFor(() => expect(screen.getByRole("textbox", { name: "Code" })).toHaveValue("/tags/async?what=jackets"));
    expect(sent.at(-1)?.path).toBe("/tags/async?what=jackets");
  });
});
