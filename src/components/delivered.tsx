import type { CampaignView } from "@/api/types/CampaignView";
import type { CountedAction } from "@/api/types/CountedAction";
import { formatNumber, formatPercent } from "@/lib/format";
import { useSession } from "@/lib/session";

const ACTIONS: CountedAction[] = ["impressions", "clicks", "conversions"];

type Figures = Pick<CampaignView, `target_${CountedAction}` | `delivered_${CountedAction}`>;

/**
 * What a campaign has delivered of what is booked. Of several targets the one that is closest to its
 * end comes first, because the first that is reached ends the campaign.
 */
export function progressOf(campaign: Figures, hasConversions = true) {
  const booked = ACTIONS.flatMap((action) => {
    if (action === "conversions" && !hasConversions) return [];
    const target = campaign[`target_${action}`];
    const delivered = campaign[`delivered_${action}`];
    return target ? { action, target, delivered, share: Math.min(1, delivered / target) } : [];
  });
  return booked.toSorted((a, b) => b.share - a.share);
}

/** Rounded down: nothing is complete before all of it was delivered. */
export function percentOf({ delivered, target }: { delivered: number; target: number }): string {
  return formatPercent(Math.min(100, Math.floor((100 * delivered) / target)) / 100, 0);
}

const RADIUS = 14;
const LENGTH = 2 * Math.PI * RADIUS;

/** A ring that fills up. It is dashed if nothing is booked. */
export function Delivered({ campaign }: { campaign: Figures }) {
  const { features } = useSession();
  const [progress, ...others] = progressOf(campaign, features.conversions);
  const share = progress?.share ?? 0;
  const percent = progress ? percentOf(progress) : "";
  // Impressions are what is meant if nothing else is named.
  const hasUnit = progress && (others.length > 0 || progress.action !== "impressions");
  const unit = hasUnit ? ` ${progress.action}` : "";
  return (
    <div className="flex items-center gap-3">
      <svg
        viewBox="0 0 36 36"
        role="img"
        aria-label={progress ? `${percent} delivered` : "No delivery target"}
        className="size-8 shrink-0"
        fill="none"
        strokeWidth="5"
      >
        <circle
          cx="18"
          cy="18"
          r={RADIUS}
          className={share === 1 || !progress ? "stroke-muted-foreground" : "stroke-border"}
          strokeDasharray={progress ? undefined : "3 4.33"}
        />
        {share > 0 && share < 1 && (
          <circle
            cx="18"
            cy="18"
            r={RADIUS}
            className="stroke-primary"
            strokeDasharray={`${share * LENGTH} ${LENGTH}`}
            transform="rotate(-90 18 18)"
          />
        )}
      </svg>
      <div className="min-w-0">
        <div>
          {formatNumber(progress?.delivered ?? campaign.delivered_impressions)}
          {unit}
        </div>
        <div className="truncate text-[0.8125rem] text-muted-foreground">
          {progress ? `of ${formatNumber(progress.target)} · ${percent}` : "No target"}
        </div>
        {others.map(({ action, target, delivered }) => (
          <div key={action} className="text-[0.8125rem] text-muted-foreground">
            {formatNumber(delivered)} of {formatNumber(target)} {action}
          </div>
        ))}
      </div>
    </div>
  );
}
