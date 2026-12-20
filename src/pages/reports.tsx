import { Download } from "lucide-react";
import { useState } from "react";

import type { AccountKind } from "@/api/types/AccountKind";
import type { AdvertiserItem } from "@/api/types/AdvertiserItem";
import type { CampaignView } from "@/api/types/CampaignView";
import type { WebsiteItem } from "@/api/types/WebsiteItem";
import { Row } from "@/components/form";
import { PageHead } from "@/components/page";
import { type Period, periodOf, PeriodPicker, type Preset } from "@/components/period";
import { Button } from "@/components/ui/button";
import { Card, Notice } from "@/components/ui/card";
import { Combobox } from "@/components/ui/combobox";
import { Checkbox, Select } from "@/components/ui/controls";
import { download, useApi, useChange, withQuery } from "@/lib/api";
import { today } from "@/lib/format";
import { useSession } from "@/lib/session";

type Limit = "advertiser" | "campaign" | "website";

type Report = {
  id: string;
  title: string;
  accounts: AccountKind[];
  limits: Limit[];
  /** Has to be chosen. */
  required?: Limit;
  sheets: [string, string][];
  needsConversions?: boolean;
};

const REPORTS: Report[] = [
  {
    id: "advertising-analysis",
    title: "Advertising analysis report",
    accounts: ["manager", "website"],
    limits: ["advertiser", "website"],
    sheets: [
      ["daily", "Daily breakdown"],
      ["campaign", "Campaign breakdown"],
      ["zone", "Zone breakdown"],
    ],
  },
  {
    id: "campaign-analysis",
    title: "Campaign analysis report",
    accounts: ["manager", "advertiser"],
    limits: ["campaign"],
    required: "campaign",
    sheets: [
      ["daily", "Daily breakdown"],
      ["banner", "Banner breakdown"],
      ["zone", "Zone breakdown"],
    ],
  },
  {
    id: "campaign-delivery",
    title: "Campaign delivery report",
    accounts: ["manager", "advertiser"],
    limits: ["advertiser", "website"],
    sheets: [],
  },
  {
    id: "conversion-tracking",
    title: "Conversion tracking report",
    accounts: ["manager", "advertiser", "website"],
    limits: ["advertiser", "campaign", "website"],
    sheets: [
      ["performance", "Performance by day"],
      ["connections", "Conversions by day"],
      ["variables", "Variables by day"],
      ["values", "Variables by value"],
      ["detail", "Conversion detail"],
    ],
    needsConversions: true,
  },
  {
    id: "account-breakdown",
    title: "Account breakdown",
    accounts: ["admin"],
    limits: [],
    sheets: [],
  },
];

const ANY: Record<Limit, string> = {
  advertiser: "All advertisers",
  campaign: "All campaigns",
  website: "All websites",
};
const LABELS: Record<Limit, string> = {
  advertiser: "Advertiser",
  campaign: "Campaign",
  website: "Website",
};

type LimitProps = { limit: Limit; required: boolean; value: number; onChange: (id: number) => void };

function LimitRow({ limit, required, value, onChange }: LimitProps) {
  const query = useApi<(AdvertiserItem | CampaignView | WebsiteItem)[]>(`/${limit}s`);
  const choices = (query.data ?? []).map((row) => ({
    value: row.id,
    label: row.name,
    group: "advertiser" in row ? row.advertiser : undefined,
  }));
  return (
    <Row label={LABELS[limit]} required={required}>
      <Combobox
        label={LABELS[limit]}
        choices={required ? choices : [{ value: 0, label: ANY[limit] }, ...choices]}
        value={required && value === 0 ? null : value}
        onChange={onChange}
      />
    </Row>
  );
}

function ReportForm({ report }: { report: Report }) {
  const { account, preferences } = useSession();
  const [preset, setPreset] = useState<Preset>("last_month");
  const [specific, setSpecific] = useState<Period>({});
  const [chosen, setChosen] = useState<Partial<Record<Limit, number>>>({});
  const [sheets, setSheets] = useState(report.sheets.map(([id]) => id));
  const period =
    preset === "specific"
      ? specific
      : periodOf(preset, today(preferences.timezone), preferences.week_start_day);
  // Nobody but managers sees several advertisers or websites, and websites see no campaigns.
  const limits = report.limits.filter(
    (limit) => account.kind === "manager" || (limit === "campaign" && account.kind === "advertiser"),
  );
  const save = useChange(
    () =>
      download(
        withQuery(`/reports/${report.id}`, {
          ...period,
          ...Object.fromEntries(Object.entries(chosen).filter(([, id]) => id > 0)),
          sheets: sheets.join(","),
        }),
      ),
    { silent: true },
  );
  const { message, fields } = save.error?.problem ?? { message: "", fields: {} };
  return (
    <form
      onSubmit={(event) => {
        event.preventDefault();
        save.mutate(undefined);
      }}
    >
      {save.error && (
        <Notice kind="error">
          <p>{message}</p>
          {Object.entries(fields).map(([name, text]) => (
            <p key={name}>
              {name}: {text}
            </p>
          ))}
        </Notice>
      )}
      <Card title={report.title}>
        <Row label="Period">
          <PeriodPicker
            preset={preset}
            period={period}
            change={({ period: next, from, to }) => {
              setPreset(next as Preset);
              setSpecific({ from: from ?? undefined, to: to ?? undefined });
            }}
          />
        </Row>
        {limits.map((limit) => (
          <LimitRow
            key={limit}
            limit={limit}
            required={report.required === limit}
            value={chosen[limit] ?? 0}
            onChange={(id) => setChosen({ ...chosen, [limit]: id })}
          />
        ))}
        {report.sheets.length > 0 && (
          <Row label="Worksheets">
            <div className="flex flex-col gap-3 py-1 md:py-3">
              {report.sheets.map(([id, title]) => (
                <label key={id} className="flex items-center gap-2">
                  <Checkbox
                    checked={sheets.includes(id)}
                    onChange={(event) =>
                      setSheets(
                        event.target.checked
                          ? [...sheets, id]
                          : sheets.filter((other) => other !== id),
                      )
                    }
                  />
                  {title}
                </label>
              ))}
            </div>
          </Row>
        )}
      </Card>
      <div className="flex justify-end">
        <Button
          type="submit"
          variant="primary"
          busy={save.isPending}
          disabled={!!report.required && !chosen[report.required]}
        >
          <Download />
          Generate report
        </Button>
      </div>
    </form>
  );
}

export function Reports() {
  const { account, features } = useSession();
  const reports = REPORTS.filter(
    ({ accounts, needsConversions }) =>
      accounts.includes(account.kind) && (!needsConversions || features.conversions),
  );
  const [id, setId] = useState(reports[0]?.id);
  const report = reports.find((report) => report.id === id) ?? reports[0];
  return (
    <>
      <PageHead title="Advanced reports" />
      {reports.length > 1 && (
        <Card title="Report">
          <Row label="Report" htmlFor="report">
            <Select id="report" value={report?.id} onChange={(event) => setId(event.target.value)}>
              {reports.map(({ id, title }) => (
                <option key={id} value={id}>
                  {title}
                </option>
              ))}
            </Select>
          </Row>
        </Card>
      )}
      {report && <ReportForm key={report.id} report={report} />}
    </>
  );
}
