import { Copy, Eye, MoveRight, Trash2 } from "lucide-react";
import { Fragment, type ReactNode, useState } from "react";
import { useFormContext } from "react-hook-form";
import { Link, useNavigate, useParams, useSearchParams } from "react-router";
import { toast } from "sonner";

import type { AdvancedZoneForm } from "@/api/types/AdvancedZoneForm";
import type { ChainChoice } from "@/api/types/ChainChoice";
import type { Created } from "@/api/types/Created";
import type { NewZone as NewForm } from "@/api/types/NewZone";
import type { ProbableBanner } from "@/api/types/ProbableBanner";
import type { WebsiteItem } from "@/api/types/WebsiteItem";
import type { WebsiteView } from "@/api/types/WebsiteView";
import type { ZoneBanner } from "@/api/types/ZoneBanner";
import type { ZoneCampaign } from "@/api/types/ZoneCampaign";
import type { ZoneForm } from "@/api/types/ZoneForm";
import type { ZoneItem } from "@/api/types/ZoneItem";
import type { ZoneUsage } from "@/api/types/ZoneUsage";
import type { ZoneView } from "@/api/types/ZoneView";
import { DataTable, TableFrame, TableHead } from "@/components/data-table";
import {
  ApiForm,
  AreaRow,
  CapFields,
  CheckRow,
  NumberField,
  RadioRow,
  Row,
  SelectRow,
  TextRow,
} from "@/components/form";
import {
  AddLink,
  countColumn,
  DeleteButton,
  HideInactive,
  NameCell,
  SearchFilter,
  Toolbar,
  unlessGone,
  useListFilter,
  useRemove,
} from "@/components/list";
import { Loaded, PageHead } from "@/components/page";
import { PreviewDialog } from "@/components/preview";
import { TagBuilder } from "@/components/tag-builder";
import { Button } from "@/components/ui/button";
import { Card, Empty, Notice } from "@/components/ui/card";
import { Combobox } from "@/components/ui/combobox";
import { Filter, Select } from "@/components/ui/controls";
import { Dialog, DialogButtons, Menu, MenuItem, MenuLine, MenuLink, RowMenu } from "@/components/ui/overlay";
import { api, ApiError, useApi, useChange, useCrash, withQuery } from "@/lib/api";
import { isVideo } from "@/lib/banner-form";
import { formatDateTime, formatPercent, formatSize } from "@/lib/format";
import { BANNER_KINDS, options, ZONE_KINDS } from "@/lib/labels";
import { useObject } from "@/lib/object";
import { parentOf, requireParent } from "@/lib/parent";
import { useRemembered } from "@/lib/remember";
import { useCan, useSession } from "@/lib/session";
import { tagKinds } from "@/lib/tag-options";
import { useWebsiteTabs } from "@/pages/accounts";
import { BannerState } from "@/pages/banners";
import { CampaignState } from "@/pages/campaigns";

const hasSize = (kind: ZoneForm["kind"]) => !["text", "video_inline", "video_overlay"].includes(kind);

/** Says how many campaigns still need the zones before deleting them. */
function useRemoveZones(onRemoved?: () => void) {
  const remove = useRemove("zone", onRemoved);
  const crash = useCrash();
  return async (ids: number[], name?: string) => {
    let campaigns = 0;
    try {
      const load = (id: number) => api.get<ZoneUsage>(`/zones/${id}/usage`).catch(unlessGone);
      for (const usage of await Promise.all(ids.map(load))) campaigns += usage?.campaigns ?? 0;
    } catch (error) {
      if (!(error instanceof ApiError)) return crash(error);
      toast.error(error.message);
      return;
    }
    const warning = campaigns > 0 && (
      <p className="mt-2 font-semibold text-destructive">
        Campaigns that have not ended and are linked: {campaigns}
      </p>
    );
    await remove(
      ids,
      <>
        {name}
        {warning}
      </>,
    );
  };
}

function ZoneList({ website }: { website?: number }) {
  const { account, preferences } = useSession();
  const can = useCan();
  const isManager = account.kind === "manager";
  const query = useApi<ZoneItem[]>(withQuery("/zones", { website_id: website }));
  const [selected, setSelected] = useState<number[]>([]);
  const filter = useListFilter<ZoneItem>("zone");
  const remove = useRemoveZones(() => setSelected([]));
  return (
    <Loaded query={query}>
      {(zones) => (
        <>
          {filter.toolbar(zones)}
          <Card>
            <DataTable
              label="Zones"
              kind="zone"
              rows={filter.apply(zones)}
              id={(row) => row.id}
              name={(row) => row.name}
              selection={
                can("zone_delete")
                  ? {
                      ids: selected,
                      onChange: setSelected,
                      actions: (ids) => <DeleteButton onClick={() => void remove(ids)} />,
                    }
                  : undefined
              }
              initialSort={{ key: "name", descending: false }}
              empty={zones.length > 0 ? "No matching zones" : "No zones"}
              columns={[
                {
                  key: "name",
                  title: "Zone",
                  width: 15.5,
                  grow: true,
                  sort: (row) => row.name,
                  cell: (row) => (
                    <NameCell
                      id={row.id}
                      name={row.name}
                      to={`/zones/${row.id}`}
                      notes={[
                        website === undefined && isManager && row.website,
                        row.description,
                      ]}
                    />
                  ),
                },
                {
                  key: "kind",
                  title: "Type",
                  width: 14,
                  sort: (row) => ZONE_KINDS[row.kind],
                  cell: (row) => <div className="truncate">{ZONE_KINDS[row.kind]}</div>,
                },
                {
                  key: "size",
                  title: "Size",
                  width: 7.5,
                  sort: (row) => (row.width ?? 0) * 100_000 + (row.height ?? 0),
                  cell: (row) => (hasSize(row.kind) ? formatSize(row.width, row.height) : "-"),
                },
                countColumn<ZoneItem>({
                  title: "Banners",
                  width: 6.75,
                  of: (row) => row.banners,
                  units: ["banner", "banners"],
                  to: (row) => can("zone_link") && `/zones/${row.id}/links`,
                }),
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
                      {can("zone_link") && (
                        <>
                          <MenuLink to={`/zones/${row.id}/links`}>Linked banners</MenuLink>
                          <MenuLink to={`/zones/${row.id}/probability`}>Probability</MenuLink>
                        </>
                      )}
                      {can("zone_invocation") && (
                        <MenuLink to={`/zones/${row.id}/tags`}>Invocation code</MenuLink>
                      )}
                      <MenuLink to={`/statistics/zones/${row.id}`}>Statistics</MenuLink>
                    </RowMenu>
                  ),
                },
              ]}
            />
          </Card>
        </>
      )}
    </Loaded>
  );
}

export function Zones() {
  const can = useCan();
  return (
    <>
      <PageHead title="Zones" actions={can("zone_add") && <AddLink kind="zone" to="/zones/new" />} />
      <ZoneList />
    </>
  );
}

export function WebsiteZones() {
  const id = Number(useParams().id);
  const can = useCan();
  const tabs = useWebsiteTabs();
  const query = useObject<WebsiteView>("website", id, `/websites/${id}`);
  return (
    <Loaded isPage query={query}>
      {({ name }) => (
        <>
          <PageHead
            title={name}
            kind="website"
            id={id}
            tabs={tabs(id)}
            actions={can("zone_add") && <AddLink kind="zone" to={`/zones/new?website=${id}`} />}
          />
          <ZoneList website={id} />
        </>
      )}
    </Loaded>
  );
}

/** Sizes of the Interactive Advertising Bureau. */
const SIZES: [string, string][] = [
  ["468x60", "Full banner"],
  ["120x600", "Skyscraper"],
  ["728x90", "Leaderboard"],
  ["120x90", "Button 1"],
  ["120x60", "Button 2"],
  ["234x60", "Half banner"],
  ["88x31", "Micro bar"],
  ["125x125", "Square button"],
  ["120x240", "Vertical banner"],
  ["180x150", "Rectangle"],
  ["300x250", "Medium rectangle"],
  ["336x280", "Large rectangle"],
  ["240x400", "Vertical rectangle"],
  ["250x250", "Square pop-up"],
  ["160x600", "Wide skyscraper"],
  ["720x300", "Pop-under"],
  ["300x100", "3:1 rectangle"],
];

function SizeFields() {
  const { watch, setValue } = useFormContext<ZoneForm>();
  const [width, height] = [watch("width"), watch("height")];
  const size = `${width}x${height}`;
  const known = SIZES.some(([value]) => value === size);
  return (
    <Row label="Size">
      <div className="flex flex-wrap items-center gap-2">
        <Select
          aria-label="Standard size"
          value={known ? size : ""}
          onChange={(event) => {
            const [width, height] = event.target.value.split("x").map(Number);
            setValue("width", width || null, { shouldDirty: true });
            setValue("height", height || null, { shouldDirty: true });
          }}
        >
          <option value="">Custom</option>
          {SIZES.map(([value, name]) => (
            <option key={value} value={value}>
              {name} ({value.replace("x", " x ")})
            </option>
          ))}
        </Select>
        <NumberField name="width" label="Width" min={1} className="w-24" placeholder="Any" />
        <span aria-hidden>x</span>
        <NumberField name="height" label="Height" min={1} className="w-24" placeholder="Any" />
      </div>
    </Row>
  );
}

function ZoneFields() {
  const { watch } = useFormContext<ZoneForm>();
  return (
    <Card title="Basic information">
      <TextRow name="name" label="Name" required />
      <TextRow name="description" label="Description" />
      <RadioRow name="kind" label="Zone type" options={options(ZONE_KINDS)} />
      {hasSize(watch("kind")) && <SizeFields />}
      <AreaRow name="comments" label="Comments" />
    </Card>
  );
}

const NEW: ZoneForm = {
  name: "",
  description: "",
  kind: "banner",
  width: 468,
  height: 60,
  comments: "",
};

export function NewZone() {
  const { account } = useSession();
  const can = useCan();
  const navigate = useNavigate();
  const [params] = useSearchParams();
  const isManager = account.kind === "manager";
  const websites = useApi<WebsiteItem[]>(isManager ? "/websites" : null);
  const [chosen, setChosen] = useState<number | null>(Number(params.get("website")) || null);
  const form = (website: number | null) => (
    <ApiForm
      values={NEW}
      submit="Add zone"
      save={(form) => {
        const website_id = requireParent(website, "Please choose a website");
        const sent: NewForm = { website_id, ...form };
        return api.post<Created>("/zones", sent);
      }}
      onSaved={({ id }) => void navigate(can("zone_link") ? `/zones/${id}/links` : `/zones/${id}`)}
    >
      <ZoneFields />
    </ApiForm>
  );
  return (
    <>
      <PageHead title="Add zone" kind="zone" />
      {!isManager ? (
        form(account.entity_id)
      ) : (
        <Loaded query={websites}>
          {(websites) =>
            websites.length === 0 ? (
              <Notice kind="info">
                <Link to="/websites/new" className="font-semibold underline">
                  Add a website
                </Link>{" "}
                first.
              </Notice>
            ) : (
              <>
                <Card title="Website">
                  <Row label="Website" required>
                    <Combobox
                      label="Website"
                      choices={websites.map(({ id, name }) => ({ value: id, label: name }))}
                      value={parentOf(websites, chosen)}
                      onChange={setChosen}
                    />
                  </Row>
                </Card>
                {form(parentOf(websites, chosen))}
              </>
            )
          }
        </Loaded>
      )}
    </>
  );
}

type MoveProps = { zone: ZoneView; open: boolean; onClose: () => void };

function MoveZone({ zone, open, onClose }: MoveProps) {
  const { data = [] } = useApi<WebsiteItem[]>(open ? "/websites" : null);
  const [target, setTarget] = useState<number | null>(null);
  const move = useChange((website_id: number) => api.put(`/zones/${zone.id}/website`, { website_id }), {
    done: "Moved",
    onSuccess: onClose,
  });
  return (
    <Dialog title="Move to another website" open={open} onOpenChange={onClose}>
      <Combobox
        label="Website"
        choices={data
          .filter(({ id }) => id !== zone.website_id)
          .map(({ id, name }) => ({ value: id, label: name }))}
        value={target}
        onChange={setTarget}
      />
      <DialogButtons>
        <Button onClick={onClose}>Cancel</Button>
        <Button
          variant="primary"
          disabled={target === null}
          busy={move.isPending}
          onClick={() => target !== null && move.mutate(target)}
        >
          Move
        </Button>
      </DialogButtons>
    </Dialog>
  );
}

function ZoneHead({ zone }: { zone: ZoneView }) {
  const { account } = useSession();
  const can = useCan();
  const navigate = useNavigate();
  const isManager = account.kind === "manager";
  const { id, website_id, website, form } = zone;
  const { data: siblings = [] } = useApi<ZoneItem[]>(withQuery("/zones", { website_id }));
  const [isMoving, setMoving] = useState(false);
  const remove = useRemoveZones(() =>
    navigate(isManager ? `/websites/${website_id}/zones` : "/zones"),
  );
  const copy = useChange(() => api.post<Created>(`/zones/${id}/copies`), {
    done: "Duplicated",
    onSuccess: ({ id }) => void navigate(`/zones/${id}`),
  });
  return (
    <>
      <PageHead
        title={form.name}
        kind="zone"
        id={id}
        tabs={[
          { title: "Properties", to: `/zones/${id}` },
          { title: "Advanced", to: `/zones/${id}/advanced` },
          can("zone_link") && { title: "Linked banners", to: `/zones/${id}/links` },
          { title: "Probability", to: `/zones/${id}/probability` },
          can("zone_invocation") && { title: "Invocation code", to: `/zones/${id}/tags` },
        ]}
        crumbs={[
          ...(isManager
            ? [{ kind: "website" as const, name: website, to: `/websites/${website_id}/zones` }]
            : []),
          {
            kind: "zone",
            name: form.name,
            siblings: siblings.map(({ id, name }) => ({ name, to: `/zones/${id}` })),
          },
        ]}
        actions={
          <>
            <Button asChild>
              <Link to={`/statistics/zones/${id}`}>Statistics</Link>
            </Button>
            {(can("zone_add") || can("zone_delete") || isManager) && (
              <Menu trigger={<Button>Actions</Button>}>
                {can("zone_add") && (
                  <MenuItem onSelect={() => copy.mutate(undefined)}>
                    <Copy />
                    Duplicate
                  </MenuItem>
                )}
                {isManager && (
                  <MenuItem onSelect={() => setMoving(true)}>
                    <MoveRight />
                    Move to another website
                  </MenuItem>
                )}
                {can("zone_delete") && (
                  <>
                    <MenuLine />
                    <MenuItem danger onSelect={() => void remove([id], form.name)}>
                      <Trash2 />
                      Delete
                    </MenuItem>
                  </>
                )}
              </Menu>
            )}
          </>
        }
      />
      <MoveZone zone={zone} open={isMoving} onClose={() => setMoving(false)} />
    </>
  );
}

function useZone() {
  const id = Number(useParams().id);
  return useObject<ZoneView>("zone", id, `/zones/${id}`);
}

export function Zone() {
  const can = useCan();
  const query = useZone();
  return (
    <Loaded isPage query={query}>
      {(zone) => (
        <>
          <ZoneHead zone={zone} />
          <ApiForm
            key={zone.id}
            values={zone.form}
            disabled={!can("zone_edit")}
            save={(form) => api.put(`/zones/${zone.id}`, form)}
          >
            <ZoneFields />
          </ApiForm>
        </>
      )}
    </Loaded>
  );
}

type AdvancedValues = Omit<AdvancedZoneForm, "chain_zone_id"> & { chain_zone_id: string };

export function ZoneAdvanced() {
  const can = useCan();
  const query = useZone();
  const chains = useApi<ChainChoice[]>(query.data ? `/zones/${query.data.id}/chains` : null);
  return (
    <Loaded isPage query={query}>
      {(zone) => {
        const { kind } = zone.form;
        const canAppend = kind === "banner" || kind === "text";
        const values: AdvancedValues = {
          ...zone.advanced,
          chain_zone_id: String(zone.advanced.chain_zone_id ?? ""),
        };
        return (
          <>
            <ZoneHead zone={zone} />
            <Loaded query={chains}>
              {(chains) => (
                <ApiForm
                  key={zone.id}
                  values={values}
                  disabled={!can("zone_edit")}
                  save={(form) => {
                    const chain_zone_id = Number(form.chain_zone_id) || null;
                    return api.put(`/zones/${zone.id}/advanced`, { ...form, chain_zone_id });
                  }}
                >
                  {kind !== "email" && (
                    <Card title="Chain settings">
                      <SelectRow
                        name="chain_zone_id"
                        label="Without a banner, use the zone"
                        options={[
                          ["", "None"],
                          ...chains.map(({ id, name, website }): [string, string] => [
                            String(id),
                            `${website} - ${name}`,
                          ]),
                        ]}
                      />
                    </Card>
                  )}
                  <Card title="Delivery capping per viewer">
                    <CapFields>
                      <CheckRow
                        name="show_capped_without_cookie"
                        label="Show capped ads to viewers without cookies"
                      />
                    </CapFields>
                  </Card>
                  {canAppend && (
                    <Card title="Code around the banners">
                      <AreaRow name="prepend" label="Always prepend this code" code rows={6} />
                      <AreaRow name="append" label="Always append this code" code rows={6} />
                      <CheckRow name="append_always" label="Append even without a banner" />
                    </Card>
                  )}
                </ApiForm>
              )}
            </Loaded>
          </>
        );
      }}
    </Loaded>
  );
}

const LINK_COLUMNS = [
  { key: "name", title: "Campaign / banner", width: 18, grow: true },
  { key: "size", title: "Size", width: 8 },
  { key: "status", title: "Status", width: 7.5 },
  { key: "link", title: "Link", width: 15, end: true },
];

const SHOWN = { all: "All banners", linked: "Linked banners", available: "Available banners" };

/** What is linked, and everything else that would fit. Changes happen at once. */
function Links({ zone }: { zone: number }) {
  const { account, preferences } = useSession();
  const isManager = account.kind === "manager";
  const [isHiding, setHiding] = useRemembered("hide links", preferences.hide_inactive);
  const [previewed, setPreviewed] = useState<ZoneBanner>();
  const linked = useApi<ZoneCampaign[]>(`/zones/${zone}/links`);
  const fitting = useApi<ZoneCampaign[]>(`/zones/${zone}/candidates`);
  const [shown, setShown] = useState<keyof typeof SHOWN>("linked");
  const [search, setSearch] = useState("");
  const change = useChange(({ path, link }: { path: string; link: boolean }) => {
    const address = `/zones/${zone}/${path}`;
    return link ? api.put(address) : api.delete(address);
  });
  const text = search.trim().toLowerCase();
  const button = (isLinked: boolean, path: string, what: string, name: string) => (
    <Button
      size="sm"
      aria-label={`${isLinked ? "Unlink" : "Link"} ${what} ${name}`}
      disabled={change.isPending}
      onClick={() => change.mutate({ path, link: !isLinked })}
    >
      {isLinked ? "Unlink" : "Link"} {what}
    </Button>
  );
  return (
    <Loaded query={linked}>
      {(linked) => (
        <Loaded query={fitting}>
          {(fitting) => {
            const ids = new Set(fitting.map(({ id }) => id));
            const isRunning = ({ status }: ZoneBanner | ZoneCampaign) => status === "running";
            const all = [...fitting, ...linked.filter(({ id }) => !ids.has(id))];
            const active = isHiding
              ? all.filter(isRunning).map((campaign) => ({ ...campaign, banners: campaign.banners.filter(isRunning) }))
              : all;
            const campaigns = active
              .toSorted((a, b) => a.name.localeCompare(b.name, "en"))
              .map((campaign) => {
                const isFound = `${campaign.name} ${campaign.advertiser}`.toLowerCase().includes(text);
                const banners = campaign.banners.filter(
                  (banner) =>
                    (isFound || banner.name.toLowerCase().includes(text)) &&
                    (shown === "all" || banner.linked === (shown === "linked")),
                );
                const isShown = isFound && campaign.linked && shown !== "available";
                return { ...campaign, banners, isShown: isShown || banners.length > 0 };
              })
              .filter(({ isShown }) => isShown);
            return (
              <>
              <Toolbar>
                <Filter label="Banners">
                  <Select
                    className="min-w-40"
                    value={shown}
                    onChange={(event) => setShown(event.target.value as keyof typeof SHOWN)}
                  >
                    {options(SHOWN).map(([value, text]) => (
                      <option key={value} value={value}>
                        {text}
                      </option>
                    ))}
                  </Select>
                </Filter>
                <SearchFilter value={search} onChange={setSearch} />
                <div className="ms-auto">
                  <HideInactive
                    checked={isHiding}
                    onChange={setHiding}
                    hidden={all.length - all.filter(isRunning).length}
                  />
                </div>
              </Toolbar>
              <Card>
                {campaigns.length === 0 ? (
                  <Empty>
                    {shown === "linked" && !text ? "No linked banners" : "No matching banners"}
                    {shown === "linked" && !text && (
                      <Button onClick={() => setShown("available")}>Available banners</Button>
                    )}
                  </Empty>
                ) : (
                  <TableFrame widths={LINK_COLUMNS} label="Banners">
                    <TableHead columns={LINK_COLUMNS} />
                    <tbody>
                      {campaigns.map((campaign) => (
                        <Fragment key={campaign.id}>
                          <tr className="border-b">
                            <td colSpan={2} className="h-14 pe-3">
                              <NameCell
                                id={campaign.id}
                                name={campaign.name}
                                to={isManager ? `/campaigns/${campaign.id}` : undefined}
                                notes={[campaign.advertiser]}
                              />
                            </td>
                            <td className="px-3">
                              <CampaignState status={campaign.status} />
                            </td>
                            <td className="text-end">
                              {button(
                                campaign.linked,
                                `campaigns/${campaign.id}`,
                                "campaign",
                                campaign.name,
                              )}
                            </td>
                          </tr>
                          {campaign.banners.map((banner) => (
                            <tr key={banner.id} className="border-b">
                              <td className="h-14 ps-7 pe-3">
                                <NameCell
                                  id={banner.id}
                                  name={banner.name}
                                  to={isManager ? `/banners/${banner.id}` : undefined}
                                  notes={[BANNER_KINDS[banner.kind]]}
                                />
                              </td>
                              <td className="px-3">
                                {banner.kind === "text" ? "-" : formatSize(banner.width, banner.height)}
                              </td>
                              <td className="px-3">
                                <BannerState status={banner.status} />
                              </td>
                              <td className="text-end">
                                <div className="flex items-center justify-end gap-1.5">
                                  {!isVideo(banner.kind) && (
                                    <Button
                                      size="icon"
                                      variant="ghost"
                                      aria-label={`Preview of ${banner.name}`}
                                      onClick={() => setPreviewed(banner)}
                                    >
                                      <Eye />
                                    </Button>
                                  )}
                                  {button(banner.linked, `banners/${banner.id}`, "banner", banner.name)}
                                </div>
                              </td>
                            </tr>
                          ))}
                        </Fragment>
                      ))}
                    </tbody>
                  </TableFrame>
                )}
                <PreviewDialog banner={previewed} onClose={() => setPreviewed(undefined)} />
              </Card>
              </>
            );
          }}
        </Loaded>
      )}
    </Loaded>
  );
}

export function ZoneLinksPage() {
  const query = useZone();
  return (
    <Loaded isPage query={query}>
      {(zone) => (
        <>
          <ZoneHead zone={zone} />
          <Links key={zone.id} zone={zone.id} />
        </>
      )}
    </Loaded>
  );
}

/** The levels in the order delivery asks them. */
export function levelsOf(banners: ProbableBanner[]): { title: string; banners: ProbableBanner[] }[] {
  const rank = (priority: number) => (priority === -1 ? 11 : priority === -2 ? 0.5 : priority);
  const title = (priority: number) => {
    if (priority === -1) return "Override";
    if (priority === -2) return "Remnant, ordered by eCPM";
    return priority === 0 ? "Remnant" : `Contract, priority ${priority}/10`;
  };
  return [...Map.groupBy(banners, ({ priority }) => priority)]
    .toSorted(([a], [b]) => rank(b) - rank(a))
    .map(([priority, banners]) => ({ title: title(priority), banners }));
}

export function ZoneProbability() {
  const { account, preferences } = useSession();
  const isManager = account.kind === "manager";
  const query = useZone();
  const banners = useApi<ProbableBanner[]>(query.data ? `/zones/${query.data.id}/probabilities` : null);
  const Limit = ({ to, children }: { to: string; children: ReactNode }) =>
    isManager ? (
      <Link to={to} className="text-primary hover:underline">
        {children}
      </Link>
    ) : (
      <span>{children}</span>
    );
  const markers = (banner: ProbableBanner): ReactNode => (
    <div className="flex gap-3">
      {banner.has_rules && <Limit to={`/banners/${banner.id}/rules`}>Rules</Limit>}
      {banner.banner_caps && <Limit to={`/banners/${banner.id}/rules`}>Caps</Limit>}
      {banner.campaign_caps && <Limit to={`/campaigns/${banner.campaign_id}`}>Campaign caps</Limit>}
    </div>
  );
  return (
    <Loaded isPage query={query}>
      {(zone) => (
        <>
          <ZoneHead zone={zone} />
          <Loaded query={banners}>
            {(banners) =>
              banners.length === 0 ? (
                <Card>
                  <Empty>No active banners are linked to this zone</Empty>
                </Card>
              ) : (
                levelsOf(banners).map(({ title, banners }) => (
                  <Card key={title} title={title}>
                    <DataTable
                      label={title}
                      rows={banners}
                      id={(row) => row.id}
                      initialSort={{ key: "probability", descending: true }}
                      empty="No banners"
                      columns={[
                        {
                          key: "name",
                          title: "Banner",
                          width: 17,
                          grow: true,
                          sort: (row) => row.name,
                          cell: (row) => (
                            <NameCell
                              id={row.id}
                              name={row.name}
                              to={isManager ? `/banners/${row.id}` : undefined}
                              notes={[row.campaign]}
                            />
                          ),
                        },
                        { key: "limits", title: "Limits", width: 9, cell: markers },
                        {
                          key: "weight",
                          title: "Weight",
                          width: 8,
                          end: true,
                          sort: (row) => row.campaign_weight * row.weight,
                          cell: (row) =>
                            row.priority > 0 ? row.weight : `${row.campaign_weight} x ${row.weight}`,
                        },
                        {
                          key: "probability",
                          title: "Probability",
                          width: 8,
                          end: true,
                          sort: (row) => row.probability ?? 1,
                          cell: (row) =>
                            row.probability === null
                              ? "-"
                              : formatPercent(row.probability, preferences.percentage_decimals),
                        },
                      ]}
                    />
                  </Card>
                ))
              )
            }
          </Loaded>
        </>
      )}
    </Loaded>
  );
}

export function ZoneTags() {
  const query = useZone();
  return (
    <Loaded isPage query={query}>
      {(zone) => (
        <>
          <ZoneHead zone={zone} />
          <TagBuilder key={zone.id} path={`/zones/${zone.id}/tags`} kinds={tagKinds(zone.form.kind)} />
        </>
      )}
    </Loaded>
  );
}
