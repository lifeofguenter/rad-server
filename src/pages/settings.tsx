import type { ReactNode } from "react";
import { Controller, useFormContext } from "react-hook-form";
import { Navigate, useParams } from "react-router";

import type { GeoState } from "@/api/types/GeoState";
import type { GeotargetingForm } from "@/api/types/GeotargetingForm";
import type { GeotargetingView } from "@/api/types/GeotargetingView";
import type { Settings as Values } from "@/api/types/Settings";
import type { SettingsView } from "@/api/types/SettingsView";
import { ApiForm, AreaRow, CheckRow, DurationRow, LinesRow, NumberRow, Row, SelectRow, TextRow } from "@/components/form";
import { Loaded, PageHead } from "@/components/page";
import { Card, Empty, Notice, Status } from "@/components/ui/card";
import { Checkbox } from "@/components/ui/controls";
import { api, useApi } from "@/lib/api";
import { formatDateTime } from "@/lib/format";
import { BANNER_KINDS, options } from "@/lib/labels";
import { TAG_KINDS } from "@/lib/tag-options";

type Group = { title: string; groups: (keyof Values)[]; show: (view: SettingsView) => ReactNode };

const Fixed = ({ label, children }: { label: string; children: ReactNode }) => (
  <Row label={label}>
    <p className="md:py-3 break-words">{children}</p>
  </Row>
);

type KindProps<T extends string> = { name: string; legend: string; kinds: Record<T, string> };

/** Everything is allowed, except for what is stored. */
function AllowedKinds<T extends string>({ name, legend, kinds }: KindProps<T>) {
  const { control } = useFormContext();
  return (
    <Controller
      name={name}
      control={control}
      render={({ field: { value, onChange }, fieldState: { error } }) => {
        const disabled = value as T[];
        return (
          // The name lets problems that the server finds with the list be shown here.
          <fieldset name={name} className="grid gap-3 border-b py-4">
            <legend className="sr-only">{legend}</legend>
            {options(kinds).map(([kind, text]) => (
              <label key={kind} className="inline-flex items-center gap-2">
                <Checkbox
                  checked={!disabled.includes(kind)}
                  onChange={({ target }) =>
                    onChange(target.checked ? disabled.filter((other) => other !== kind) : [...disabled, kind])
                  }
                />
                {text}
              </label>
            ))}
            {error && <p className="text-[0.8125rem] text-destructive">{error.message}</p>}
          </fieldset>
        );
      }}
    />
  );
}

const SECTIONS: Record<string, Group> = {
  delivery: {
    title: "Banner delivery",
    groups: ["delivery", "fallback", "cookies"],
    show: ({ delivery_url }) => (
      <>
        <Card title="Delivery">
          <Fixed label="Delivery URL">{delivery_url}</Fixed>
          <CheckRow name="delivery.offer_direct" label="Allow direct selection" />
          <CheckRow
            name="delivery.check_direct"
            label="Evaluate delivery rules and caps during direct selection"
          />
          <TextRow name="delivery.link_rel" label="Rel attribute of links" />
          <NumberRow name="delivery.click_url_validity" label="Validity of click URLs" suffix="seconds" />
          <NumberRow name="delivery.view_url_validity" label="Validity of view URLs" suffix="seconds" />
        </Card>
        <Card title="eCPM">
          <CheckRow name="delivery.control_on_pure_cpm" label="Use control ads for CPM campaigns" />
          <NumberRow
            name="delivery.ecpm_selection_rate"
            label="Share of requests ordered by eCPM"
            decimals={4}
            max={1}
          />
        </Card>
        <Card title="Without a banner">
          <TextRow name="fallback.image_url" label="Default image URL" />
          <AreaRow name="fallback.unknown_zone_html" label="HTML for unknown zones" code />
          <AreaRow name="fallback.paused_account_html" label="HTML for suspended accounts" code />
          <AreaRow name="fallback.inactive_account_html" label="HTML for inactive accounts" code />
        </Card>
        <Card title="Cookies">
          <CheckRow name="cookies.enabled" label="Remember viewers with cookies" />
          <TextRow name="cookies.domain" label="Domain" />
          <NumberRow
            name="cookies.lifetime_seconds"
            label="Lifetime"
            suffix="seconds"
            min={60}
            max={34_560_000}
          />
          <NumberRow name="cookies.max_size" label="Maximum size" suffix="bytes" min={256} max={4000} />
        </Card>
      </>
    ),
  },
  banners: {
    title: "Banner types",
    groups: ["banners"],
    show: () => (
      <>
        <Card title="Allowed banner types">
          <AllowedKinds name="banners.disabled_kinds" legend="Allowed banner types" kinds={BANNER_KINDS} />
        </Card>
        <Card title="Allowed invocation codes">
          <AllowedKinds name="banners.disabled_tags" legend="Allowed invocation codes" kinds={TAG_KINDS} />
        </Card>
      </>
    ),
  },
  logging: {
    title: "Banner logging",
    groups: ["logging"],
    show: () => (
      <>
        <Card title="Logging">
          <CheckRow name="logging.requests" label="Log a request every time a banner is requested" />
          <CheckRow name="logging.impressions" label="Log an impression every time a banner is viewed" />
          <CheckRow name="logging.clicks" label="Log a click every time a viewer clicks on a banner" />
          <CheckRow name="logging.conversions" label="Track conversions" />
          <CheckRow name="logging.block_inactive" label="Do not log clicks on stopped banners" />
          <NumberRow
            name="logging.click_block_seconds"
            label="Do not log a further click within"
            suffix="seconds"
          />
        </Card>
        <Card title="New campaigns">
          <DurationRow name="logging.view_window" label="Count views as a conversion within" />
          <DurationRow name="logging.click_window" label="Count clicks as a conversion within" />
        </Card>
        <Card title="Viewers">
          <CheckRow name="logging.identify_viewers" label="Give every viewer an id" />
          <CheckRow name="logging.anonymise_ip" label="Anonymise IP addresses" />
          <CheckRow name="logging.reverse_lookup" label="Look up the host names of viewers" />
        </Card>
        <Card title="Do not log">
          <LinesRow name="logging.ignore_hosts" label="IP addresses and host names" />
          <LinesRow name="logging.ignore_user_agents" label="User agents" />
          <LinesRow name="logging.only_user_agents" label="Only log these user agents" />
        </Card>
      </>
    ),
  },
  email: {
    title: "Email",
    groups: ["email"],
    show: ({ can_send_email, fixed_sender }) => (
      <Card title="Email">
        <Fixed label="Mail server">
          <Status tone={can_send_email ? "success" : "warning"}>
            {can_send_email ? "Configured" : "Missing"}
          </Status>
        </Fixed>
        <CheckRow name="email.enabled" label="Send emails to advertisers and managers" />
        {fixed_sender ? (
          <Fixed label="From">{fixed_sender}</Fixed>
        ) : (
          <>
            <TextRow name="email.from_name" label="From name" />
            <TextRow name="email.from_address" label="From address" type="email" />
          </>
        )}
        <TextRow name="email.from_company" label="From company" />
        <CheckRow name="email.use_manager_details" label="Send in the name of the manager" />
        <CheckRow name="email.log_outgoing" label="Log all outgoing emails" />
      </Card>
    ),
  },
  maintenance: {
    title: "Maintenance",
    groups: ["priority"],
    show: () => (
      <Card title="Priorities">
        <SelectRow
          name="priority.interval_minutes"
          label="Operation interval in minutes"
          options={["5", "10", "15", "20", "30", "60"].map((minutes) => [minutes, minutes])}
        />
        <NumberRow
          name="priority.overdelivery_percent"
          label="Intentional over-delivery"
          decimals={2}
          max={100}
          suffix="%"
        />
        <NumberRow
          name="priority.default_click_ratio"
          label="Default click ratio"
          decimals={6}
          min={0.000001}
          max={1}
        />
        <NumberRow
          name="priority.default_conversion_ratio"
          label="Default conversion ratio"
          decimals={6}
          min={0.000001}
          max={1}
        />
        <NumberRow name="priority.ratio_impressions" label="Impressions needed for own ratios" />
        <NumberRow name="priority.ratio_days" label="Days used for own ratios" min={1} max={365} />
      </Card>
    ),
  },
  security: {
    title: "Security",
    groups: ["security"],
    show: () => (
      <Card title="Users">
        <NumberRow
          name="security.password_min_length"
          label="Minimum length of passwords"
          min={8}
          max={128}
        />
        <CheckRow
          name="security.link_existing_users"
          label="Let managers add users of other accounts to their own"
        />
      </Card>
    ),
  },
  interface: {
    title: "User interface",
    groups: ["interface"],
    show: ({ admin_url }) => (
      <Card title="User interface">
        <Fixed label="Admin URL">{admin_url}</Fixed>
        <TextRow name="interface.application_name" label="Application name" />
        <TextRow name="interface.support_url" label="Support URL" />
      </Card>
    ),
  },
};

const GEO_STATES: Record<GeoState, string> = {
  open: "In use",
  missing: "Missing",
  unreadable: "Cannot be read",
};

/** The fields need each other, unless there is a key already. */
function MaxMindFields({ hasKey }: { hasKey: boolean }) {
  const { watch } = useFormContext<GeotargetingForm>();
  const [account, key] = watch(["account_id", "license_key"]);
  return (
    <Card
      title="MaxMind account"
      actions={
        <a
          href="https://www.maxmind.com/en/geolite2/signup"
          target="_blank"
          rel="noopener noreferrer"
          className="font-semibold underline"
        >
          Create a free account
        </a>
      }
    >
      <TextRow
        name="account_id"
        label="Account ID"
        required={!!key.trim()}
        autoComplete="off"
        className="w-48"
      />
      <TextRow
        name="license_key"
        label="License key"
        type="password"
        required={!!account.trim() && !hasKey}
        autoComplete="off"
        placeholder={hasKey ? "Saved" : undefined}
      />
    </Card>
  );
}

function Geotargeting() {
  const query = useApi<GeotargetingView>("/settings/geotargeting");
  const time = (at: string) => formatDateTime(at, "UTC");
  return (
    <>
      <PageHead title="Geotargeting" />
      <Loaded query={query}>
        {({ databases, account_id, has_license_key, checked_at, problem, is_fixed }) => (
          <>
            {problem && (
              <Notice kind="error">
                {problem} {checked_at && `(${time(checked_at)})`}
              </Notice>
            )}
            <Card title="Databases">
              {databases.length === 0 && <Empty>No databases</Empty>}
              {databases.map(({ file, state, kind, built_at }, index) => (
                <Fixed key={file ?? index} label={kind ?? "Database"}>
                  <Status tone={state === "open" ? "success" : "destructive"}>{GEO_STATES[state]}</Status>{" "}
                  {file} {built_at && `(${time(built_at)})`}
                </Fixed>
              ))}
            </Card>
            {is_fixed ? (
              <Card title="MaxMind account">
                <Fixed label="Account ID">{account_id}</Fixed>
                <Fixed label="License key">
                  <Status tone="success">Set</Status>
                </Fixed>
              </Card>
            ) : (
              <ApiForm
                values={{ account_id, license_key: "" }}
                save={(form) => api.put<GeotargetingView>("/settings/geotargeting", form)}
              >
                <MaxMindFields hasKey={has_license_key} />
              </ApiForm>
            )}
          </>
        )}
      </Loaded>
    </>
  );
}

const GEOTARGETING = "geotargeting";

export function Settings() {
  const { section = "" } = useParams();
  const query = useApi<SettingsView>(section === GEOTARGETING ? null : "/settings");
  if (section === GEOTARGETING) return <Geotargeting />;
  const group = SECTIONS[section];
  if (!group) return <Navigate to="/settings/delivery" replace />;
  return (
    <>
      <PageHead title={group.title} />
      <Loaded query={query}>
        {(view) => {
          const { priority } = view.settings;
          const values = {
            ...view.settings,
            priority: { ...priority, interval_minutes: String(priority.interval_minutes) },
          };
          return (
            <ApiForm
              key={section}
              values={values}
              save={(form) => {
                const interval_minutes = Number(form.priority.interval_minutes);
                const sent = { ...form, priority: { ...form.priority, interval_minutes } };
                return api.put(
                  "/settings",
                  Object.fromEntries(group.groups.map((name) => [name, sent[name]])),
                );
              }}
            >
              {group.show(view)}
            </ApiForm>
          );
        }}
      </Loaded>
    </>
  );
}
