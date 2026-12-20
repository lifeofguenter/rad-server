import { describe, expect, test } from "vitest";

import type { BannerForm } from "@/api/types/BannerForm";
import type { CampaignForm } from "@/api/types/CampaignForm";
import type { GeoDetail } from "@/api/types/GeoDetail";
import { toForm as toBanner, toParts, toValues as fromBanner } from "@/lib/banner-form";
import { addRule, canApply, isGroupStart, moveItem, RULE_TYPES, ruleGroups, RULES } from "@/lib/rules";
import { tagKinds, tagParams } from "@/lib/tag-options";
import { toForm as toCampaign, toValues as fromCampaign } from "@/pages/campaigns";

const CAMPAIGN: CampaignForm = {
  name: "Winter",
  priority: 7,
  weight: 0,
  target_impressions: 1000,
  target_clicks: null,
  target_conversions: null,
  daily_target: null,
  revenue: "4.5",
  revenue_type: "cpm",
  starts_on: null,
  ends_on: "2027-01-31",
  show_capped_without_cookie: false,
  companion: false,
  anonymous: false,
  comments: "",
  total_cap: 0,
  session_cap: 0,
  block_seconds: 0,
};

describe("campaigns", () => {
  test.each([-2, -1, 0, 1, 10])("priority %d survives being shown and saved", (priority) => {
    const weight = priority > 0 ? 0 : 4;
    const form = { ...CAMPAIGN, priority, weight };
    expect(toCampaign(fromCampaign(form))).toEqual(form);
  });

  test("a daily target survives, and only contracts have one", () => {
    const form: CampaignForm = { ...CAMPAIGN, daily_target: { action: "clicks", count: 50 } };
    expect(toCampaign(fromCampaign(form))).toEqual(form);
    expect(toCampaign({ ...fromCampaign(form), kind: "remnant" }).daily_target).toBeNull();
    expect(toCampaign({ ...fromCampaign(form), daily_count: 0 }).daily_target).toBeNull();
  });

  test("a price can be written with a comma, or not at all", () => {
    expect(toCampaign({ ...fromCampaign(CAMPAIGN), revenue: " 1,25 " }).revenue).toBe("1.25");
    expect(toCampaign({ ...fromCampaign(CAMPAIGN), revenue: " " }).revenue).toBeNull();
    expect(toCampaign({ ...fromCampaign(CAMPAIGN), revenue: "1,000" }).revenue).toBe("1000");
    expect(toCampaign({ ...fromCampaign(CAMPAIGN), revenue: "much" }).revenue).toBe("much");
  });
});

const BANNER: BannerForm = {
  name: "Jackets",
  click_url: "https://example.com/",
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
};

describe("banners", () => {
  test("what is shown is saved again", () => {
    expect(toBanner(fromBanner(BANNER), "image")).toEqual(BANNER);
    const untracked = { ...BANNER, ad_server: "none", width: 0, height: 0 };
    expect(fromBanner(untracked)).toMatchObject({ track_clicks: false, width: null, height: null });
    expect(toBanner(fromBanner(untracked), "html")).toEqual(untracked);
  });

  test("videos keep everything", () => {
    const video: BannerForm = {
      ...BANNER,
      video: {
        source: "url",
        wrapped_url: "",
        file_url: "https://cdn.example/a.mp4",
        media_type: "video/mp4",
        alternatives: [{ url: "https://cdn.example/a.webm", media_type: "video/webm" }],
        duration_seconds: 15,
        bitrate: 800,
        width: 1280,
        height: 720,
        click_url: "https://example.com/video",
        skip_after_seconds: 5,
        impression_urls: ["https://pixel.example/i"],
        companion_id: 12,
        overlay: { format: "text", title: "Jackets", description: "Warm", call: "Buy" },
      },
    };
    expect(toBanner(fromBanner(video), "video_overlay")).toEqual(video);
    expect(toBanner(fromBanner(video), "video_inline").video?.overlay).toBeNull();
    expect(toBanner(fromBanner(video), "image").video).toBeNull();
  });

  test("a new video is uploaded, unless somebody says otherwise", () => {
    expect(toBanner(fromBanner(BANNER), "video_inline").video?.source).toBe("upload");
  });

  test("files are sent next to the form", () => {
    const file = new File(["x"], "a.png", { type: "image/png" });
    const video_file = new File(["x"], "a.mp4", { type: "video/mp4" });
    const parts = toParts({ name: "a" }, { file, video_file });
    expect(parts.get("form")).toBe('{"name":"a"}');
    expect(parts.get("file")).toHaveProperty("name", "a.png");
    expect(parts.get("video_file")).toHaveProperty("name", "a.mp4");
    expect([...toParts({}, { file: null, video_file: null }).keys()]).toEqual(["form"]);
  });
});

const EVERY_DETAIL: GeoDetail[] = ["country", "city", "organisation", "connection_type"];

describe("rules", () => {
  test("every type of rule can be added, in one group", () => {
    const listed = ruleGroups(true, EVERY_DETAIL).flatMap(([, types]) => types);
    expect(listed.toSorted()).toEqual(RULE_TYPES.toSorted());
    for (const type of RULE_TYPES) {
      expect(addRule([], type, "Europe/Stockholm")[0]).toMatchObject({ logical: "and", type });
    }
    expect(RULES.hour.create("Europe/Stockholm")).toMatchObject({ timezone: "Europe/Stockholm" });
  });

  test("rule sets do not contain rule sets", () => {
    const listed = ruleGroups(false, EVERY_DETAIL).flatMap(([, types]) => types);
    expect(listed).not.toContain("rule_set");
  });

  test("places can only be asked for if a database knows them", () => {
    expect(ruleGroups(true, []).map(([group]) => group)).toEqual(["Client", "Site", "Time"]);
    expect(new Map(ruleGroups(true, ["country"])).get("Geo")).toEqual(["continent", "country"]);
    for (const type of RULE_TYPES) {
      expect(canApply(type, []), type).toBe(RULES[type].group !== "Geo");
    }
  });

  test("rules move without getting lost", () => {
    expect(moveItem(["a", "b", "c"], 0, 2)).toEqual(["b", "c", "a"]);
    expect(moveItem(["a", "b", "c"], 2, 1)).toEqual(["a", "c", "b"]);
  });

  test("an or starts a new group, except on the first rule", () => {
    const [first] = addRule([], "source", "UTC");
    const rules = [first!, first!, first!].map((rule) => ({ ...rule, logical: "or" as const }));
    expect(rules.map((_, index) => isGroupStart(rules, index))).toEqual([false, true, true]);
  });
});

describe("tags", () => {
  test("changing the type leaves no options behind", () => {
    const values = { source: "news", refresh: "30", layerstyle: "floater", speed: "4", align: "left" };
    expect(tagParams("async", values)).toEqual({ source: "news" });
    expect(tagParams("iframe", values)).toEqual({ source: "news", refresh: "30" });
    expect(tagParams("layer", values)).toEqual({ source: "news", layerstyle: "floater", speed: "4" });
  });

  test("a zone starts with the tag that was made for it", () => {
    expect(tagKinds("banner")[0]).toBe("async");
    expect(tagKinds("popup")[0]).toBe("popup");
    expect(tagKinds("email")).toEqual(["email"]);
    expect(tagKinds("video_inline")).toEqual(["vast"]);
    expect(tagKinds("text")).not.toContain("image");
  });
});
