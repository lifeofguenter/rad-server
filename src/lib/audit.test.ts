import { describe, expect, test } from "vitest";

import type { AuditEntry } from "@/api/types/AuditEntry";
import { contextLabel, contextPath } from "@/lib/audit";

const entry = (context: string, id = 7): AuditEntry => ({
  id: 1,
  at: "2026-12-18T09:30:00Z",
  username: "maria",
  action: "update",
  context,
  context_id: id,
  parent_id: null,
  name: null,
  fields: {},
});

describe("entries of the audit trail", () => {
  test("are named after what they are about", () => {
    expect(contextLabel(entry("campaign"))).toBe("Campaign");
    expect(contextLabel(entry("rule_set"))).toBe("Delivery rule set");
    expect(contextLabel(entry("banner_zones"))).toBe("Zones of banner");
    expect(contextLabel(entry("settings"))).toBe("Settings");
    expect(contextLabel(entry("password_link"))).toBe("password link");
  });

  test("lead to the page of their object", () => {
    expect(contextPath(entry("banner_zones", 3))).toBe("/banners/3/zones");
    expect(contextPath(entry("campaign_zones", 7))).toBe("/campaigns/7/zones");
    expect(contextPath(entry("campaign_trackers", 7))).toBe("/campaigns/7/trackers");
    expect(contextPath(entry("settings", 0))).toBe("/settings/delivery");
    expect(contextPath(entry("zone", 4))).toBe("/zones/4");
    expect(contextPath(entry("rule_set", 2))).toBe("/rule-sets/2");
  });

  test("of users and of what has no page lead nowhere", () => {
    expect(contextPath(entry("user", 5))).toBeUndefined();
    expect(contextPath(entry("preferences", 2))).toBeUndefined();
    expect(contextPath(entry("password_link", 9))).toBeUndefined();
  });
});
