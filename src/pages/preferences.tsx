import { ArrowDown, ArrowUp } from "lucide-react";
import type { ReactNode } from "react";
import { useFormContext } from "react-hook-form";
import { Navigate, useParams } from "react-router";

import type { AccountPreferences } from "@/api/types/AccountPreferences";
import type { Preferences as Values } from "@/api/types/Preferences";
import type { StatisticsColumn } from "@/api/types/StatisticsColumn";
import { ApiForm, CheckRow, NumberRow, Row, SelectRow, TextRow } from "@/components/form";
import { Loaded, PageHead } from "@/components/page";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Checkbox } from "@/components/ui/controls";
import { api, useApi } from "@/lib/api";
import {
  CONVERSION_STATUSES,
  options,
  STATISTICS_COLUMNS,
  TRACKER_KINDS,
  WEEKDAYS,
} from "@/lib/labels";
import { useSession } from "@/lib/session";

/** Columns in the order they are shown in, followed by those that are not. */
function ColumnsRow() {
  const { watch, setValue } = useFormContext<Values>();
  const chosen = watch("statistics_columns");
  const change = (columns: StatisticsColumn[]) =>
    setValue("statistics_columns", columns, { shouldDirty: true });
  const all = Object.keys(STATISTICS_COLUMNS) as StatisticsColumn[];
  const move = (from: number, to: number) => {
    const columns = [...chosen];
    columns.splice(to, 0, ...columns.splice(from, 1));
    change(columns);
  };
  return (
    <Row label="Statistics columns">
      <ol className="max-w-md divide-y border-y">
        {[...chosen, ...all.filter((column) => !chosen.includes(column))].map((column) => {
          const index = chosen.indexOf(column);
          const { long } = STATISTICS_COLUMNS[column];
          return (
            <li key={column} className="flex h-11 items-center gap-2">
              <label className="flex flex-1 items-center gap-2">
                <Checkbox
                  checked={index >= 0}
                  onChange={(event) =>
                    change(
                      event.target.checked
                        ? [...chosen, column]
                        : chosen.filter((other) => other !== column),
                    )
                  }
                />
                {long}
              </label>
              {index >= 0 && (
                <>
                  <Button
                    variant="ghost"
                    size="icon"
                    aria-label={`Move ${long} up`}
                    disabled={index === 0}
                    onClick={() => move(index, index - 1)}
                  >
                    <ArrowUp />
                  </Button>
                  <Button
                    variant="ghost"
                    size="icon"
                    aria-label={`Move ${long} down`}
                    disabled={index === chosen.length - 1}
                    onClick={() => move(index, index + 1)}
                  >
                    <ArrowDown />
                  </Button>
                </>
              )}
            </li>
          );
        })}
      </ol>
    </Row>
  );
}

function Warnings({ who, name }: { who: string; name: "admin" | "manager" | "advertiser" }) {
  const prefix = `warn_email_${name}` as const;
  return (
    <Card title={`${who} email warnings`}>
      <CheckRow name={prefix} label="Warn when a campaign is about to end" />
      <NumberRow name={`${prefix}_impression_limit`} label="Impressions left" min={0} />
      <NumberRow name={`${prefix}_day_limit`} label="Days left" min={0} />
    </Card>
  );
}

type Group = {
  title: string;
  fields: (keyof Values)[];
  show: (can: (name: keyof Values) => boolean, preferences: AccountPreferences) => ReactNode;
};

const GROUPS: Record<string, Group> = {
  banners: {
    title: "Banners",
    fields: ["default_banner_image_url", "default_banner_destination_url", "default_banner_weight"],
    show: (can) => (
      <Card title="Default banners">
        <TextRow name="default_banner_image_url" label="Default image URL" />
        <TextRow name="default_banner_destination_url" label="Default destination URL" />
        {can("default_banner_weight") && (
          <NumberRow name="default_banner_weight" label="Default banner weight" min={0} />
        )}
      </Card>
    ),
  },
  campaigns: {
    title: "Campaigns",
    fields: ["default_campaign_weight", "contract_ecpm_enabled"],
    show: (can) => (
      <Card title="Campaigns">
        <NumberRow name="default_campaign_weight" label="Default campaign weight" min={0} />
        {can("contract_ecpm_enabled") && (
          <CheckRow
            name="contract_ecpm_enabled"
            label="Let remaining contract impressions compete with remnant campaigns by eCPM"
          />
        )}
      </Card>
    ),
  },
  email: {
    title: "Email reports",
    fields: [
      "warn_email_admin",
      "warn_email_admin_impression_limit",
      "warn_email_admin_day_limit",
      "warn_email_manager",
      "warn_email_manager_impression_limit",
      "warn_email_manager_day_limit",
      "warn_email_advertiser",
      "warn_email_advertiser_impression_limit",
      "warn_email_advertiser_day_limit",
    ],
    show: (can) => (
      <>
        {can("warn_email_admin") && <Warnings who="Administrator" name="admin" />}
        {can("warn_email_manager") && <Warnings who="Manager" name="manager" />}
        {can("warn_email_advertiser") && <Warnings who="Advertiser" name="advertiser" />}
      </>
    ),
  },
  trackers: {
    title: "Trackers",
    fields: ["tracker_default_status", "tracker_default_kind", "tracker_link_campaigns"],
    show: () => (
      <Card title="Trackers">
        <SelectRow
          name="tracker_default_status"
          label="Default status"
          options={options(CONVERSION_STATUSES).filter(([status]) =>
            ["ignored", "pending", "approved"].includes(status),
          )}
        />
        <SelectRow name="tracker_default_kind" label="Default type" options={options(TRACKER_KINDS)} />
        <CheckRow name="tracker_link_campaigns" label="Link new campaigns to trackers by default" />
      </Card>
    ),
  },
  interface: {
    title: "User interface",
    fields: [
      "show_entity_id",
      "hide_inactive",
      "week_start_day",
      "percentage_decimals",
      "statistics_columns",
    ],
    show: (can) => (
      <>
        <Card title="Inventory">
          <CheckRow name="hide_inactive" label="Hide inactive items by default" />
          <CheckRow name="show_entity_id" label="Show the ids of items" />
        </Card>
        <Card title="Statistics">
          <SelectRow
            name="week_start_day"
            label="First day of the week"
            options={WEEKDAYS.slice(0, 2).map((day, index) => [String(index), day])}
          />
          <NumberRow name="percentage_decimals" label="Decimals of percentages" min={0} max={9} />
          {can("statistics_columns") && <ColumnsRow />}
        </Card>
      </>
    ),
  },
  timezone: {
    title: "Timezone",
    fields: ["timezone"],
    show: (_, { timezones }) => (
      <Card title="Timezone">
        <SelectRow name="timezone" label="Timezone" options={timezones.map((zone) => [zone, zone])} />
      </Card>
    ),
  },
};

export function Preferences() {
  const { section = "" } = useParams();
  const { account } = useSession();
  const query = useApi<AccountPreferences>("/preferences");
  const group = GROUPS[section];
  if (!group) return <Navigate to="/preferences/interface" replace />;
  return (
    <>
      <PageHead title={group.title} />
      <Loaded query={query}>
        {(preferences) => {
          const can = (name: keyof Values) => preferences.editable.includes(name);
          // A select box has texts only.
          const { values } = preferences;
          const shown = { ...values, week_start_day: String(values.week_start_day) };
          const fields = group.fields.filter(can);
          return (
            <ApiForm
              key={`${account.id} ${section}`}
              values={shown}
              save={(form) => {
                const sent = { ...form, week_start_day: Number(form.week_start_day) };
                const changes = fields.map((name) => [name, sent[name]]);
                return api.put("/preferences", Object.fromEntries(changes));
              }}
            >
              {group.show(can, preferences)}
            </ApiForm>
          );
        }}
      </Loaded>
    </>
  );
}
