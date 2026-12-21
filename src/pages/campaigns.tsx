import { Copy, MoveRight, Pause, Play, Plus, Trash2 } from "lucide-react";
import { type ReactNode, useState } from "react";
import { useFormContext } from "react-hook-form";
import { Link, Navigate, useNavigate, useParams, useSearchParams } from "react-router";

import type { AdvertiserItem } from "@/api/types/AdvertiserItem";
import type { AdvertiserView } from "@/api/types/AdvertiserView";
import type { CampaignForm } from "@/api/types/CampaignForm";
import type { CampaignStatus } from "@/api/types/CampaignStatus";
import type { CampaignTrackers } from "@/api/types/CampaignTrackers";
import type { CampaignView } from "@/api/types/CampaignView";
import type { CountedAction } from "@/api/types/CountedAction";
import type { Created } from "@/api/types/Created";
import type { RevenueType } from "@/api/types/RevenueType";
import type { StatusChange } from "@/api/types/StatusChange";
import { DataTable } from "@/components/data-table";
import { Delivered, progressOf } from "@/components/delivered";
import {
  ApiForm,
  AreaRow,
  CapFields,
  CheckRow,
  DateRow,
  DurationRow,
  NumberField,
  NumberRow,
  RadioRow,
  Row,
  SelectRow,
  TextRow,
} from "@/components/form";
import {
  AddLink,
  CountLink,
  DeleteButton,
  NameCell,
  useListFilter,
  useRemove,
} from "@/components/list";
import { MoveToAdvertiser } from "@/components/move";
import { Loaded, PageHead } from "@/components/page";
import { TrackerLinks } from "@/components/tracker-links";
import { Button } from "@/components/ui/button";
import { Card, Notice, Status, type Tone } from "@/components/ui/card";
import { Combobox } from "@/components/ui/combobox";
import { Filter, parseNumber, Select } from "@/components/ui/controls";
import { Menu, MenuItem, MenuLine, MenuLink, RowMenu } from "@/components/ui/overlay";
import { ZoneLinks } from "@/components/zone-links";
import { api, useApi, useChange, withQuery } from "@/lib/api";
import { formatDateTime, formatDays, formatMoney, formatNumber } from "@/lib/format";
import {
  CAMPAIGN_STATUSES,
  INACTIVE_REASONS,
  levelLabel,
  options,
  priorityLabel,
  REVENUE_TYPES,
} from "@/lib/labels";
import { useObject } from "@/lib/object";
import { parentOf, requireParent } from "@/lib/parent";
import { useCan, useSession } from "@/lib/session";
import { useAdvertiserTabs } from "@/pages/accounts";

const TONES: Record<CampaignStatus, Tone> = {
  running: "success",
  paused: "warning",
  awaiting: "info",
  expired: "neutral",
  inactive: "neutral",
};

export function CampaignState({ status }: { status: CampaignStatus }) {
  return <Status tone={TONES[status]}>{CAMPAIGN_STATUSES[status]}</Status>;
}

type ListProps = {
  /** Only the campaigns of this one. */
  advertiser?: number;
  /** Chooses the advertiser. Comes before the other filters. */
  advertisers?: ReactNode;
};

function CampaignList({ advertiser, advertisers }: ListProps) {
  const { account, features, preferences } = useSession();
  const can = useCan();
  const isManager = account.kind === "manager";
  const query = useApi<CampaignView[]>("/campaigns");
  const [selected, setSelected] = useState<number[]>([]);
  const filter = useListFilter<CampaignView>("campaign", {
    names: CAMPAIGN_STATUSES,
    active: ["running", "awaiting"],
    of: ({ status }) => status,
  });
  const remove = useRemove("campaign", () => setSelected([]));
  const change = useChange((change: StatusChange) => api.put("/campaigns/status", change), {
    onSuccess: () => setSelected([]),
  });
  return (
    <Loaded query={query}>
      {(loaded) => {
        const all = advertiser ? loaded.filter(({ advertiser_id }) => advertiser_id === advertiser) : loaded;
        return (
        <>
          {filter.toolbar(all, advertisers)}
          <Card>
            <DataTable
              label="Campaigns"
              kind="campaign"
              rows={filter.apply(all)}
              id={(row) => row.id}
              name={(row) => row.name}
              selection={
                isManager
                  ? {
                      ids: selected,
                      onChange: setSelected,
                      actions: (ids) => (
                        <>
                          <Button size="sm" onClick={() => change.mutate({ ids, active: true })}>
                            <Play />
                            Activate
                          </Button>
                          <Button size="sm" onClick={() => change.mutate({ ids, active: false })}>
                            <Pause />
                            Pause
                          </Button>
                          {can("manager_delete") && <DeleteButton onClick={() => void remove(ids)} />}
                        </>
                      ),
                    }
                  : undefined
              }
              initialSort={{ key: "name", descending: false }}
              empty={all.length > 0 ? "No matching campaigns" : "No campaigns"}
              columns={[
                {
                  key: "name",
                  title: "Campaign",
                  width: 13.5,
                  grow: true,
                  sort: (row) => row.name,
                  cell: (row) => (
                    <NameCell
                      id={row.id}
                      name={row.name}
                      to={isManager ? `/campaigns/${row.id}` : `/campaigns/${row.id}/banners`}
                      notes={[
                        <CountLink
                          key="banners"
                          count={row.banners}
                          unit={row.banners === 1 ? "banner" : "banners"}
                          to={`/campaigns/${row.id}/banners`}
                        />,
                        advertiser === undefined && isManager && row.advertiser,
                      ]}
                    />
                  ),
                },
                {
                  key: "status",
                  title: "Status",
                  width: 7.75,
                  sort: (row) => CAMPAIGN_STATUSES[row.status],
                  cell: (row) => <CampaignState status={row.status} />,
                },
                {
                  key: "runs",
                  title: "Runs",
                  width: 12.5,
                  // Those without an end date last the longest.
                  sort: (row) => row.ends_on ?? "9999",
                  cell: (row) => formatDays(row.starts_on, row.ends_on),
                },
                {
                  key: "level",
                  title: "Priority",
                  width: 7.75,
                  sort: (row) => row.priority * 1_000_000 + row.weight,
                  cell: (row) => (
                    <>
                      {levelLabel(row)}
                      <div className="text-[0.8125rem] whitespace-nowrap text-muted-foreground">
                        {priorityLabel(row.priority)}
                      </div>
                    </>
                  ),
                },
                {
                  key: "delivered",
                  title: "Delivered",
                  width: 12.75,
                  sort: (row) => progressOf(row, features.conversions)[0]?.share ?? -1,
                  cell: (row) => <Delivered campaign={row} />,
                },
                {
                  key: "updated",
                  title: "Updated",
                  isOptional: true,
                  width: 10.25,
                  sort: (row) => row.updated_at,
                  cell: (row) => formatDateTime(row.updated_at, preferences.timezone),
                },
                {
                  key: "actions",
                  title: "Actions",
                  isTitleHidden: true,
                  width: 3.5,
                  end: true,
                  cell: (row) => (
                    <RowMenu name={row.name}>
                      <MenuLink to={`/campaigns/${row.id}/banners`}>Banners</MenuLink>
                      {isManager && (
                        <>
                          <MenuLink to={`/banners/new?campaign=${row.id}`}>Add banner</MenuLink>
                          <MenuLink to={`/campaigns/${row.id}/zones`}>Linked zones</MenuLink>
                        </>
                      )}
                      <MenuLink to={`/statistics/campaigns/${row.id}`}>Statistics</MenuLink>
                    </RowMenu>
                  ),
                },
              ]}
            />
          </Card>
        </>
        );
      }}
    </Loaded>
  );
}

function AdvertiserFilter({ value, onChange }: { value: number; onChange: (id: number) => void }) {
  const { data = [] } = useApi<AdvertiserItem[]>("/advertisers");
  return (
    <Filter label="Advertiser">
      <Combobox
        label="Advertiser"
        className="w-60"
        value={value}
        onChange={onChange}
        choices={[
          { value: 0, label: "All advertisers" },
          ...data.map(({ id, name }) => ({ value: id, label: name })),
        ]}
      />
    </Filter>
  );
}

export function Campaigns() {
  const { account } = useSession();
  const [params, setParams] = useSearchParams();
  const isManager = account.kind === "manager";
  const advertiser = Number(params.get("advertiser")) || undefined;
  return (
    <>
      <PageHead
        title="Campaigns"
        kind="campaign"
        actions={isManager && <AddLink kind="campaign" to={withQuery("/campaigns/new", { advertiser })} />}
      />
      <CampaignList
        advertiser={advertiser}
        advertisers={
          isManager && (
            <AdvertiserFilter
              value={advertiser ?? 0}
              onChange={(id) => setParams(id ? { advertiser: String(id) } : {}, { replace: true })}
            />
          )
        }
      />
    </>
  );
}

export function AdvertiserCampaigns() {
  const id = Number(useParams().id);
  const tabs = useAdvertiserTabs();
  const query = useObject<AdvertiserView>("advertiser", id, `/advertisers/${id}`);
  return (
    <Loaded isPage query={query}>
      {({ name }) => (
        <>
          <PageHead
            title={name}
            kind="advertiser"
            id={id}
            tabs={tabs(id)}
            actions={<AddLink kind="campaign" to={`/campaigns/new?advertiser=${id}`} />}
          />
          <CampaignList advertiser={id} />
        </>
      )}
    </Loaded>
  );
}

type Kind = "override" | "contract" | "remnant" | "ecpm";
type Values = Omit<CampaignForm, "daily_target"> & {
  kind: Kind;
  level: string;
  daily_action: CountedAction;
  daily_count: number | null;
};

const KINDS: Record<Kind, string> = {
  contract: "Contract",
  override: "Override",
  remnant: "Remnant",
  ecpm: "Remnant, ordered by eCPM",
};

const PRIORITIES: Record<Exclude<Kind, "contract">, number> = { override: -1, remnant: 0, ecpm: -2 };

const COUNTED: Record<CountedAction, string> = {
  impressions: "Impressions",
  clicks: "Clicks",
  conversions: "Conversions",
};

export function toValues({ daily_target, ...form }: CampaignForm): Values {
  const kinds = { [-2]: "ecpm", [-1]: "override", 0: "remnant" } as Record<number, Kind>;
  return {
    ...form,
    kind: kinds[form.priority] ?? "contract",
    level: String(form.priority > 0 ? form.priority : 5),
    daily_action: daily_target?.action ?? "impressions",
    daily_count: daily_target?.count ?? null,
  };
}

const PAID: Record<RevenueType, CountedAction[]> = {
  cpm: ["impressions"],
  cpc: ["impressions", "clicks"],
  cpa: ["impressions", "clicks", "conversions"],
  tenancy: [],
};

/** What can be booked. The server drops everything else. */
const bookable = ({ kind, ends_on, revenue_type }: Values) =>
  kind !== "contract" && ends_on ? [] : PAID[revenue_type];

/** Amounts that cannot be read are left to the server, which says so. */
function toAmount(text: string | null): string | null {
  const typed = text?.trim();
  return typed ? String(parseNumber(typed, 4) ?? typed) : null;
}

/** Leaves out what does not belong to the type of campaign, as it would change how it is delivered. */
export function toForm({ kind, level, daily_action, daily_count, ...form }: Values): CampaignForm {
  const isContract = kind === "contract";
  return {
    ...form,
    priority: isContract ? Number(level) : PRIORITIES[kind],
    weight: isContract ? 0 : form.weight,
    daily_target:
      isContract && daily_count ? { action: daily_action, count: daily_count } : null,
    revenue: toAmount(form.revenue),
  };
}

function CampaignFields({ values, view }: { values: Values; view?: CampaignView }) {
  const { features } = useSession();
  const isContract = values.kind === "contract";
  const actions = bookable(values).filter((name) => features.conversions || name !== "conversions");
  // With an end and a total, the server works out what is needed per day.
  const hasDailyTarget = !values.ends_on || bookable(values).every((name) => values[`target_${name}`] === null);
  const booked = (name: CountedAction) => {
    const delivered = view?.[`delivered_${name}`];
    const target = values[`target_${name}`];
    const left = target !== null && delivered !== undefined && Math.max(0, target - delivered);
    return (
      <NumberRow
        key={name}
        name={`target_${name}`}
        label={`Booked ${name}`}
        optional
        placeholder="Unlimited"
        suffix={left !== false && `Remaining: ${formatNumber(left)}`}
      />
    );
  };
  return (
    <>
      <Card title="Basic information">
        <TextRow name="name" label="Name" required />
        <RadioRow name="kind" label="Campaign type" options={options(KINDS)} />
      </Card>
      <Card title="Date">
        <DateRow name="starts_on" label="Start date" />
        <DateRow name="ends_on" label="End date" />
      </Card>
      <Card title="Pricing">
        <SelectRow name="revenue_type" label="Pricing model" options={options(REVENUE_TYPES)} />
        <TextRow name="revenue" label="Rate / price" className="w-32 text-end" />
        {view && (
          <Row label="eCPM">
            <p className="tabular-nums md:py-3">{formatMoney(view.ecpm)}</p>
          </Row>
        )}
        {actions.map(booked)}
      </Card>
      <Card title="Priority in relation to other campaigns">
        {isContract ? (
          <>
            <SelectRow
              name="level"
              label="Priority level"
              options={Array.from({ length: 10 }, (_, index) => String(10 - index)).map((level) => [
                level,
                level === "10" ? "10 (highest)" : level === "1" ? "1 (lowest)" : level,
              ])}
            />
            {hasDailyTarget && (
              <Row label="Target per day">
                <div className="flex flex-wrap items-center gap-2">
                  <NumberField name="daily_count" label="Target per day" min={0} />
                  <DailyAction hasConversions={features.conversions} />
                </div>
              </Row>
            )}
          </>
        ) : (
          <NumberRow name="weight" label="Campaign weight" min={0} />
        )}
      </Card>
      <Card title="Delivery capping per viewer">
        <CapFields>
          <CheckRow
            name="show_capped_without_cookie"
            label="Show capped ads to viewers without cookies"
          />
        </CapFields>
      </Card>
      <Card title="Miscellaneous">
        <CheckRow
          name="anonymous"
          label="Hide the advertiser and the websites of this campaign from each other"
        />
        <CheckRow name="companion" label="Companion positioning" />
        <AreaRow name="comments" label="Comments" />
      </Card>
    </>
  );
}

function DailyAction({ hasConversions }: { hasConversions: boolean }) {
  const { register } = useFormContext<Values>();
  return (
    <Select {...register("daily_action")} aria-label="Counted">
      {options(COUNTED)
        .filter(([action]) => hasConversions || action !== "conversions")
        .map(([action, text]) => (
          <option key={action} value={action}>
            {text}
          </option>
        ))}
    </Select>
  );
}

export function NewCampaign() {
  const { preferences } = useSession();
  const navigate = useNavigate();
  const [params] = useSearchParams();
  const query = useApi<AdvertiserItem[]>("/advertisers");
  const [chosen, setChosen] = useState<number | null>(Number(params.get("advertiser")) || null);
  const values = toValues({
    name: "",
    priority: 0,
    weight: preferences.default_campaign_weight,
    target_impressions: null,
    target_clicks: null,
    target_conversions: null,
    daily_target: null,
    revenue: null,
    revenue_type: "cpm",
    starts_on: null,
    ends_on: null,
    show_capped_without_cookie: false,
    companion: false,
    anonymous: false,
    comments: "",
    total_cap: 0,
    session_cap: 0,
    block_seconds: 0,
  });
  return (
    <Loaded isPage query={query}>
      {(advertisers) => (
        <>
          <PageHead title="Add campaign" kind="campaign" />
          {advertisers.length === 0 ? (
            <Notice kind="info">
              <Link to="/advertisers/new" className="font-semibold underline">
                Add an advertiser
              </Link>{" "}
              first.
            </Notice>
          ) : (
            <>
              <Card title="Advertiser">
                <Row label="Advertiser" required>
                  <Combobox
                    label="Advertiser"
                    choices={advertisers.map(({ id, name }) => ({ value: id, label: name }))}
                    value={parentOf(advertisers, chosen)}
                    onChange={setChosen}
                  />
                </Row>
              </Card>
              <ApiForm
                values={values}
                submit="Add campaign"
                save={(values) => {
                  const chosenOne = parentOf(advertisers, chosen);
                  const advertiser_id = requireParent(chosenOne, "Please choose an advertiser");
                  const form = { advertiser_id, ...toForm(values) };
                  return api.post<Created>("/campaigns", form);
                }}
                onSaved={({ id }) => void navigate(`/banners/new?campaign=${id}`)}
              >
                {(form) => <CampaignFields values={form.watch()} />}
              </ApiForm>
            </>
          )}
        </>
      )}
    </Loaded>
  );
}

export function useCampaignTabs() {
  const { account, features } = useSession();
  const isManager = account.kind === "manager";
  return (id: number) => [
    isManager && { title: "Properties", to: `/campaigns/${id}` },
    { title: "Banners", to: `/campaigns/${id}/banners` },
    isManager && { title: "Linked zones", to: `/campaigns/${id}/zones` },
    isManager && features.conversions && { title: "Linked trackers", to: `/campaigns/${id}/trackers` },
  ];
}

/** The head all pages about a campaign share. */
export function CampaignHead({ campaign, add }: { campaign: CampaignView; add?: ReactNode }) {
  const { account } = useSession();
  const can = useCan();
  const navigate = useNavigate();
  const tabs = useCampaignTabs();
  const isManager = account.kind === "manager";
  const { id, advertiser_id, advertiser, status } = campaign;
  const { data: siblings = [] } = useApi<CampaignView[]>(withQuery("/campaigns", { advertiser_id }));
  const [isMoving, setMoving] = useState(false);
  const remove = useRemove("campaign", () => void navigate(`/advertisers/${advertiser_id}/campaigns`));
  const change = useChange((active: boolean) =>
    api.put("/campaigns/status", { ids: [id], active } satisfies StatusChange),
  );
  const copy = useChange(() => api.post<Created>(`/campaigns/${id}/copies`), {
    done: "Duplicated",
    onSuccess: ({ id }) => void navigate(`/campaigns/${id}`),
  });
  return (
    <>
      <PageHead
        title={campaign.name}
        kind="campaign"
        id={id}
        tabs={tabs(id)}
        crumbs={[
          ...(isManager
            ? [{ kind: "advertiser" as const, name: advertiser, to: `/advertisers/${advertiser_id}/campaigns` }]
            : []),
          {
            kind: "campaign",
            name: campaign.name,
            siblings: siblings.map(({ id, name }) => ({
              name,
              to: isManager ? `/campaigns/${id}` : `/campaigns/${id}/banners`,
            })),
          },
        ]}
        actions={
          <>
            <CampaignState status={status} />
            {isManager && (
              <>
                <Button asChild>
                  <Link to={`/statistics/campaigns/${id}`}>Statistics</Link>
                </Button>
                {/* Paused campaigns stay paused until somebody activates them. */}
                {status === "paused" ? (
                  <Button onClick={() => change.mutate(true)}>
                    <Play />
                    Activate
                  </Button>
                ) : (
                  <Button onClick={() => change.mutate(false)}>
                    <Pause />
                    Pause
                  </Button>
                )}
                <Menu trigger={<Button>Actions</Button>}>
                  <MenuItem asChild>
                    <Link to={`/banners/new?campaign=${id}`}>
                      <Plus />
                      Add banner
                    </Link>
                  </MenuItem>
                  <MenuItem onSelect={() => copy.mutate(undefined)}>
                    <Copy />
                    Duplicate
                  </MenuItem>
                  <MenuItem onSelect={() => setMoving(true)}>
                    <MoveRight />
                    Move to another advertiser
                  </MenuItem>
                  {can("manager_delete") && (
                    <>
                      <MenuLine />
                      <MenuItem danger onSelect={() => void remove([id], campaign.name)}>
                        <Trash2 />
                        Delete
                      </MenuItem>
                    </>
                  )}
                </Menu>
                {add}
              </>
            )}
          </>
        }
      />
      {isManager && campaign.inactive_reasons.length > 0 && (
        <Notice kind="warning">
          {campaign.inactive_reasons.map((reason) => (
            <p key={reason}>{INACTIVE_REASONS[reason]}.</p>
          ))}
        </Notice>
      )}
      <MoveToAdvertiser
        path={`/campaigns/${id}/advertiser`}
        current={advertiser_id}
        open={isMoving}
        onClose={() => setMoving(false)}
      />
    </>
  );
}

export function useCampaign() {
  const id = Number(useParams().id);
  return useObject<CampaignView>("campaign", id, `/campaigns/${id}`);
}

export function Campaign() {
  const { account } = useSession();
  const query = useCampaign();
  return (
    <Loaded isPage query={query}>
      {(campaign) => account.kind !== "manager" ? (
        <Navigate to={`/campaigns/${campaign.id}/banners`} replace />
      ) : (
        <>
          <CampaignHead campaign={campaign} />
          <ApiForm
            key={campaign.id}
            values={toValues(formOf(campaign))}
            save={(values) => api.put(`/campaigns/${campaign.id}`, toForm(values))}
          >
            {(form) => <CampaignFields values={form.watch()} view={campaign} />}
          </ApiForm>
        </>
      )}
    </Loaded>
  );
}

function formOf(view: CampaignView): CampaignForm {
  const {
    id: _id,
    advertiser_id: _advertiser,
    advertiser: _name,
    status: _status,
    ecpm: _ecpm,
    delivered_impressions: _impressions,
    delivered_clicks: _clicks,
    delivered_conversions: _conversions,
    banners: _banners,
    inactive_reasons: _reasons,
    ...form
  } = view;
  return form;
}

export function CampaignZones() {
  const query = useCampaign();
  return (
    <Loaded isPage query={query}>
      {(campaign) => (
        <>
          <CampaignHead campaign={campaign} />
          <ZoneLinks key={campaign.id} path={`/campaigns/${campaign.id}/zones`} />
        </>
      )}
    </Loaded>
  );
}

export function CampaignTrackersPage() {
  const query = useCampaign();
  const path = query.data ? `/campaigns/${query.data.id}/trackers` : null;
  const trackers = useApi<CampaignTrackers>(path);
  return (
    <Loaded isPage query={query}>
      {(campaign) => (
        <>
          <CampaignHead campaign={campaign} />
          <Loaded query={trackers}>
            {({ trackers, ...windows }) => (
              <ApiForm
                key={campaign.id}
                values={{ ...windows, links: trackers.filter(({ linked }) => linked).map(({ id, status }) => ({ id, status })) }}
                save={(form) => api.put(`/campaigns/${campaign.id}/trackers`, form)}
              >
                <Card title="Conversion windows">
                  <DurationRow name="view_window" label="Count views as a conversion within" />
                  <DurationRow name="click_window" label="Count clicks as a conversion within" />
                </Card>
                <Card title="Linked trackers">
                  <TrackerLinks all={trackers} kind="tracker" empty="No trackers" />
                </Card>
              </ApiForm>
            )}
          </Loaded>
        </>
      )}
    </Loaded>
  );
}
