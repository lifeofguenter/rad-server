import type { AccountKind } from "@/api/types/AccountKind";
import type { BannerKind } from "@/api/types/BannerKind";
import type { CampaignStatus } from "@/api/types/CampaignStatus";
import type { ConversionStatus } from "@/api/types/ConversionStatus";
import type { InactiveReason } from "@/api/types/InactiveReason";
import type { ManagerStatus } from "@/api/types/ManagerStatus";
import type { Permission } from "@/api/types/Permission";
import type { RevenueType } from "@/api/types/RevenueType";
import type { StatisticsColumn } from "@/api/types/StatisticsColumn";
import type { TrackerKind } from "@/api/types/TrackerKind";
import type { ZoneKind } from "@/api/types/ZoneKind";

/** The name that has a logo. Every installation can choose its own. */
export const PRODUCT = "reoxide Ad Server";

export const ACCOUNT_KINDS: Record<AccountKind, string> = {
  admin: "Administrator",
  manager: "Manager",
  advertiser: "Advertiser",
  website: "Website",
};

export const BANNER_KINDS: Record<BannerKind, string> = {
  image: "Image",
  external_image: "External image",
  html: "Generic HTML",
  html5: "HTML5",
  text: "Generic text",
  video_inline: "Inline video",
  video_overlay: "Overlay video",
};

export const ZONE_KINDS: Record<ZoneKind, string> = {
  banner: "Banner, button or rectangle",
  interstitial: "Interstitial or floating DHTML",
  popup: "Popup",
  text: "Text ad",
  email: "Email or newsletter zone",
  video_inline: "Inline video ad",
  video_overlay: "Overlay video ad",
};

export const CAMPAIGN_STATUSES: Record<CampaignStatus, string> = {
  running: "Active",
  paused: "Paused",
  awaiting: "Awaiting",
  expired: "Completed",
  inactive: "Inactive",
};

export const MANAGER_STATUSES: Record<ManagerStatus, string> = {
  active: "Active",
  paused: "Suspended",
  inactive: "Inactive",
};

export const INACTIVE_REASONS: Record<InactiveReason, string> = {
  no_impressions: "There are no impressions remaining",
  no_clicks: "There are no clicks remaining",
  no_conversions: "There are no conversions remaining",
  not_started: "The activation date has not been reached",
  ended: "The expiration date has been reached",
  no_weight: "Its weight is 0",
  no_revenue: "It has no revenue",
  no_daily_target: "It has neither a daily target nor a booked total with an end",
};

export const REVENUE_TYPES: Record<RevenueType, string> = {
  cpm: "CPM",
  cpc: "CPC",
  cpa: "CPA",
  tenancy: "Tenancy",
};

export const CONVERSION_STATUSES: Record<ConversionStatus, string> = {
  ignored: "Ignored",
  pending: "Pending",
  on_hold: "On hold",
  approved: "Approved",
  disapproved: "Disapproved",
  duplicate: "Duplicate",
};

export const TRACKER_KINDS: Record<TrackerKind, string> = {
  sale: "Sale",
  lead: "Lead",
  signup: "Signup",
};

export const STATISTICS_COLUMNS: Record<StatisticsColumn, { short: string; long: string }> = {
  requests: { short: "Requests", long: "Requests" },
  impressions: { short: "Impr.", long: "Impressions" },
  clicks: { short: "Clicks", long: "Clicks" },
  ctr: { short: "CTR", long: "Click-through ratio" },
  conversions: { short: "Conv.", long: "Conversions" },
  pending_conversions: { short: "Pend. conv.", long: "Pending conversions" },
  impression_sr: { short: "Impr. SR", long: "Impression sales ratio" },
  click_sr: { short: "Click SR", long: "Click sales ratio" },
  revenue: { short: "Rev.", long: "Revenue" },
  basket_value: { short: "BV", long: "Basket value" },
  items: { short: "Items", long: "Number of items" },
  ecpm: { short: "eCPM", long: "Effective cost per mille" },
  ecpc: { short: "eCPC", long: "Effective cost per click" },
  ecps: { short: "eCPS", long: "Effective cost per sale" },
};

export const PERMISSIONS: Record<Permission, string> = {
  banner_activate: "Activate banners",
  banner_deactivate: "Deactivate banners",
  banner_add: "Add banners",
  banner_edit: "Edit banners",
  zone_add: "Add zones",
  zone_delete: "Delete zones",
  zone_edit: "Edit zones",
  zone_invocation: "Generate invocation code",
  zone_link: "Link banners to zones",
  super_account: "Manage the users of this account",
  user_log_access: "Access the user log",
  manager_delete: "Delete items",
};

export function priorityLabel(priority: number): string {
  if (priority === -2) return "Remnant, eCPM";
  if (priority === -1) return "Override";
  return priority === 0 ? "Remnant" : "Contract";
}

/** How a campaign is placed among those of its type: contracts by level, all others by weight. */
export function levelLabel({ priority, weight }: { priority: number; weight: number }): string {
  if (priority <= 0) return `Weight ${weight}`;
  return `${priority > 6 ? "High" : priority > 3 ? "Medium" : "Low"} (${priority})`;
}

export const WEEKDAYS = [
  "Sunday",
  "Monday",
  "Tuesday",
  "Wednesday",
  "Thursday",
  "Friday",
  "Saturday",
];

export function options<K extends string>(labels: Record<K, string>): [K, string][] {
  return Object.entries(labels) as [K, string][];
}
