/** Everything in the inventory, with its name and address. */
export const ENTITIES = {
  admin: { one: "Administrator", many: "Administrators", path: "/access" },
  manager: { one: "Manager", many: "Managers", path: "/managers" },
  advertiser: { one: "Advertiser", many: "Advertisers", path: "/advertisers" },
  campaign: { one: "Campaign", many: "Campaigns", path: "/campaigns" },
  banner: { one: "Banner", many: "Banners", path: "/banners" },
  tracker: { one: "Tracker", many: "Trackers", path: "/trackers" },
  website: { one: "Website", many: "Websites", path: "/websites" },
  zone: { one: "Zone", many: "Zones", path: "/zones" },
  rule_set: { one: "Delivery rule set", many: "Delivery rule sets", path: "/rule-sets" },
  user: { one: "User", many: "Users", path: "/access" },
} satisfies Record<string, { one: string; many: string; path: string }>;

export type EntityKind = keyof typeof ENTITIES;

/** Such as "1 banner" or "4 banners". */
export function countOf(count: number, kind: EntityKind): string {
  const { one, many } = ENTITIES[kind];
  return `${count.toLocaleString("en-US")} ${(count === 1 ? one : many).toLowerCase()}`;
}
