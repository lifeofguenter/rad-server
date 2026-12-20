import { Plus } from "lucide-react";
import { lazy, Suspense, useState } from "react";
import { Link, Navigate } from "react-router";

import type { AuditEntry } from "@/api/types/AuditEntry";
import type { Dashboard } from "@/api/types/Dashboard";
import type { DashboardDay } from "@/api/types/DashboardDay";
import { Kpis } from "@/components/kpis";
import { AddLink } from "@/components/list";
import { Loaded, Loading, PageHead } from "@/components/page";
import { Button } from "@/components/ui/button";
import { Card, Empty, Status, type Tone } from "@/components/ui/card";
import { Choices } from "@/components/ui/controls";
import { useApi, withQuery } from "@/lib/api";
import { contextLabel, contextPath } from "@/lib/audit";
import { ENTITIES } from "@/lib/entities";
import { formatCompact, formatDateTime, formatDay, formatNumber, formatPercent } from "@/lib/format";
import { CAMPAIGN_STATUSES } from "@/lib/labels";
import { useCan, useSession } from "@/lib/session";
import { ManagerList } from "@/pages/accounts";

const Chart = lazy(() => import("@/components/history-chart"));

const ratio = (clicks: number, impressions: number) => (impressions > 0 ? clicks / impressions : 0);

const MEASURES = {
  impressions: { title: "Impressions", of: ({ impressions }: DashboardDay) => impressions },
  clicks: { title: "Clicks", of: ({ clicks }: DashboardDay) => clicks },
  ctr: { title: "CTR", of: ({ clicks, impressions }: DashboardDay) => ratio(clicks, impressions) },
};

/** Today and the six days before. */
function Week({ days, previous_impressions, previous_clicks }: Dashboard) {
  const [shown, setShown] = useState<keyof typeof MEASURES>("impressions");
  const impressions = days.reduce((sum, day) => sum + day.impressions, 0);
  const clicks = days.reduce((sum, day) => sum + day.clicks, 0);
  const ctr = ratio(clicks, impressions);
  const { title, of } = MEASURES[shown];
  const total = { impressions: impressions / days.length, clicks: clicks / days.length, ctr };
  const format = (value: number) => (shown === "ctr" ? formatPercent(value) : formatNumber(value));
  const [from, to] = [days[0]?.day, days.at(-1)?.day];
  return (
    <>
      <Kpis
        before="previous 7 days"
        items={[
          {
            title: "Impressions",
            value: formatNumber(impressions),
            change: { now: impressions, before: previous_impressions },
          },
          { title: "Clicks", value: formatNumber(clicks), change: { now: clicks, before: previous_clicks } },
          {
            title: "CTR",
            value: formatPercent(ctr),
            change: { now: ctr, before: ratio(previous_clicks, previous_impressions), isRatio: true },
          },
        ]}
      />
      <Card
        title={`${title} per day`}
        actions={
          <div className="flex flex-wrap items-center gap-x-6">
            <Choices
              label="Shown in the chart"
              value={shown}
              onChange={setShown}
              choices={[
                ["impressions", "Impressions"],
                ["clicks", "Clicks"],
                ["ctr", "CTR"],
              ]}
            />
            {/* The same days as a table. */}
            <Link
              to={withQuery("/statistics/history", { period: "specific", from, to })}
              className="text-primary hover:underline"
            >
              Global history
            </Link>
          </div>
        }
      >
        <Suspense fallback={<Loading />}>
          <Chart
            label={title}
            points={days.map((day) => ({
              name: day.day === to ? "Today" : formatDay(day.day),
              value: of(day),
            }))}
            average={total[shown]}
            format={format}
            formatTick={(value) => (shown === "ctr" ? formatPercent(value, 1) : formatCompact(value))}
          />
        </Suspense>
      </Card>
    </>
  );
}

/** What happened to a campaign, from the fields that were changed. */
export function activity({ action, fields }: AuditEntry): { label: string; tone: Tone } {
  if (action === "create") return { label: "Added", tone: "info" };
  if (action === "delete") return { label: "Deleted", tone: "destructive" };
  const status = (fields.status as { to?: keyof typeof CAMPAIGN_STATUSES } | undefined)?.to;
  if (status === "running") return { label: "Started", tone: "success" };
  if (status === "paused") return { label: "Paused", tone: "warning" };
  return { label: status ? CAMPAIGN_STATUSES[status] : "Changed", tone: "neutral" };
}

const ACTIONS = { create: "added", update: "changed", delete: "deleted" };

function EntryName({ entry }: { entry: AuditEntry }) {
  const name = entry.name ?? `#${entry.context_id}`;
  const to = entry.action === "delete" ? undefined : contextPath(entry);
  return to ? (
    <Link to={to} className="font-semibold hover:underline">
      {name}
    </Link>
  ) : (
    <span>{name}</span>
  );
}

const SHORTCUTS = ["advertiser", "campaign", "banner", "website", "zone"] as const;

function Shortcuts() {
  const can = useCan();
  return (
    <nav aria-label="Shortcuts" className="flex flex-wrap gap-2">
      {SHORTCUTS.filter((kind) => kind !== "zone" || can("zone_add")).map((kind) => (
        <Button key={kind} size="sm" asChild>
          <Link to={`${ENTITIES[kind].path}/new`}>
            <Plus aria-hidden />
            Add {ENTITIES[kind].one.toLowerCase()}
          </Link>
        </Button>
      ))}
    </nav>
  );
}

export function Home() {
  const { account, preferences, permissions } = useSession();
  const hasDashboard = account.kind === "admin" || account.kind === "manager";
  const query = useApi<Dashboard>(hasDashboard ? "/dashboard" : null);
  if (!hasDashboard) return <Navigate to="/statistics" replace />;
  const time = (at: string) => formatDateTime(at, preferences.timezone);
  return (
    <>
      <PageHead
        title="Home"
        actions={account.kind === "admin" ? <AddLink kind="manager" to="/managers/new" /> : <Shortcuts />}
      />
      {account.kind === "admin" && <ManagerList />}
      <Loaded query={query}>
        {(dashboard) => {
          return (
            <>
              <Week {...dashboard} />
              <div className="grid gap-x-10 gap-y-9 *:mb-0 xl:grid-cols-2">
                <Card title="Campaign activity">
                  {dashboard.campaigns.length > 0 ? (
                    <ul className="divide-y border-y">
                      {dashboard.campaigns.map((entry) => {
                        const { label, tone } = activity(entry);
                        return (
                          <li key={entry.id} className="flex min-h-12 items-center gap-4 py-2">
                            <div className="min-w-0 flex-1 truncate">
                              <EntryName entry={entry} />
                            </div>
                            <Status tone={tone}>{label}</Status>
                            <time dateTime={entry.at} className="text-[0.8125rem] text-muted-foreground tabular-nums">
                              {time(entry.at)}
                            </time>
                          </li>
                        );
                      })}
                    </ul>
                  ) : (
                    <Empty>
                      <p>{dashboard.has_campaigns ? "No recent activity" : "No campaigns"}</p>
                      {!dashboard.has_campaigns && account.kind === "manager" && (
                        <Button variant="primary" asChild>
                          <Link to="/campaigns/new">Add campaign</Link>
                        </Button>
                      )}
                    </Empty>
                  )}
                </Card>
                <Card
                  title="Recent changes"
                  actions={
                    permissions.includes("user_log_access") && (
                      <Link to="/audit" className="text-primary hover:underline">
                        Audit trail
                      </Link>
                    )
                  }
                >
                  {dashboard.changes.length > 0 ? (
                    <ul className="divide-y border-y">
                      {dashboard.changes.map((entry) => (
                        <li key={entry.id} className="flex min-h-12 items-center gap-4 py-2">
                          <div className="min-w-0 flex-1 break-words">
                            {entry.username} {ACTIONS[entry.action]} {contextLabel(entry).toLowerCase()}{" "}
                            <EntryName entry={entry} />
                          </div>
                          <time dateTime={entry.at} className="text-[0.8125rem] text-muted-foreground tabular-nums">
                            {time(entry.at)}
                          </time>
                        </li>
                      ))}
                    </ul>
                  ) : (
                    <Empty>No recent changes</Empty>
                  )}
                </Card>
              </div>
            </>
          );
        }}
      </Loaded>
    </>
  );
}
