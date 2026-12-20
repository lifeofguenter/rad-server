import type { Current } from "@/api/types/Current";

type Item = {
  title: string;
  to: string;
  /** Further addresses that belong to it. */
  also?: string[];
  children?: Item[];
  /** Begins another group. */
  isFirst?: boolean;
};

export type Section = {
  title: string;
  to: string;
  items: Item[];
};

/** What an account can do, in the order people know it. */
export function menu({ account, permissions, features, is_admin: isAdmin }: Current): Section[] {
  const can = (permission: Current["permissions"][number]) => permissions.includes(permission);
  const { kind } = account;
  const isManager = kind === "manager";
  const list = (...items: (Item | false)[]) => items.filter((item) => item !== false);
  const sections: (Section | false)[] = [
    (kind === "admin" || isManager) && { title: "Home", to: "/", items: [] },
    {
      title: "Statistics",
      to: "/statistics",
      items: list(
        kind === "admin" && { title: "Managers", to: "/statistics", also: ["/statistics/managers"] },
        kind !== "admin" &&
          kind !== "website" && {
            title: isManager ? "Advertisers & campaigns" : "Campaigns",
            to: "/statistics",
            also: ["/statistics/advertisers", "/statistics/campaigns", "/statistics/banners"],
          },
        (isManager || kind === "website") && {
          title: isManager ? "Websites & zones" : "Zones",
          to: isManager ? "/statistics/inventory" : "/statistics",
          also: ["/statistics/websites", "/statistics/zones"],
        },
        { title: isManager || kind === "admin" ? "Global history" : "History", to: "/statistics/history" },
        kind === "advertiser" && { title: "Website distribution", to: "/statistics/inventory" },
        kind === "website" && { title: "Campaign distribution", to: "/statistics/distribution" },
        kind !== "admin" && features.conversions && { title: "Conversions", to: "/statistics/conversions" },
        kind !== "admin" && { title: "Video", to: "/statistics/video" },
        { title: "Advanced reports", to: "/reports" },
      ),
    },
    {
      title: "Inventory",
      to: kind === "admin" ? "/managers" : kind === "website" ? "/zones" : isManager ? "/advertisers" : "/campaigns",
      items: list(
        kind === "admin" && { title: "Account management", to: "/managers" },
        isManager && { title: "Advertisers", to: "/advertisers", also: ["/trackers"] },
        (isManager || kind === "advertiser") && { title: "Campaigns", to: "/campaigns" },
        (isManager || kind === "advertiser") && { title: "Banners", to: "/banners" },
        isManager && { title: "Websites", to: "/websites", isFirst: true },
        (isManager || kind === "website") && { title: "Zones", to: "/zones" },
        kind === "website" &&
          can("zone_invocation") && { title: "Invocation codes", to: "/invocation" },
        isManager && { title: "Delivery rule sets", to: "/rule-sets" },
        isManager &&
          features.direct_selection && { title: "Generate banner code", to: "/tags" },
        kind === "admin" && { title: "Administrator access", to: "/access" },
        kind !== "admin" &&
          can("super_account") && { title: "User access", to: "/access", isFirst: true },
      ),
    },
    {
      title: "Preferences",
      to: "/me",
      items: list(
        {
          title: "User preferences",
          to: "/me",
          children: [
            { title: "Name", to: "/me" },
            { title: "Email address", to: "/me/email" },
            { title: "Password", to: "/me/password" },
            { title: "Second factor", to: "/me/second-factor" },
          ],
        },
        {
          title: "Account preferences",
          to: "/preferences",
          children: list(
            kind !== "advertiser" && { title: "Banners", to: "/preferences/banners" },
            (kind === "admin" || isManager) && { title: "Campaigns", to: "/preferences/campaigns" },
            kind !== "website" && { title: "Email reports", to: "/preferences/email" },
            (kind === "admin" || isManager) && { title: "Trackers", to: "/preferences/trackers" },
            { title: "User interface", to: "/preferences/interface" },
            (kind === "admin" || isManager) && { title: "Timezone", to: "/preferences/timezone" },
          ),
        },
      ),
    },
    isAdmin &&
      kind === "admin" && {
        title: "Configuration",
        to: "/settings/delivery",
        items: [
          {
            title: "Global settings",
            to: "/settings",
            children: [
              { title: "Banner delivery", to: "/settings/delivery" },
              { title: "Banner types", to: "/settings/banners" },
              { title: "Banner logging", to: "/settings/logging" },
              { title: "Email", to: "/settings/email" },
              { title: "Maintenance", to: "/settings/maintenance" },
              { title: "Security", to: "/settings/security" },
              { title: "User interface", to: "/settings/interface" },
              { title: "Geotargeting", to: "/settings/geotargeting" },
            ],
          },
          { title: "Maintenance", to: "/maintenance" },
        ],
      },
    can("user_log_access") && {
      title: "User log",
      to: "/audit",
      items: list(
        { title: "Audit trail", to: "/audit" },
        kind === "admin" && { title: "Event log", to: "/events" },
      ),
    },
  ];
  return sections.filter((section) => section !== false);
}

const covers = (to: string, path: string) =>
  path === to || (to !== "/" && path.startsWith(`${to}/`));

/** How well an address fits an item. The longest match wins. */
export function match(item: Item, path: string): number {
  const own = [item.to, ...(item.also ?? [])].filter((to) => covers(to, path));
  const below = (item.children ?? []).map((child) => match(child, path));
  return Math.max(0, ...own.map((to) => to.length), ...below);
}

export function currentItem(items: Item[], path: string): Item | undefined {
  const best = Math.max(0, ...items.map((item) => match(item, path)));
  return best > 0 ? items.find((item) => match(item, path) === best) : undefined;
}

export function currentSection(sections: Section[], path: string): Section | undefined {
  if (path === "/") return sections.find((section) => section.to === "/");
  return sections.find((section) => currentItem(section.items, path));
}
