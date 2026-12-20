import type { Condition } from "@/api/types/Condition";
import type { GeoDetail } from "@/api/types/GeoDetail";
import type { Rule } from "@/api/types/Rule";

export type RuleType = Condition["type"];

type Kind = { group: "Client" | "Geo" | "Site" | "Time"; label: string; create: (timezone: string) => Condition };

/** Everything a delivery rule can look at, in the order Revive lists it. */
export const RULES: Record<RuleType, Kind> = {
  browser: {
    group: "Client",
    label: "Browser and version",
    create: () => ({ type: "browser", name: "Chrome", op: null, version: "" }),
  },
  client_domain: {
    group: "Client",
    label: "Domain",
    create: () => ({ type: "client_domain", op: "is", value: "" }),
  },
  ip: { group: "Client", label: "IP address", create: () => ({ type: "ip", op: "within", value: "" }) },
  language: {
    group: "Client",
    label: "Language",
    create: () => ({ type: "language", op: "any_of", values: [] }),
  },
  os: {
    group: "Client",
    label: "Operating system and version",
    create: () => ({ type: "os", name: "Windows", op: null, version: "" }),
  },
  user_agent: {
    group: "Client",
    label: "User agent",
    create: () => ({ type: "user_agent", op: "contains", value: "" }),
  },
  city: {
    group: "Geo",
    label: "City",
    create: () => ({ type: "city", op: "any_of", country: "", values: [] }),
  },
  connection_type: {
    group: "Geo",
    label: "Connection type",
    create: () => ({ type: "connection_type", op: "any_of", values: [] }),
  },
  continent: {
    group: "Geo",
    label: "Continent",
    create: () => ({ type: "continent", op: "any_of", values: [] }),
  },
  country: {
    group: "Geo",
    label: "Country",
    create: () => ({ type: "country", op: "any_of", values: [] }),
  },
  lat_long: {
    group: "Geo",
    label: "Latitude and longitude",
    create: () => ({ type: "lat_long", op: "within", south: 0, north: 0, west: 0, east: 0 }),
  },
  organisation: {
    group: "Geo",
    label: "Organisation or ISP",
    create: () => ({ type: "organisation", op: "is", value: "" }),
  },
  postal_code: {
    group: "Geo",
    label: "Postal code",
    create: () => ({ type: "postal_code", op: "is", value: "" }),
  },
  subdivision1: {
    group: "Geo",
    label: "Region (first level)",
    create: () => ({ type: "subdivision1", op: "any_of", country: "US", values: [] }),
  },
  subdivision2: {
    group: "Geo",
    label: "Region (second level)",
    create: () => ({ type: "subdivision2", op: "any_of", country: "GB", values: [] }),
  },
  us_metro: {
    group: "Geo",
    label: "US metro area",
    create: () => ({ type: "us_metro", op: "any_of", values: [] }),
  },
  rule_set: {
    group: "Site",
    label: "Delivery rule set",
    create: () => ({ type: "rule_set", op: "any_of", ids: [] }),
  },
  hostname: {
    group: "Site",
    label: "Hostname",
    create: () => ({ type: "hostname", op: "any_of", values: [] }),
  },
  page_url: {
    group: "Site",
    label: "Page URL",
    create: () => ({ type: "page_url", op: "contains", value: "" }),
  },
  referrer: {
    group: "Site",
    label: "Referring page",
    create: () => ({ type: "referrer", op: "contains", value: "" }),
  },
  registrable_domain: {
    group: "Site",
    label: "Registrable domain",
    create: () => ({ type: "registrable_domain", op: "any_of", values: [] }),
  },
  source: { group: "Site", label: "Source", create: () => ({ type: "source", op: "is", value: "" }) },
  variable: {
    group: "Site",
    label: "Variable",
    create: () => ({ type: "variable", name: "", op: "is", value: "" }),
  },
  date: {
    group: "Time",
    label: "Date",
    create: (timezone) => ({ type: "date", op: "equal", date: "", timezone }),
  },
  day: {
    group: "Time",
    label: "Day of the week",
    create: (timezone) => ({ type: "day", op: "any_of", values: [], timezone }),
  },
  hour: {
    group: "Time",
    label: "Hour of the day",
    create: (timezone) => ({ type: "hour", op: "any_of", values: [], timezone }),
  },
};

export const RULE_TYPES = Object.keys(RULES) as RuleType[];

/** What a database has to know for a rule to ever apply. */
const NEEDS: Partial<Record<RuleType, GeoDetail>> = {
  city: "city",
  connection_type: "connection_type",
  continent: "country",
  country: "country",
  lat_long: "city",
  organisation: "organisation",
  postal_code: "city",
  subdivision1: "city",
  subdivision2: "city",
  us_metro: "city",
};

/** Whether there is a database for what the rule looks at. */
export function canApply(type: RuleType, geo: GeoDetail[]): boolean {
  const need = NEEDS[type];
  return !need || geo.includes(need);
}

/** The rules of a set cannot refer to other sets. */
export function ruleGroups(withRuleSets: boolean, geo: GeoDetail[]): [string, RuleType[]][] {
  const types = RULE_TYPES.filter((type) => (withRuleSets || type !== "rule_set") && canApply(type, geo));
  return [...Map.groupBy(types, (type) => RULES[type].group)];
}

export function addRule(rules: Rule[], type: RuleType, timezone: string): Rule[] {
  return [...rules, { logical: "and", ...RULES[type].create(timezone) }];
}

export function moveItem<T>(items: T[], from: number, to: number): T[] {
  const moved = [...items];
  moved.splice(to, 0, ...moved.splice(from, 1));
  return moved;
}

/** `and` binds tighter than `or`: rules joined by `and` belong together. */
export function isGroupStart(rules: Rule[], index: number): boolean {
  return index > 0 && rules[index]?.logical === "or";
}
