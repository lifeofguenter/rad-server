import { act, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, test, vi } from "vitest";

import type { BannerForm } from "@/api/types/BannerForm";
import type { BannerItem } from "@/api/types/BannerItem";
import type { BannerKind } from "@/api/types/BannerKind";
import type { BannerView } from "@/api/types/BannerView";
import type { CampaignView } from "@/api/types/CampaignView";
import type { Current } from "@/api/types/Current";
import type { Video } from "@/api/types/Video";
import { BANNER_KINDS } from "@/lib/labels";
import { answer, CAMPAIGN, MANAGER, open } from "@/test/app";

const SUMMER: CampaignView = { ...CAMPAIGN, id: 8, name: "Summer shirts", advertiser_id: 2, advertiser: "Beach Wear" };

const item = (id: number, name: string, more: Partial<BannerItem> = {}): BannerItem => ({
  id,
  campaign_id: 7,
  campaign: "Winter jackets",
  advertiser_id: 1,
  name,
  kind: "image",
  status: "running",
  width: 468,
  height: 60,
  weight: 1,
  has_rules: false,
  has_caps: false,
  image_url: null,
  click_url: `https://shop.example/${name.toLowerCase()}`,
  updated_at: "2026-12-01T10:00:00Z",
  ...more,
});

const JACKETS = item(3, "Jackets", { weight: 2, has_rules: true, updated_at: "2026-12-03T10:00:00Z" });
const GLOVES = item(4, "Gloves", { kind: "text", status: "paused", width: 0, height: 0, weight: 3, has_caps: true, updated_at: "2026-12-02T10:00:00Z" });
const CLIP = item(5, "Clip", { kind: "video_inline", width: 640, height: 480 });

const form = (more: Partial<BannerForm> = {}): BannerForm => ({
  name: "Jackets",
  click_url: "https://shop.example/jackets",
  target: "",
  alt: "",
  body: "",
  image_url: "",
  html: "",
  ad_server: "",
  iframe_friendly: true,
  width: 468,
  height: 60,
  video: null,
  weight: 1,
  keywords: "",
  comments: "",
  ...more,
});

const banner = (more: Partial<BannerView> = {}): BannerView => ({
  id: 3,
  campaign_id: 7,
  campaign: "Winter jackets",
  advertiser_id: 1,
  advertiser: "Alpine Outfitters",
  kind: "image",
  status: "running",
  file_url: "https://files.example/jackets.png",
  video_url: null,
  is_insecure: false,
  form: form(),
  prepend: "",
  append: "",
  ...more,
});

const VIDEO: Video = {
  source: "upload",
  wrapped_url: "",
  file_url: "",
  media_type: "video/mp4",
  alternatives: [],
  duration_seconds: 15,
  bitrate: 400,
  width: 640,
  height: 480,
  click_url: "",
  skip_after_seconds: null,
  impression_urls: [],
  companion_id: null,
  overlay: null,
};

const ADVERTISER: Current = {
  ...MANAGER,
  account: { id: 5, kind: "advertiser", name: "Alpine Outfitters", entity_id: 1, has_other_accounts: false },
  permissions: [],
};

/** What every page of the banner asks for. */
const BANNER_PAGE = { "GET /session": MANAGER, "GET /banners/3": banner(), "GET /banners": [JACKETS, GLOVES, CLIP] };

/** The names in the first column, from top to bottom. */
const names = () =>
  within(screen.getByRole("table", { name: "Banners" }))
    .getAllByRole("row")
    .slice(1)
    .map((row) => within(row).getAllByRole("link")[0]?.textContent);

type Upload = { method: string; path: string; form: Record<string, unknown>; parts: FormData };

/** Requests with files, which jsdom cannot send, are answered here instead of by the server. */
function uploads(reply: (upload: Upload) => object | Promise<object>) {
  const sent: Upload[] = [];
  const send = globalThis.fetch;
  vi.spyOn(globalThis, "fetch").mockImplementation(async (address, init) => {
    if (!(init?.body instanceof FormData)) return send(address, init);
    const upload = {
      method: init.method ?? "GET",
      path: String(address).replace(/^\/api/, ""),
      form: JSON.parse(String(init.body.get("form"))) as Record<string, unknown>,
      parts: init.body,
    };
    sent.push(upload);
    return Response.json(await reply(upload));
  });
  return sent;
}

/** Waits until a form is saved and everything on the page has been loaded again. */
async function saved(button = "Save changes") {
  await screen.findByText("Saved");
  await waitFor(() => expect(screen.getByRole("button", { name: button })).not.toHaveAttribute("aria-busy"));
}

/** Waits until the delivery rules of a new banner are shown, which is where it leads. */
async function rulesShown() {
  expect(await screen.findByRole("button", { name: "Apply to other banners" })).toBeVisible();
}

/** What a browser finds out about a video file. */
function videoMetadata(metadata: { duration: number; videoWidth: number; videoHeight: number }) {
  for (const [name, value] of Object.entries(metadata)) {
    vi.spyOn(HTMLVideoElement.prototype, name as "duration", "get").mockReturnValue(value);
  }
  vi.spyOn(URL, "createObjectURL").mockReturnValue("blob:ad");
  const revoke = vi.spyOn(URL, "revokeObjectURL").mockReturnValue();
  const create = vi.spyOn(document, "createElement");
  /** Says that the last video has been read. */
  const loaded = () => {
    const index = create.mock.calls.findLastIndex(([tag]) => tag === "video");
    const video = create.mock.results[index]?.value as HTMLVideoElement;
    act(() => void video.dispatchEvent(new Event("loadedmetadata")));
  };
  return { loaded, revoke };
}

describe("banners", () => {
  test("of all campaigns are sorted and previewed, and lead to what belongs to them", async () => {
    answer({ "GET /session": MANAGER, "GET /banners": [JACKETS, GLOVES, CLIP] });
    const { user } = open("/banners");
    await screen.findByRole("table", { name: "Banners" });
    expect(screen.getByRole("link", { name: "Add banner" })).toHaveAttribute("href", "/banners/new");
    expect(names()).toEqual(["Clip", "Gloves", "Jackets"]);
    const jackets = within(screen.getByRole("row", { name: /Jackets/ }));
    expect(jackets.getByText("Winter jackets")).toBeVisible();
    expect(jackets.getByText("468 x 60")).toBeVisible();
    expect(jackets.getByText("Rules")).toBeVisible();
    expect(jackets.queryByText("Caps")).not.toBeInTheDocument();
    const gloves = within(screen.getByRole("row", { name: /Gloves/ }));
    expect(gloves.getByText("Caps")).toBeVisible();
    expect(gloves.getByText("Paused")).toBeVisible();
    expect(gloves.getAllByRole("cell")[4]).toHaveTextContent("-");
    expect(within(screen.getByRole("row", { name: /Clip/ })).getAllByRole("cell")[4]).toHaveTextContent("-");
    const order = async (column: string) => {
      await user.click(screen.getByRole("button", { name: column }));
      return names();
    };
    expect(await order("Type")).toEqual(["Gloves", "Jackets", "Clip"]);
    expect(await order("Status")).toEqual(["Gloves", "Jackets", "Clip"]);
    expect(await order("Size")).toEqual(["Gloves", "Jackets", "Clip"]);
    expect(await order("Weight")).toEqual(["Clip", "Jackets", "Gloves"]);
    expect(await order("Updated")).toEqual(["Clip", "Gloves", "Jackets"]);

    expect(screen.queryByRole("button", { name: "Preview of Clip" })).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Preview of Jackets" }));
    const preview = within(await screen.findByRole("dialog", { name: "Jackets" }));
    expect(preview.getByTitle("Preview of Jackets")).toHaveAttribute("src", "/api/banners/3/preview");
    await user.click(preview.getByRole("button", { name: "Close" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());

    await user.click(screen.getByRole("button", { name: "More actions for Jackets" }));
    const menu = within(await screen.findByRole("menu"));
    expect(menu.getAllByRole("menuitem").map((link) => [link.textContent, link.getAttribute("href")])).toEqual([
      ["Delivery rules", "/banners/3/rules"],
      ["Linked zones", "/banners/3/zones"],
      ["Statistics", "/statistics/banners/3"],
    ]);
  });

  test("of a campaign say where they lead, and are activated, paused and deleted together", async () => {
    let banners = [JACKETS, GLOVES];
    const sent = answer({
      "GET /session": MANAGER,
      "GET /campaigns/7": CAMPAIGN,
      "GET /campaigns": [CAMPAIGN],
      "GET /banners": () => banners,
      "PUT /banners/status": {},
      "DELETE /banners/4": () => {
        banners = [JACKETS];
        return {};
      },
    });
    const { user } = open("/campaigns/7/banners");
    expect(await screen.findByText("https://shop.example/gloves")).toBeVisible();
    expect(screen.getByRole("link", { name: "Add banner" })).toHaveAttribute("href", "/banners/new?campaign=7");
    const selection = async (name: string, action: string) => {
      await user.click(await screen.findByRole("checkbox", { name }));
      await user.click(within(screen.getByRole("group", { name: "Selection" })).getByRole("button", { name: action }));
    };
    await selection("Gloves", "Activate");
    await waitFor(() => expect(screen.queryByRole("group", { name: "Selection" })).not.toBeInTheDocument());
    await selection("Jackets", "Pause");
    await waitFor(() => expect(screen.queryByRole("group", { name: "Selection" })).not.toBeInTheDocument());
    await selection("Gloves", "Delete");
    await user.click(within(await screen.findByRole("alertdialog", { name: "Delete banner?" })).getByRole("button", { name: "Delete" }));
    await waitFor(() => expect(screen.queryByRole("link", { name: "Gloves" })).not.toBeInTheDocument());
    await waitFor(() => expect(screen.queryByRole("group", { name: "Selection" })).not.toBeInTheDocument());
    await user.type(screen.getByRole("searchbox", { name: "Search" }), "gloves");
    expect(screen.getByText("No matching banners")).toBeVisible();
    expect(sent.filter(({ method }) => method !== "GET").map(({ method, path, body }) => [method, path, body])).toEqual([
      ["PUT", "/banners/status", { ids: [4], active: true }],
      ["PUT", "/banners/status", { ids: [3], active: false }],
      ["DELETE", "/banners/4", ""],
    ]);
  });

  test("are only changed as far as the account may", async () => {
    answer({ "GET /session": { ...MANAGER, permissions: ["banner_activate"] }, "GET /banners": [JACKETS] });
    const first = open("/banners");
    await first.user.click(await screen.findByRole("checkbox", { name: "Jackets" }));
    const actions = within(screen.getByRole("group", { name: "Selection" }));
    expect(actions.getAllByRole("button").map(({ textContent }) => textContent)).toEqual(["Activate", "Cancel"]);
    first.unmount();

    answer({ "GET /session": { ...MANAGER, permissions: ["banner_deactivate"] }, "GET /banners": [JACKETS] });
    const second = open("/banners");
    await second.user.click(await screen.findByRole("checkbox", { name: "Jackets" }));
    expect(within(screen.getByRole("group", { name: "Selection" })).getAllByRole("button").map(({ textContent }) => textContent)).toEqual([
      "Pause",
      "Cancel",
    ]);
    second.unmount();

    answer({ "GET /session": ADVERTISER, "GET /banners": [JACKETS] });
    const { user } = open("/banners");
    expect(await screen.findByRole("link", { name: "Jackets" })).toBeVisible();
    expect(screen.queryByRole("checkbox", { name: "Jackets" })).not.toBeInTheDocument();
    expect(screen.queryByRole("link", { name: "Add banner" })).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "More actions for Jackets" }));
    const menu = within(await screen.findByRole("menu"));
    expect(menu.getAllByRole("menuitem").map(({ textContent }) => textContent)).toEqual(["Statistics"]);
  });

  test("say so when there are none", async () => {
    answer({ "GET /session": MANAGER, "GET /banners": [] });
    open("/banners");
    expect(await screen.findByText("No banners")).toBeVisible();
  });
});

describe("a banner", () => {
  test("is paused, activated, duplicated, moved and deleted", async () => {
    let shown = banner();
    const sent = answer({
      ...BANNER_PAGE,
      "GET /banners/3": () => shown,
      "GET /banners/9": banner({ id: 9, form: form({ name: "Jackets (copy)" }) }),
      "GET /campaigns": [CAMPAIGN, SUMMER],
      "GET /campaigns/7": CAMPAIGN,
      "PUT /banners/status": ({ body }) => {
        shown = { ...shown, status: (body as { active: boolean }).active ? "running" : "paused" };
        return {};
      },
      "POST /banners/3/copies": { id: 9 },
      "PUT /banners/3/campaign": {},
      "DELETE /banners/3": {},
    });
    const { user, router } = open("/banners/3");
    await screen.findByRole("heading", { level: 1, name: "Jackets" });
    const main = within(screen.getByRole("main"));
    expect(main.getByRole("link", { name: "Statistics" })).toHaveAttribute("href", "/statistics/banners/3");
    const way = within(screen.getByRole("navigation", { name: "Breadcrumbs" }));
    expect(way.getByRole("link", { name: "Alpine Outfitters" })).toHaveAttribute("href", "/advertisers/1/campaigns");
    expect(way.getByRole("link", { name: "Winter jackets" })).toHaveAttribute("href", "/campaigns/7/banners");
    const tabs = within(screen.getByRole("navigation", { name: "Jackets" }));
    expect(tabs.getAllByRole("link").map(({ textContent }) => textContent)).toEqual([
      "Properties",
      "Delivery options",
      "Linked zones",
      "Advanced",
    ]);
    await user.click(await screen.findByRole("button", { name: "Instead of Jackets" }));
    expect(await screen.findByRole("menuitem", { name: "Gloves" })).toHaveAttribute("href", "/banners/4");
    await user.keyboard("{Escape}");

    await user.click(screen.getByRole("button", { name: "Pause" }));
    await user.click(await screen.findByRole("button", { name: "Activate" }));
    await screen.findByRole("button", { name: "Pause" });

    const actions = async (name: string) => {
      await user.click(screen.getByRole("button", { name: "Actions" }));
      await user.click(await screen.findByRole("menuitem", { name }));
    };
    await actions("Move to another campaign");
    const cancelled = await screen.findByRole("dialog", { name: "Move to another campaign" });
    await user.click(within(cancelled).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    await actions("Move to another campaign");
    const dialog = within(await screen.findByRole("dialog", { name: "Move to another campaign" }));
    expect(dialog.getByRole("button", { name: "Move" })).toBeDisabled();
    await user.click(dialog.getByRole("button", { name: "Campaign" }));
    expect(screen.queryByRole("option", { name: "Winter jackets" })).not.toBeInTheDocument();
    await user.click(await screen.findByRole("option", { name: "Summer shirts" }));
    await user.click(dialog.getByRole("button", { name: "Move" }));
    expect(await screen.findByText("Moved")).toBeVisible();
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());

    await actions("Duplicate");
    expect(await screen.findByRole("heading", { level: 1, name: "Jackets (copy)" })).toBeVisible();
    expect(router.state.location.pathname).toBe("/banners/9");
    await router.navigate("/banners/3");
    await screen.findByRole("heading", { level: 1, name: "Jackets" });
    await actions("Delete");
    await user.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name: "Delete" }));
    await waitFor(() => expect(router.state.location.pathname).toBe("/campaigns/7/banners"));
    await screen.findByRole("table", { name: "Banners" });
    expect(sent.filter(({ method }) => method !== "GET").map(({ method, path, body }) => [method, path, body])).toEqual([
      ["PUT", "/banners/status", { ids: [3], active: false }],
      ["PUT", "/banners/status", { ids: [3], active: true }],
      ["PUT", "/banners/3/campaign", { campaign_id: 8 }],
      ["POST", "/banners/3/copies", {}],
      ["DELETE", "/banners/3", ""],
    ]);
  });

  test("cannot be deleted without the permission", async () => {
    answer({ ...BANNER_PAGE, "GET /session": { ...MANAGER, permissions: ["banner_edit"] } });
    const { user } = open("/banners/3");
    await screen.findByRole("heading", { level: 1, name: "Jackets" });
    expect(screen.queryByRole("button", { name: "Pause" })).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Actions" }));
    const menu = within(await screen.findByRole("menu"));
    expect(menu.getAllByRole("menuitem").map(({ textContent }) => textContent)).toEqual(["Duplicate", "Move to another campaign"]);
  });

  test("of an advertiser is activated there, and changed if it may", async () => {
    const sent = answer({
      ...BANNER_PAGE,
      "GET /session": { ...ADVERTISER, permissions: ["banner_activate", "banner_edit"] },
      "GET /banners/3": banner({ status: "paused" }),
      "PUT /banners/status": {},
    });
    const { user } = open("/banners/3");
    expect(await screen.findByRole("textbox", { name: /^Name/ })).toBeEnabled();
    expect(screen.queryByRole("heading", { name: "Additional data" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Actions" })).not.toBeInTheDocument();
    expect(screen.queryByRole("navigation", { name: "Jackets" })).not.toBeInTheDocument();
    const way = within(screen.getByRole("navigation", { name: "Breadcrumbs" }));
    expect(way.queryByText("Alpine Outfitters")).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Activate" }));
    await waitFor(() => expect(sent.some(({ method }) => method === "PUT")).toBe(true));
    await waitFor(() => expect(screen.getByRole("button", { name: "Activate" })).toBeEnabled());
  });

  test("of an advertiser that may not change it is only looked at", async () => {
    answer({ ...BANNER_PAGE, "GET /session": ADVERTISER });
    open("/banners/3");
    expect(await screen.findByRole("textbox", { name: /^Name/ })).toBeDisabled();
    expect(screen.queryByRole("button", { name: "Save changes" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Pause" })).not.toBeInTheDocument();
  });

  test("applies its delivery rules to other banners of the campaign once they are saved", async () => {
    const sent = answer({
      ...BANNER_PAGE,
      "GET /banners/3/rules": { rules: [], total_cap: 0, session_cap: 0, block_seconds: 0 },
        "PUT /banners/3/rules": {},
      "POST /banners/3/rules/copies": {},
    });
    const { user } = open("/banners/3/rules");
    const apply = await screen.findByRole("button", { name: "Apply to other banners" });
    const [total] = screen.getAllByRole("textbox", { name: "Limit views to" });
    await user.type(total!, "{Backspace}3");
    expect(apply).toBeDisabled();
    await user.selectOptions(screen.getByRole("combobox", { name: "Add a rule" }), "Source");
    await user.type(screen.getByRole("textbox", { name: "Source" }), "newsletter");
    await user.click(screen.getByRole("button", { name: "Save changes" }));
    await screen.findByText("Saved");
    await waitFor(() => expect(apply).toBeEnabled());

    await user.click(apply);
    let dialog = within(await screen.findByRole("dialog", { name: "Apply to other banners of the campaign" }));
    await user.click(dialog.getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    await user.click(apply);
    dialog = within(await screen.findByRole("dialog", { name: "Apply to other banners of the campaign" }));
    const all = dialog.getByRole("checkbox", { name: "All banners" });
    const gloves = await dialog.findByRole("checkbox", { name: "Gloves" });
    expect(dialog.queryByRole("checkbox", { name: "Jackets" })).not.toBeInTheDocument();
    expect(dialog.getByRole("button", { name: "Apply" })).toBeDisabled();
    await user.click(all);
    expect(gloves).toBeChecked();
    expect(dialog.getByRole("checkbox", { name: "Clip" })).toBeChecked();
    await user.click(all);
    expect(gloves).not.toBeChecked();
    await user.click(gloves);
    expect(all).not.toBeChecked();
    await user.click(dialog.getByRole("checkbox", { name: "Clip" }));
    expect(all).toBeChecked();
    await user.click(dialog.getByRole("checkbox", { name: "Clip" }));
    await user.click(dialog.getByRole("button", { name: "Apply" }));
    expect(await screen.findByText("Applied")).toBeVisible();
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(sent.filter(({ method }) => method !== "GET").map(({ method, path, body }) => [method, path, body])).toEqual([
      [
        "PUT",
        "/banners/3/rules",
        { rules: [{ logical: "and", type: "source", op: "is", value: "newsletter" }], total_cap: 3, session_cap: 0, block_seconds: 0 },
      ],
      ["POST", "/banners/3/rules/copies", { banner_ids: [4] }],
    ]);
  });

  test("alone in its campaign has nobody to apply its rules to", async () => {
    answer({
      ...BANNER_PAGE,
      "GET /banners": [JACKETS],
      "GET /banners/3/rules": { rules: [], total_cap: 0, session_cap: 0, block_seconds: 0 },
      });
    const { user } = open("/banners/3/rules");
    await user.click(await screen.findByRole("button", { name: "Apply to other banners" }));
    const dialog = within(await screen.findByRole("dialog", { name: "Apply to other banners of the campaign" }));
    expect(dialog.getByRole("checkbox", { name: "All banners" })).not.toBeChecked();
    expect(dialog.getAllByRole("checkbox")).toHaveLength(1);
  });

  test("is linked to zones", async () => {
    const sent = answer({
      ...BANNER_PAGE,
      "GET /banners/3/zones": [
        {
          id: 5,
          name: "Daily News",
          zones: [{ id: 1, name: "Top", kind: "banner", width: 468, height: 60, linked: false, fits: true, impressions: 0, clicks: 0, conversions: 0, ecpm: 0 }],
        },
      ],
      "PUT /banners/3/zones": { linked: 1, unlinked: 0 },
    });
    const { user } = open("/banners/3/zones");
    await user.click(await screen.findByRole("checkbox", { name: "Top" }));
    await user.click(screen.getByRole("button", { name: "Save changes" }));
    await screen.findByText("Saved");
    await waitFor(() => expect(screen.getByRole("button", { name: "Save changes" })).toBeDisabled());
    expect(sent.find(({ method }) => method === "PUT")).toMatchObject({ path: "/banners/3/zones", body: { link: [1], unlink: [] } });
  });

  test("has code around it", async () => {
    const sent = answer({ ...BANNER_PAGE, "PUT /banners/3/advanced": {} });
    const { user } = open("/banners/3/advanced");
    await user.type(await screen.findByRole("textbox", { name: "Always prepend this code" }), "<div>");
    await user.type(screen.getByRole("textbox", { name: "Always append this code" }), "</div>");
    await user.click(screen.getByRole("button", { name: "Save changes" }));
    await saved();
    expect(sent.find(({ method }) => method === "PUT")?.body).toEqual({ prepend: "<div>", append: "</div>" });
  });
});

describe("a new banner", () => {
  const NEW = {
    "GET /session": MANAGER,
    "GET /campaigns": [CAMPAIGN, SUMMER],
    "GET /banners": [JACKETS, GLOVES, CLIP],
    "GET /banners/9": banner({ id: 9 }),
    "GET /banners/9/rules": { rules: [], total_cap: 0, session_cap: 0, block_seconds: 0 },
  };

  test("needs a campaign first", async () => {
    answer({ "GET /session": MANAGER, "GET /campaigns": [] });
    open("/banners/new");
    expect(await screen.findByRole("link", { name: "Add a campaign" })).toHaveAttribute("href", "/campaigns/new");
    expect(screen.queryByRole("button", { name: "Add banner" })).not.toBeInTheDocument();
  });

  test("is an image of the chosen campaign, and gets delivery rules next", async () => {
    answer({
      ...NEW,
      "GET /session": { ...MANAGER, preferences: { ...MANAGER.preferences, default_banner_destination_url: "https://shop.example", default_banner_weight: 2 } },
    });
    const sent = uploads(() => ({ id: 9 }));
    const { user, router } = open("/banners/new");
    await user.type(await screen.findByRole("textbox", { name: /^Name/ }), "Jackets");
    expect(screen.getByRole("textbox", { name: "Destination URL" })).toHaveValue("https://shop.example");
    expect(screen.getByRole("textbox", { name: "Width" })).toHaveAttribute("placeholder", "Automatic");
    expect(screen.getByRole("textbox", { name: "Width" })).not.toBeRequired();
    const file = screen.getByLabelText(/^Image/, { selector: "input[type=file]" });
    expect(file).toBeRequired();
    await user.upload(file, new File(["png"], "jackets.png", { type: "image/png" }));
    await user.type(screen.getByRole("textbox", { name: "Alt text" }), "Warm jackets");
    await user.type(screen.getByRole("textbox", { name: "Keywords" }), "winter");
    await user.click(screen.getByRole("button", { name: "Add banner" }));
    expect(await screen.findByText("Please choose a campaign")).toBeVisible();
    expect(sent).toHaveLength(0);
    await user.click(screen.getByRole("button", { name: "Campaign" }));
    await user.click(await screen.findByRole("option", { name: "Winter jackets" }));
    await user.click(screen.getByRole("button", { name: "Add banner" }));
    await rulesShown();
    expect(router.state.location.pathname).toBe("/banners/9/rules");
    expect(sent.map(({ method, path }) => `${method} ${path}`)).toEqual(["POST /banners"]);
    expect(sent[0]?.form).toEqual({
      campaign_id: 7,
      kind: "image",
      ...form({ name: "Jackets", click_url: "https://shop.example", alt: "Warm jackets", width: 0, height: 0, weight: 2, keywords: "winter" }),
    });
    expect(sent[0]?.parts.get("file")).toHaveProperty("name", "jackets.png");
    expect(sent[0]?.parts.has("video_file")).toBe(false);
  });

  test("of each type asks for what that type needs", async () => {
    answer(NEW);
    const sent = uploads(() => ({ id: 9 }));
    const { user } = open("/banners/new?campaign=7");
    const type = await screen.findByRole("combobox", { name: "Type" });
    expect(within(type).getAllByRole("option").map(({ textContent }) => textContent)).toEqual([
      "Image",
      "External image",
      "Generic HTML",
      "HTML5",
      "Generic text",
      "Inline video",
      "Overlay video",
    ]);
    expect(screen.getByRole("button", { name: "Campaign: Winter jackets" })).toBeVisible();

    await user.selectOptions(type, "External image");
    expect(screen.getByRole("textbox", { name: /^Image URL/ })).toHaveAttribute("aria-required", "true");
    expect(screen.getByRole("textbox", { name: "Width" })).toHaveAttribute("aria-required", "true");

    await user.selectOptions(type, "HTML5");
    expect(screen.getByLabelText(/^ZIP file/, { selector: "input[type=file]" })).toBeRequired();

    await user.selectOptions(type, "Generic text");
    expect(screen.getByRole("textbox", { name: /^Text/ })).toHaveAttribute("aria-required", "true");
    expect(screen.queryByRole("textbox", { name: "Width" })).not.toBeInTheDocument();

    await user.selectOptions(type, "Generic HTML");
    const width = screen.getByRole("textbox", { name: "Width" });
    const height = screen.getByRole("textbox", { name: "Height" });
    expect(height).toHaveAttribute("placeholder", "Any");
    expect(height).toHaveAttribute("aria-required", "false");
    await user.type(width, "300");
    expect(height).toHaveAttribute("aria-required", "true");
    await user.type(screen.getByRole("textbox", { name: /^Name/ }), "Jackets");
    await user.type(screen.getByRole("textbox", { name: /^HTML/ }), "<b>Warm</b>");
    const tracked = screen.getByRole("checkbox", { name: "Count clicks on the links in the HTML" });
    expect(tracked).toBeChecked();
    await user.click(tracked);
    await user.click(screen.getByRole("checkbox", { name: "Can be shown inside an iframe" }));
    await user.click(screen.getByRole("button", { name: "Add banner" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]?.form).toEqual({
      campaign_id: 7,
      kind: "html",
      ...form({ click_url: "", html: "<b>Warm</b>", ad_server: "none", iframe_friendly: false, width: 300, height: 0 }),
    });
    expect(sent[0]?.parts.has("file")).toBe(false);
    await rulesShown();
  });

  test("takes no file to another type", async () => {
    answer(NEW);
    const sent = uploads(() => ({ id: 9 }));
    const { user } = open("/banners/new?campaign=7");
    await user.upload(
      await screen.findByLabelText(/^Image/, { selector: "input[type=file]" }),
      new File(["png"], "picture.png", { type: "image/png" }),
    );
    await user.selectOptions(screen.getByRole("combobox", { name: "Type" }), "HTML5");
    await user.type(screen.getByRole("textbox", { name: /^Name/ }), "Jackets");
    await user.click(screen.getByRole("button", { name: "Add banner" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]?.parts.has("file")).toBe(false);
    expect(sent[0]?.form).toMatchObject({ kind: "html5", width: 0, height: 0 });
    await rulesShown();
  });

  test("is only of the types that are allowed", async () => {
    const features = { ...MANAGER.features, disabled_banner_kinds: ["image" as const, "html5" as const] };
    answer({ ...NEW, "GET /session": { ...MANAGER, features } });
    open("/banners/new?campaign=7");
    const type = await screen.findByRole("combobox", { name: "Type" });
    expect(type).toHaveDisplayValue("External image");
    expect(within(type).queryByRole("option", { name: "Image" })).not.toBeInTheDocument();
    expect(within(type).queryByRole("option", { name: "HTML5" })).not.toBeInTheDocument();
  });

  test("offers no type when none is allowed", async () => {
    const features = { ...MANAGER.features, disabled_banner_kinds: Object.keys(BANNER_KINDS) as BannerKind[] };
    answer({ ...NEW, "GET /session": { ...MANAGER, features } });
    open("/banners/new?campaign=7");
    const type = await screen.findByRole("combobox", { name: "Type" });
    expect(within(type).queryAllByRole("option")).toEqual([]);
  });

  test("of an inline video comes from an upload, an address or another ad server", async () => {
    answer(NEW);
    const sent = uploads(() => ({ id: 9 }));
    const { loaded, revoke } = videoMetadata({ duration: 12.4, videoWidth: 1280, videoHeight: 0 });
    const { user, unmount } = open("/banners/new?campaign=7");
    await user.selectOptions(await screen.findByRole("combobox", { name: "Type" }), "Inline video");
    expect(screen.queryByRole("heading", { name: "Overlay" })).not.toBeInTheDocument();
    const sources = within(screen.getByRole("radiogroup", { name: "Source" }));
    expect(sources.getAllByRole("radio").map((radio) => radio.parentElement?.textContent)).toEqual([
      "Upload",
      "Video URL",
      "VAST tag of another ad server",
    ]);
    expect(sources.getByRole("radio", { name: "Upload" })).toBeChecked();

    await user.click(sources.getByRole("radio", { name: "VAST tag of another ad server" }));
    expect(screen.getByRole("textbox", { name: /^VAST URL/ })).toHaveAttribute("aria-required", "true");
    expect(screen.queryByRole("combobox", { name: "Companion banner" })).not.toBeInTheDocument();
    expect(screen.queryByRole("textbox", { name: /^Duration/ })).not.toBeInTheDocument();

    await user.click(sources.getByRole("radio", { name: "Video URL" }));
    expect(screen.getByRole("textbox", { name: /^Video URL/ })).toHaveAttribute("aria-required", "true");
    expect(screen.getByRole("combobox", { name: "Video type" })).toHaveDisplayValue("MP4");

    await user.click(sources.getByRole("radio", { name: "Upload" }));
    const file = screen.getByLabelText(/^Video/, { selector: "input[type=file]" });
    expect(file).toBeRequired();
    await user.upload(file, new File(["x".repeat(1_550_000)], "ad.mp4", { type: "video/mp4" }));
    loaded();
    expect(screen.getByRole("textbox", { name: /^Duration/ })).toHaveValue("12");
    expect(screen.getByRole("textbox", { name: "Bitrate" })).toHaveValue("1000");
    expect(screen.getByRole("textbox", { name: "Width" })).toHaveValue("1280");
    // A height the browser does not know is left as it was.
    expect(screen.getByRole("textbox", { name: "Height" })).toHaveValue("480");

    await user.click(screen.getByRole("button", { name: "Add format" }));
    await user.click(screen.getByRole("button", { name: "Add format" }));
    await user.type(screen.getByRole("textbox", { name: "URL of format 1" }), "https://cdn.example/ad.ogv");
    await user.type(screen.getByRole("textbox", { name: "URL of format 2" }), "https://cdn.example/ad.webm");
    await user.selectOptions(screen.getByRole("combobox", { name: "Type of format 2" }), "MP4");
    await user.click(screen.getByRole("button", { name: "Remove format 1" }));
    expect(screen.queryByRole("textbox", { name: "URL of format 2" })).not.toBeInTheDocument();

    const companion = screen.getByRole("combobox", { name: "Companion banner" });
    expect(within(companion).getAllByRole("option").map(({ textContent }) => textContent)).toEqual(["None", "Jackets", "Gloves"]);
    await user.selectOptions(companion, "Gloves");
    await user.type(screen.getByRole("textbox", { name: "Can be skipped after" }), "5");
    await user.type(screen.getByRole("textbox", { name: "Third-party impression URLs" }), "https://count.example/a{Enter}https://count.example/b");
    await user.type(screen.getByRole("textbox", { name: /^Name/ }), "Clip");
    await user.click(screen.getByRole("button", { name: "Add banner" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]?.form).toEqual({
      campaign_id: 7,
      kind: "video_inline",
      ...form({
        name: "Clip",
        click_url: "",
        width: 0,
        height: 0,
        video: {
          ...VIDEO,
          alternatives: [{ url: "https://cdn.example/ad.webm", media_type: "video/mp4" }],
          duration_seconds: 12,
          bitrate: 1000,
          width: 1280,
          skip_after_seconds: 5,
          impression_urls: ["https://count.example/a", "https://count.example/b"],
          companion_id: 4,
        },
      }),
    });
    expect(sent[0]?.parts.get("video_file")).toHaveProperty("name", "ad.mp4");
    await rulesShown();
    unmount();
    expect(revoke).toHaveBeenCalledWith("blob:ad");
  });

  test("of an overlay video has text, an image or HTML over the video", async () => {
    answer(NEW);
    const sent = uploads(() => ({ id: 9 }));
    const { user } = open("/banners/new?campaign=7");
    await user.selectOptions(await screen.findByRole("combobox", { name: "Type" }), "Overlay video");
    const sources = within(screen.getByRole("radiogroup", { name: "Source" }));
    expect(sources.getAllByRole("radio").map((radio) => radio.parentElement?.textContent)).toEqual(["None", "Upload", "Video URL"]);
    expect(sources.getByRole("radio", { name: "None" })).toBeChecked();
    expect(screen.queryByRole("textbox", { name: /^Duration/ })).not.toBeInTheDocument();
    expect(screen.getByRole("combobox", { name: "Companion banner" })).toBeVisible();

    const overlay = within(screen.getByRole("radiogroup", { name: "Type" }));
    expect(overlay.getByRole("radio", { name: "Text" })).toBeChecked();
    expect(screen.queryByRole("textbox", { name: "Width" })).not.toBeInTheDocument();
    await user.type(screen.getByRole("textbox", { name: "Title" }), "Warm jackets");
    await user.type(screen.getByRole("textbox", { name: "Description" }), "For the winter");
    await user.type(screen.getByRole("textbox", { name: "Call to action" }), "Buy now");
    await user.type(screen.getByRole("textbox", { name: /^Name/ }), "Overlay");
    await user.click(screen.getByRole("button", { name: "Add banner" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]?.form.video).toEqual({
      ...VIDEO,
      source: "none",
      duration_seconds: 0,
      overlay: { format: "text", title: "Warm jackets", description: "For the winter", call: "Buy now" },
    });
    await rulesShown();
  });

  test("of an overlay video with an image or HTML has a size", async () => {
    answer(NEW);
    const sent = uploads(() => ({ id: 9 }));
    const { user } = open("/banners/new?campaign=7");
    await user.selectOptions(await screen.findByRole("combobox", { name: "Type" }), "Overlay video");
    const overlay = within(screen.getByRole("radiogroup", { name: "Type" }));
    await user.click(overlay.getByRole("radio", { name: "HTML" }));
    expect(screen.getByRole("textbox", { name: /^HTML/ })).toHaveAttribute("aria-required", "true");
    expect(screen.getByRole("textbox", { name: "Width" })).toBeVisible();
    await user.click(overlay.getByRole("radio", { name: "Image" }));
    expect(screen.queryByRole("textbox", { name: "Title" })).not.toBeInTheDocument();
    const image = screen.getByLabelText(/^Image/, { selector: "input[type=file]" });
    expect(image).toBeRequired();
    await user.upload(image, new File(["png"], "overlay.png", { type: "image/png" }));
    await user.type(screen.getByRole("textbox", { name: "Width" }), "300");
    await user.type(screen.getByRole("textbox", { name: /^Name/ }), "Overlay");
    await user.click(screen.getByRole("button", { name: "Add banner" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]?.form).toMatchObject({ width: 300, video: { overlay: { format: "image" } } });
    expect(sent[0]?.parts.get("file")).toHaveProperty("name", "overlay.png");
    await rulesShown();
  });
});

describe("the properties of a banner", () => {
  test("show the banner in a frame that cannot lead the page elsewhere", async () => {
    answer(BANNER_PAGE);
    open("/banners/3");
    expect(await screen.findByTitle("Preview of Jackets")).toHaveAttribute(
      "sandbox",
      "allow-scripts allow-popups allow-popups-to-escape-sandbox",
    );
  });

  test("take the size of a new image, and the preview follows what is saved", async () => {
    answer({ ...BANNER_PAGE, "GET /banners/3": banner({ is_insecure: true }) });
    const sent = uploads(() => banner());
    const { user } = open("/banners/3");
    expect(await screen.findByText("Not shown on secure pages, because it loads something with http:")).toBeVisible();
    expect(screen.getByTitle("Preview of Jackets")).toHaveAttribute("src", "/api/banners/3/preview");
    const width = screen.getByRole("textbox", { name: "Width" });
    expect(width).toHaveValue("468");
    expect(width).toHaveAttribute("aria-required", "true");
    const file = screen.getByLabelText(/^Image/, { selector: "input[type=file]" });
    expect(file).not.toBeRequired();
    await user.upload(file, new File(["png"], "bigger.png", { type: "image/png" }));
    await waitFor(() => expect(screen.getByRole("textbox", { name: "Width" })).toHaveValue(""));
    expect(screen.getByRole("textbox", { name: "Height" })).toHaveValue("");
    expect(screen.getByRole("textbox", { name: "Width" })).toHaveAttribute("placeholder", "Automatic");
    await user.upload(file, new File(["png"], "biggest.png", { type: "image/png" }));
    await user.type(screen.getByRole("textbox", { name: "Height" }), "90");
    await user.click(screen.getByRole("button", { name: "Save changes" }));
    expect(await screen.findByText("Saved")).toBeVisible();
    await waitFor(() => expect(screen.getByTitle("Preview of Jackets")).toHaveAttribute("src", "/api/banners/3/preview?version=1"));
    expect(sent.map(({ method, path }) => `${method} ${path}`)).toEqual(["PUT /banners/3"]);
    expect(sent[0]?.form).toEqual(form({ width: 0, height: 90 }));
    expect(sent[0]?.parts.get("file")).toHaveProperty("name", "biggest.png");
  });

  test("keep what is typed while they are saved, and send a file only once", async () => {
    let stored = banner();
    answer({ ...BANNER_PAGE, "GET /banners/3": () => stored });
    let finish = () => {};
    const sent = uploads(async () => {
      await new Promise<void>((resolve) => (finish = resolve));
      stored = banner({ form: form({ width: 300, height: 250 }) });
      return stored;
    });
    const { user } = open("/banners/3");
    const file = () => screen.getByLabelText<HTMLInputElement>(/^Image/, { selector: "input[type=file]" });
    await screen.findByTitle("Preview of Jackets");
    await user.upload(file(), new File(["png"], "bigger.png", { type: "image/png" }));
    await user.click(screen.getByRole("button", { name: "Save changes" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    await user.type(screen.getByRole("textbox", { name: /^Name/ }), " 2");
    finish();
    await saved();
    await waitFor(() => expect(screen.getByRole("textbox", { name: "Width" })).toHaveValue("300"));
    expect(screen.getByRole("textbox", { name: "Height" })).toHaveValue("250");
    expect(screen.getByRole("textbox", { name: /^Name/ })).toHaveValue("Jackets 2");
    expect(file().files).toHaveLength(0);
    await user.click(screen.getByRole("button", { name: "Save changes" }));
    await waitFor(() => expect(sent).toHaveLength(2));
    expect(sent[1]?.form).toEqual(form({ name: "Jackets 2", width: 300, height: 250 }));
    expect(sent[1]?.parts.has("file")).toBe(false);
  });

  test("of a video show the video, or where it comes from", async () => {
    const videos: [Partial<BannerView>, Partial<Video> | null, string][] = [
      [{ video_url: "https://files.example/clip.mp4" }, {}, ""],
      [{}, { source: "url", file_url: "https://cdn.example/clip.mp4" }, "https://cdn.example/clip.mp4"],
      [{}, { source: "wrapped", wrapped_url: "https://ads.example/vast.xml" }, "https://ads.example/vast.xml"],
      [{}, null, "-"],
    ];
    for (const [view, video, shown] of videos) {
      answer({
        ...BANNER_PAGE,
        "GET /banners/3": banner({ kind: "video_inline", file_url: null, ...view, form: form({ name: "Clip", video: video && { ...VIDEO, ...video } }) }),
      });
      const { unmount } = open("/banners/3");
      const preview = within((await screen.findByRole("heading", { name: "Preview" })).closest("section") ?? document.body);
      expect(preview.getByText("Video")).toBeVisible();
      expect(preview.queryByText("Image")).not.toBeInTheDocument();
      if (view.video_url) {
        expect(preview.getByLabelText("Clip", { selector: "video" })).toHaveAttribute("src", view.video_url);
        expect(screen.getByLabelText(/^Video/, { selector: "input[type=file]" })).not.toBeRequired();
      } else {
        expect(preview.getByText(shown)).toBeVisible();
      }
      expect(screen.queryByTitle("Preview of Clip")).not.toBeInTheDocument();
      unmount();
    }
  });

  test("of an overlay video keep its text and image", async () => {
    const overlay = { format: "text" as const, title: "Warm jackets", description: "For the winter", call: "Buy now" };
    answer({
      ...BANNER_PAGE,
      "GET /banners/3": banner({
        kind: "video_overlay",
        file_url: "https://files.example/overlay.png",
        form: form({ name: "Overlay", video: { ...VIDEO, source: "none", companion_id: 4, overlay } }),
      }),
    });
    const sent = uploads(() => banner());
    const { user } = open("/banners/3");
    expect(await screen.findByText("https://files.example/overlay.png")).toBeVisible();
    expect(screen.getByText("-")).toBeVisible();
    expect(screen.getByRole("textbox", { name: "Title" })).toHaveValue("Warm jackets");
    const companion = screen.getByRole("combobox", { name: "Companion banner" });
    await within(companion).findByRole("option", { name: "Gloves" });
    expect(within(companion).getAllByRole("option").map(({ textContent }) => textContent)).toEqual(["None", "Gloves"]);
    // The banners of the campaign come after the form, and the saved companion is still shown.
    expect(companion).toHaveDisplayValue("Gloves");
    await user.selectOptions(companion, "None");
    await user.click(within(screen.getByRole("radiogroup", { name: "Type" })).getByRole("radio", { name: "Image" }));
    expect(screen.getByLabelText(/^Image/, { selector: "input[type=file]" })).not.toBeRequired();
    await user.click(screen.getByRole("button", { name: "Save changes" }));
    await saved();
    expect(sent[0]?.form).toEqual(
      form({ name: "Overlay", video: { ...VIDEO, source: "none", companion_id: null, overlay: { format: "image" } } }),
    );
  });
});
