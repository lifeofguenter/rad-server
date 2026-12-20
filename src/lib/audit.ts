import type { AuditEntry } from "@/api/types/AuditEntry";
import { ENTITIES, type EntityKind } from "@/lib/entities";

const OTHERS: Record<string, string> = {
  banner_zones: "Zones of banner",
  campaign_zones: "Zones of campaign",
  campaign_trackers: "Trackers of campaign",
  preferences: "Preferences",
  settings: "Settings",
};

export function contextLabel({ context }: Pick<AuditEntry, "context">): string {
  if (context in ENTITIES) return ENTITIES[context as EntityKind].one;
  return OTHERS[context] ?? context.replaceAll("_", " ");
}

/** Where the object of an entry can be found. */
export function contextPath({ context, context_id: id }: AuditEntry): string | undefined {
  if (context === "banner_zones") return `/banners/${id}/zones`;
  if (context === "campaign_zones") return `/campaigns/${id}/zones`;
  if (context === "campaign_trackers") return `/campaigns/${id}/trackers`;
  if (context === "settings") return "/settings/delivery";
  if (context === "user" || !(context in ENTITIES)) return undefined;
  return `${ENTITIES[context as EntityKind].path}/${id}`;
}
