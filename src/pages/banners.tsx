import { Copy, Eye, MoveRight, Pause, Play, Plus, Trash2 } from "lucide-react";
import { type ReactNode, useEffect, useState } from "react";
import { useFormContext } from "react-hook-form";
import { Link, useNavigate, useParams, useSearchParams } from "react-router";

import type { BannerForm } from "@/api/types/BannerForm";
import type { BannerItem } from "@/api/types/BannerItem";
import type { BannerKind } from "@/api/types/BannerKind";
import type { BannerRules } from "@/api/types/BannerRules";
import type { BannerStatus } from "@/api/types/BannerStatus";
import type { BannerView } from "@/api/types/BannerView";
import type { CampaignView } from "@/api/types/CampaignView";
import type { Created } from "@/api/types/Created";
import type { StatusChange } from "@/api/types/StatusChange";
import type { VideoSource } from "@/api/types/VideoSource";
import { DataTable } from "@/components/data-table";
import {
  ApiForm,
  AreaRow,
  CapFields,
  CheckRow,
  FileRow,
  LinesRow,
  NumberRow,
  RadioRow,
  Row,
  SelectRow,
  TextRow,
  useField,
} from "@/components/form";
import {
  AddLink,
  DeleteButton,
  NameCell,
  useListFilter,
  useRemove,
} from "@/components/list";
import { Loaded, PageHead } from "@/components/page";
import { Preview, PreviewDialog } from "@/components/preview";
import { RuleEditor } from "@/components/rule-editor";
import { Button } from "@/components/ui/button";
import { Badge, Card, Notice, Status } from "@/components/ui/card";
import { Combobox } from "@/components/ui/combobox";
import { Checkbox, Input, Select } from "@/components/ui/controls";
import { Dialog, DialogButtons, Menu, MenuItem, MenuLine, MenuLink, RowMenu } from "@/components/ui/overlay";
import { ZoneLinks } from "@/components/zone-links";
import { api, useApi, useChange, withQuery } from "@/lib/api";
import { type BannerValues, isVideo, toForm, toParts, toValues } from "@/lib/banner-form";
import { formatDateTime, formatSize } from "@/lib/format";
import { BANNER_KINDS, options } from "@/lib/labels";
import { useObject } from "@/lib/object";
import { parentOf, requireParent } from "@/lib/parent";
import { useCan, useSession } from "@/lib/session";
import { CampaignHead, useCampaign } from "@/pages/campaigns";

const STATUSES: Record<BannerStatus, string> = { running: "Active", paused: "Paused" };

export function BannerState({ status }: { status: BannerStatus }) {
  return <Status tone={status === "running" ? "success" : "warning"}>{STATUSES[status]}</Status>;
}

function BannerList({ campaign }: { campaign?: number }) {
  const { account, preferences } = useSession();
  const can = useCan();
  const isManager = account.kind === "manager";
  const query = useApi<BannerItem[]>(withQuery("/banners", { campaign_id: campaign }));
  const [selected, setSelected] = useState<number[]>([]);
  const filter = useListFilter<BannerItem>("banner", {
    names: STATUSES,
    active: ["running"],
    of: ({ status }) => status,
  });
  const [previewed, setPreviewed] = useState<BannerItem>();
  const remove = useRemove("banner", () => setSelected([]));
  const change = useChange((change: StatusChange) => api.put("/banners/status", change), {
    onSuccess: () => setSelected([]),
  });
  const canSelect = can("banner_activate") || can("banner_deactivate") || can("manager_delete");
  return (
    <Loaded query={query}>
      {(all) => (
        <>
          {filter.toolbar(all)}
          <Card>
            <DataTable
              label="Banners"
              kind="banner"
              rows={filter.apply(all)}
              id={(row) => row.id}
              name={(row) => row.name}
              selection={
                canSelect
                  ? {
                      ids: selected,
                      onChange: setSelected,
                      actions: (ids) => (
                        <>
                          {can("banner_activate") && (
                            <Button size="sm" onClick={() => change.mutate({ ids, active: true })}>
                              <Play />
                              Activate
                            </Button>
                          )}
                          {can("banner_deactivate") && (
                            <Button size="sm" onClick={() => change.mutate({ ids, active: false })}>
                              <Pause />
                              Pause
                            </Button>
                          )}
                          {can("manager_delete") && <DeleteButton onClick={() => void remove(ids)} />}
                        </>
                      ),
                    }
                  : undefined
              }
              initialSort={{ key: "name", descending: false }}
              empty={all.length > 0 ? "No matching banners" : "No banners"}
              columns={[
                {
                  key: "name",
                  title: "Banner",
                  width: 14,
                  grow: true,
                  sort: (row) => row.name,
                  cell: (row) => (
                    <NameCell
                      id={row.id}
                      name={row.name}
                      to={`/banners/${row.id}`}
                      notes={[campaign === undefined ? row.campaign : row.click_url]}
                    />
                  ),
                },
                {
                  key: "kind",
                  title: "Type",
                  width: 9,
                  sort: (row) => BANNER_KINDS[row.kind],
                  cell: (row) => BANNER_KINDS[row.kind],
                },
                {
                  key: "status",
                  title: "Status",
                  width: 6.5,
                  sort: (row) => row.status,
                  cell: (row) => <BannerState status={row.status} />,
                },
                {
                  key: "size",
                  title: "Size",
                  width: 7.5,
                  sort: (row) => row.width * 100_000 + row.height,
                  cell: (row) =>
                    row.kind === "text" || isVideo(row.kind) ? "-" : formatSize(row.width, row.height),
                },
                {
                  key: "weight",
                  title: "Weight",
                  width: 5.5,
                  end: true,
                  sort: (row) => row.weight,
                  cell: (row) => row.weight,
                },
                {
                  key: "limits",
                  title: "Limits",
                  isOptional: true,
                  width: 8.5,
                  cell: (row) => (
                    <div className="flex gap-1">
                      {row.has_rules && <Badge>Rules</Badge>}
                      {row.has_caps && <Badge>Caps</Badge>}
                    </div>
                  ),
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
                  width: 6.25,
                  end: true,
                  cell: (row) => (
                    <div className="flex justify-end">
                      {!isVideo(row.kind) && (
                        <Button
                          size="icon"
                          variant="ghost"
                          className="text-secondary-foreground"
                          aria-label={`Preview of ${row.name}`}
                          onClick={() => setPreviewed(row)}
                        >
                          <Eye />
                        </Button>
                      )}
                      <RowMenu name={row.name}>
                        {isManager && (
                          <>
                            <MenuLink to={`/banners/${row.id}/rules`}>Delivery rules</MenuLink>
                            <MenuLink to={`/banners/${row.id}/zones`}>Linked zones</MenuLink>
                          </>
                        )}
                        <MenuLink to={`/statistics/banners/${row.id}`}>Statistics</MenuLink>
                      </RowMenu>
                    </div>
                  ),
                },
              ]}
            />
          </Card>
          <PreviewDialog banner={previewed} onClose={() => setPreviewed(undefined)} />
        </>
      )}
    </Loaded>
  );
}

export function Banners() {
  const { account } = useSession();
  return (
    <>
      <PageHead
        title="Banners"
        actions={account.kind === "manager" && <AddLink kind="banner" to="/banners/new" />}
      />
      <BannerList />
    </>
  );
}

export function CampaignBanners() {
  const query = useCampaign();
  return (
    <Loaded isPage query={query}>
      {(campaign) => (
        <>
          <CampaignHead
            campaign={campaign}
            add={<AddLink kind="banner" to={`/banners/new?campaign=${campaign.id}`} />}
          />
          <BannerList campaign={campaign.id} />
        </>
      )}
    </Loaded>
  );
}

function SizeRow(props: { placeholder?: string; required?: boolean }) {
  return (
    <>
      <NumberRow name="width" label="Width" optional suffix="px" {...props} />
      <NumberRow name="height" label="Height" optional suffix="px" {...props} />
    </>
  );
}

const MEDIA_TYPES = [
  ["video/mp4", "MP4"],
  ["video/webm", "WebM"],
] as const;

/** What the server has found for a part of a list. */
function AlternativeUrl({ index }: { index: number }) {
  const { register } = useFormContext<BannerValues>();
  const name = `video.alternatives.${index}.url` as const;
  const { control, error } = useField(name);
  return (
    <div className="min-w-40 flex-1">
      <Input {...register(name)} {...control} aria-label={`URL of format ${index + 1}`} aria-required />
      {error}
    </div>
  );
}

/** The same video in other formats. Players take the first one they can play. */
function Alternatives() {
  const { register, watch, setValue } = useFormContext<BannerValues>();
  const files = watch("video.alternatives");
  const change = (files: BannerValues["video"]["alternatives"]) =>
    setValue("video.alternatives", files, { shouldDirty: true });
  return (
    <Row label="Other formats">
      <div className="flex flex-col items-start gap-2">
        {files.map((_, index) => (
          <div key={index} className="flex w-full max-w-xl flex-wrap gap-2">
            <AlternativeUrl index={index} />
            <Select
              {...register(`video.alternatives.${index}.media_type`)}
              aria-label={`Type of format ${index + 1}`}
            >
              {MEDIA_TYPES.map(([type, name]) => (
                <option key={type} value={type}>
                  {name}
                </option>
              ))}
            </Select>
            <Button
              variant="ghost"
              size="icon"
              aria-label={`Remove format ${index + 1}`}
              onClick={() => change(files.filter((_, other) => other !== index))}
            >
              <Trash2 />
            </Button>
          </div>
        ))}
        <Button size="sm" onClick={() => change([...files, { url: "", media_type: "video/webm" }])}>
          <Plus />
          Add format
        </Button>
      </div>
    </Row>
  );
}

const VIDEOS = "video/mp4,video/x-m4v,video/webm";

const SOURCES: Record<VideoSource, string> = {
  none: "None",
  upload: "Upload",
  url: "Video URL",
  wrapped: "VAST tag of another ad server",
};

/** A browser knows everything about a file that players want to know. */
function useVideoDetails() {
  const { watch, setValue } = useFormContext<BannerValues>();
  const file = watch("video_file");
  useEffect(() => {
    if (!file) return;
    const url = URL.createObjectURL(file);
    const video = document.createElement("video");
    video.preload = "metadata";
    video.onloadedmetadata = () => {
      const { duration, videoWidth, videoHeight } = video;
      const set = (name: "duration_seconds" | "bitrate" | "width" | "height", value: number) => {
        if (Number.isFinite(value) && value > 0) {
          setValue(`video.${name}`, Math.max(1, Math.round(value)), { shouldDirty: true });
        }
      };
      set("duration_seconds", duration);
      set("bitrate", (file.size * 8) / 1000 / duration);
      set("width", videoWidth);
      set("height", videoHeight);
    };
    video.src = url;
    return () => {
      video.onloadedmetadata = null;
      video.removeAttribute("src");
      URL.revokeObjectURL(url);
    };
  }, [file, setValue]);
}

type VideoProps = FieldsProps & { hasVideo: boolean };

function VideoFields({ kind, campaign, own, hasVideo }: VideoProps) {
  const { watch } = useFormContext<BannerValues>();
  useVideoDetails();
  const { data: banners = [] } = useApi<BannerItem[]>(withQuery("/banners", { campaign_id: campaign }));
  const companions = banners.filter((banner) => !isVideo(banner.kind) && banner.id !== own);
  const isInline = kind === "video_inline";
  const source = watch("video.source");
  const sources: VideoSource[] = isInline ? ["upload", "url", "wrapped"] : ["none", "upload", "url"];
  const isOwn = source === "upload" || source === "url";
  const overlay = watch("video.overlay");
  return (
    <>
      {!isInline && (
        <Card title="Overlay">
          <RadioRow
            name="video.overlay"
            label="Type"
            options={[
              ["text", "Text"],
              ["image", "Image"],
              ["html", "HTML"],
            ]}
          />
          {overlay === "text" && (
            <>
              <TextRow name="video.title" label="Title" />
              <TextRow name="video.description" label="Description" />
              <TextRow name="video.call" label="Call to action" />
            </>
          )}
          {overlay === "image" && <ImageFile isNew={!own} />}
          {overlay === "html" && <AreaRow name="html" label="HTML" code rows={8} required />}
          {overlay !== "text" && <SizeRow />}
          <TextRow name="click_url" label="Destination URL" />
        </Card>
      )}
      <Card title="Video">
        <RadioRow
          name="video.source"
          label="Source"
          options={sources.map((source) => [source, SOURCES[source]])}
        />
        {source === "wrapped" && <TextRow name="video.wrapped_url" label="VAST URL" required />}
        {source === "upload" && (
          <FileRow name="video_file" label="Video" required={!hasVideo} accept={VIDEOS} />
        )}
        {source === "url" && (
          <>
            <TextRow name="video.file_url" label="Video URL" required />
            <SelectRow name="video.media_type" label="Video type" options={MEDIA_TYPES} />
          </>
        )}
        {isOwn && (
          <>
            <Alternatives />
            <NumberRow name="video.duration_seconds" label="Duration" suffix="seconds" required />
            <NumberRow name="video.skip_after_seconds" label="Can be skipped after" suffix="seconds" optional />
            <NumberRow name="video.bitrate" label="Bitrate" suffix="kbit/s" />
            <NumberRow name="video.width" label="Width" suffix="px" />
            <NumberRow name="video.height" label="Height" suffix="px" />
            <TextRow name="video.click_url" label="Destination URL of the video" />
          </>
        )}
        {source !== "wrapped" && (
          <SelectRow
            name="video.companion"
            label="Companion banner"
            options={[
              ["", "None"],
              ...companions.map(({ id, name }): [string, string] => [String(id), name]),
            ]}
          />
        )}
        <LinesRow name="video.impression_urls" label="Third-party impression URLs" />
      </Card>
    </>
  );
}

const IMAGES = "image/png,image/jpeg,image/gif,image/webp,image/avif,image/svg+xml";

/** A saved banner keeps its file unless another one is chosen. */
function ImageFile({ isNew }: { isNew: boolean }) {
  return <FileRow name="file" label="Image" required={isNew} accept={IMAGES} />;
}

type FieldsProps = { kind: BannerKind; campaign: number; own?: number; hasVideo?: boolean };

function BannerFields({ kind, campaign, own, hasVideo = false }: FieldsProps) {
  const { account } = useSession();
  const { watch } = useFormContext<BannerValues>();
  const [file, width, height] = watch(["file", "width", "height"]);
  // A new file brings its own size. One that is already there has had one for long.
  const ownSize =
    !own || file ? <SizeRow placeholder="Automatic" /> : <SizeRow required />;
  const destination = (
    <>
      <TextRow name="click_url" label="Destination URL" />
      <TextRow name="target" label="Target" className="w-48" />
    </>
  );
  const content: Partial<Record<BannerKind, ReactNode>> = {
    image: (
      <Card title="Image">
        <ImageFile isNew={!own} />
        {destination}
        <TextRow name="alt" label="Alt text" />
        <TextRow name="body" label="Text below image" />
        {ownSize}
      </Card>
    ),
    external_image: (
      <Card title="External image">
        <TextRow name="image_url" label="Image URL" required />
        {destination}
        <TextRow name="alt" label="Alt text" />
        <TextRow name="body" label="Text below image" />
        <SizeRow required />
      </Card>
    ),
    html: (
      <Card title="HTML">
        <AreaRow name="html" label="HTML" code rows={12} required />
        <CheckRow name="track_clicks" label="Count clicks on the links in the HTML" />
        <CheckRow name="iframe_friendly" label="Can be shown inside an iframe" />
        {destination}
        <SizeRow placeholder="Any" required={!!width || !!height} />
      </Card>
    ),
    html5: (
      <Card title="HTML5">
        <FileRow name="file" label="ZIP file" required={!own} accept=".zip,application/zip" />
        {destination}
        {ownSize}
      </Card>
    ),
    text: (
      <Card title="Text">
        <AreaRow name="body" label="Text" required />
        {destination}
      </Card>
    ),
  };
  return (
    <>
      <Card title="Basic information">
        <TextRow name="name" label="Name" required />
      </Card>
      {content[kind] ?? <VideoFields kind={kind} campaign={campaign} own={own} hasVideo={hasVideo} />}
      {account.kind === "manager" && (
        <Card title="Additional data">
          <TextRow name="keywords" label="Keywords" />
          <NumberRow name="weight" label="Weight" min={1} />
          <AreaRow name="comments" label="Comments" />
        </Card>
      )}
    </>
  );
}

/** A new file brings its own size, unless another one is entered afterwards. */
function useFileSize() {
  const { watch, getValues, setValue } = useFormContext<BannerValues>();
  const file = watch("file");
  const [last, setLast] = useState(file);
  if (file !== last) {
    setLast(file);
    if (file && (getValues("width") || getValues("height"))) {
      queueMicrotask(() => {
        setValue("width", null);
        setValue("height", null);
      });
    }
  }
}

function Fields(props: FieldsProps) {
  const { setValue } = useFormContext<BannerValues>();
  useFileSize();
  // A file for one type of banner is of no use to another, and only an overlay needs no video.
  const isNewOverlay = !props.own && props.kind === "video_overlay";
  useEffect(() => {
    setValue("file", null);
    setValue("video_file", null);
    if (!props.own) setValue("video.source", isNewOverlay ? "none" : "upload");
  }, [setValue, isNewOverlay, props.own]);
  return <BannerFields {...props} />;
}

export function NewBanner() {
  const { preferences, features } = useSession();
  const kinds = options(BANNER_KINDS).filter(([kind]) => !features.disabled_banner_kinds.includes(kind));
  const navigate = useNavigate();
  const [params] = useSearchParams();
  const query = useApi<CampaignView[]>("/campaigns");
  const [campaign, setCampaign] = useState<number | null>(Number(params.get("campaign")) || null);
  const [kind, setKind] = useState<BannerKind>(kinds[0]?.[0] ?? "image");
  const form: BannerForm = {
    name: "",
    click_url: preferences.default_banner_destination_url,
    target: "",
    alt: "",
    body: "",
    image_url: "",
    html: "",
    ad_server: "",
    iframe_friendly: true,
    width: 0,
    height: 0,
    video: null,
    weight: preferences.default_banner_weight,
    keywords: "",
    comments: "",
  };
  return (
    <Loaded isPage query={query}>
      {(campaigns) => (
        <>
          <PageHead title="Add banner" kind="banner" />
          {campaigns.length === 0 ? (
            <Notice kind="info">
              <Link to="/campaigns/new" className="font-semibold underline">
                Add a campaign
              </Link>{" "}
              first.
            </Notice>
          ) : (
            <>
              <Card title="Banner">
                <Row label="Campaign" required>
                  <Combobox
                    label="Campaign"
                    choices={campaigns.map(({ id, name, advertiser }) => ({
                      value: id,
                      label: name,
                      group: advertiser,
                    }))}
                    value={parentOf(campaigns, campaign)}
                    onChange={setCampaign}
                  />
                </Row>
                <Row label="Type" htmlFor="kind">
                  <Select
                    id="kind"
                    value={kind}
                    onChange={(event) => setKind(event.target.value as BannerKind)}
                  >
                    {kinds.map(([value, text]) => (
                      <option key={value} value={value}>
                        {text}
                      </option>
                    ))}
                  </Select>
                </Row>
              </Card>
              <ApiForm
                values={toValues(form)}
                submit="Add banner"
                save={(values) => {
                  const chosen = parentOf(campaigns, campaign);
                  const campaign_id = requireParent(chosen, "Please choose a campaign");
                  const form = { campaign_id, kind, ...toForm(values, kind) };
                  return api.post<Created>("/banners", toParts(form, values));
                }}
                onSaved={({ id }) => void navigate(`/banners/${id}/rules`)}
              >
                <Fields key={kind} kind={kind} campaign={parentOf(campaigns, campaign) ?? 0} />
              </ApiForm>
            </>
          )}
        </>
      )}
    </Loaded>
  );
}

const bannerTabs = (id: number, isManager: boolean) => [
  { title: "Properties", to: `/banners/${id}` },
  isManager && { title: "Delivery options", to: `/banners/${id}/rules` },
  isManager && { title: "Linked zones", to: `/banners/${id}/zones` },
  isManager && { title: "Advanced", to: `/banners/${id}/advanced` },
];

type MoveProps = { banner: BannerView; open: boolean; onClose: () => void };

function MoveBanner({ banner, open, onClose }: MoveProps) {
  const { data = [] } = useApi<CampaignView[]>(open ? "/campaigns" : null);
  const [target, setTarget] = useState<number | null>(null);
  const move = useChange(
    (campaign_id: number) => api.put(`/banners/${banner.id}/campaign`, { campaign_id }),
    { done: "Moved", onSuccess: onClose },
  );
  return (
    <Dialog title="Move to another campaign" open={open} onOpenChange={onClose}>
      <Combobox
        label="Campaign"
        choices={data
          .filter(({ id }) => id !== banner.campaign_id)
          .map(({ id, name, advertiser }) => ({ value: id, label: name, group: advertiser }))}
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

function BannerHead({ banner }: { banner: BannerView }) {
  const { account } = useSession();
  const can = useCan();
  const navigate = useNavigate();
  const isManager = account.kind === "manager";
  const { id, campaign_id, advertiser_id, status, form } = banner;
  const { data: siblings = [] } = useApi<BannerItem[]>(withQuery("/banners", { campaign_id }));
  const [isMoving, setMoving] = useState(false);
  const remove = useRemove("banner", () => void navigate(`/campaigns/${campaign_id}/banners`));
  const change = useChange((active: boolean) =>
    api.put("/banners/status", { ids: [id], active } satisfies StatusChange),
  );
  const copy = useChange(() => api.post<Created>(`/banners/${id}/copies`), {
    done: "Duplicated",
    onSuccess: ({ id }) => void navigate(`/banners/${id}`),
  });
  const isRunning = status === "running";
  return (
    <>
      <PageHead
        title={form.name}
        kind="banner"
        id={id}
        tabs={bannerTabs(id, isManager)}
        crumbs={[
          ...(isManager
            ? [
                {
                  kind: "advertiser" as const,
                  name: banner.advertiser,
                  to: `/advertisers/${advertiser_id}/campaigns`,
                },
              ]
            : []),
          { kind: "campaign", name: banner.campaign, to: `/campaigns/${campaign_id}/banners` },
          {
            kind: "banner",
            name: form.name,
            siblings: siblings.map(({ id, name }) => ({ name, to: `/banners/${id}` })),
          },
        ]}
        actions={
          <>
            <BannerState status={status} />
            <Button asChild>
              <Link to={`/statistics/banners/${id}`}>Statistics</Link>
            </Button>
            {can(isRunning ? "banner_deactivate" : "banner_activate") && (
              <Button busy={change.isPending} onClick={() => change.mutate(!isRunning)}>
                {isRunning ? <Pause /> : <Play />}
                {isRunning ? "Pause" : "Activate"}
              </Button>
            )}
            {isManager && (
              <Menu trigger={<Button>Actions</Button>}>
                <MenuItem onSelect={() => copy.mutate(undefined)}>
                  <Copy />
                  Duplicate
                </MenuItem>
                <MenuItem onSelect={() => setMoving(true)}>
                  <MoveRight />
                  Move to another campaign
                </MenuItem>
                {can("manager_delete") && (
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
      <MoveBanner banner={banner} open={isMoving} onClose={() => setMoving(false)} />
    </>
  );
}

function useBanner() {
  const id = Number(useParams().id);
  return useObject<BannerView>("banner", id, `/banners/${id}`);
}

export function Banner() {
  const can = useCan();
  const query = useBanner();
  const [saves, setSaves] = useState(0);
  return (
    <Loaded isPage query={query}>
      {(banner) => {
        const { id, kind, form, file_url, video_url, is_insecure } = banner;
        return (
          <>
            <BannerHead banner={banner} />
            {is_insecure && (
              <Notice kind="warning">Not shown on secure pages, because it loads something with http:</Notice>
            )}
            <Card title="Preview" className="overflow-x-auto py-3">
              {isVideo(kind) ? (
                <dl className="grid grid-cols-[auto_1fr] gap-x-4 gap-y-1">
                  <dt className="text-muted-foreground">Video</dt>
                  <dd className="break-all">
                    {video_url ? (
                      // Captions are part of an ad, if it has any.
                      // oxlint-disable-next-line jsx-a11y/media-has-caption
                      <video
                        key={video_url}
                        src={video_url}
                        controls
                        preload="metadata"
                        aria-label={form.name}
                        className="max-h-90 max-w-full bg-canvas"
                      />
                    ) : (
                      form.video?.file_url || form.video?.wrapped_url || "-"
                    )}
                  </dd>
                  {file_url && (
                    <>
                      <dt className="text-muted-foreground">Image</dt>
                      <dd className="break-all">{file_url}</dd>
                    </>
                  )}
                </dl>
              ) : (
                <Preview id={id} name={form.name} width={form.width} height={form.height} version={saves} />
              )}
            </Card>
            <ApiForm
              // A saved file is not sent a second time, and its size shows up.
              key={`${id} ${saves}`}
              values={toValues(form)}
              disabled={!can("banner_edit")}
              save={(values) =>
                api.put<BannerView>(`/banners/${id}`, toParts(toForm(values, kind), values))
              }
              onSaved={() => setSaves(saves + 1)}
            >
              <Fields kind={kind} campaign={banner.campaign_id} own={id} hasVideo={!!video_url} />
            </ApiForm>
          </>
        );
      }}
    </Loaded>
  );
}

type CopyProps = { banner: BannerView; open: boolean; onClose: () => void };

function CopyRules({ banner, open, onClose }: CopyProps) {
  const { id, campaign_id } = banner;
  const { data = [] } = useApi<BannerItem[]>(open ? withQuery("/banners", { campaign_id }) : null);
  const others = data.filter((other) => other.id !== id);
  const [chosen, setChosen] = useState<number[]>([]);
  const copy = useChange(
    (banner_ids: number[]) => api.post(`/banners/${id}/rules/copies`, { banner_ids }),
    { done: "Applied", onSuccess: onClose },
  );
  const toggle = (id: number, isChosen: boolean) =>
    setChosen(isChosen ? [...chosen, id] : chosen.filter((other) => other !== id));
  return (
    <Dialog title="Apply to other banners of the campaign" open={open} onOpenChange={onClose}>
      <label className="flex items-center gap-2 font-semibold">
        <Checkbox
          checked={others.length > 0 && chosen.length === others.length}
          onChange={(event) => setChosen(event.target.checked ? others.map(({ id }) => id) : [])}
        />
        All banners
      </label>
      <ul className="flex flex-col gap-2 border-t pt-3">
        {others.map(({ id, name }) => (
          <li key={id}>
            <label className="flex items-center gap-2">
              <Checkbox
                checked={chosen.includes(id)}
                onChange={(event) => toggle(id, event.target.checked)}
              />
              <span className="min-w-0 truncate">{name}</span>
            </label>
          </li>
        ))}
      </ul>
      <DialogButtons>
        <Button onClick={onClose}>Cancel</Button>
        <Button
          variant="primary"
          disabled={chosen.length === 0}
          busy={copy.isPending}
          onClick={() => copy.mutate(chosen)}
        >
          Apply
        </Button>
      </DialogButtons>
    </Dialog>
  );
}

export function BannerRulesPage() {
  const query = useBanner();
  const rules = useApi<BannerRules>(query.data ? `/banners/${query.data.id}/rules` : null);
  const [isCopying, setCopying] = useState(false);
  return (
    <Loaded isPage query={query}>
      {(banner) => (
        <>
          <BannerHead banner={banner} />
          <Loaded query={rules}>
            {(rules) => (
              <>
                <ApiForm
                  key={banner.id}
                  values={rules}
                  save={(form) => api.put(`/banners/${banner.id}/rules`, form)}
                  // Others get the rules as they are saved.
                  cancel={(isDirty) => (
                    <Button disabled={isDirty} onClick={() => setCopying(true)}>
                      Apply to other banners
                    </Button>
                  )}
                >
                  {(form) => (
                    <>
                      <RuleEditor
                        rules={form.watch("rules")}
                        onChange={(rules) => form.setValue("rules", rules, { shouldDirty: true })}
                      />
                      <Card title="Delivery capping per viewer">
                        <CapFields />
                      </Card>
                    </>
                  )}
                </ApiForm>
                <CopyRules banner={banner} open={isCopying} onClose={() => setCopying(false)} />
              </>
            )}
          </Loaded>
        </>
      )}
    </Loaded>
  );
}

export function BannerZones() {
  const query = useBanner();
  return (
    <Loaded isPage query={query}>
      {(banner) => (
        <>
          <BannerHead banner={banner} />
          <ZoneLinks key={banner.id} path={`/banners/${banner.id}/zones`} />
        </>
      )}
    </Loaded>
  );
}

export function BannerAdvanced() {
  const query = useBanner();
  return (
    <Loaded isPage query={query}>
      {(banner) => (
        <>
          <BannerHead banner={banner} />
          <ApiForm
            key={banner.id}
            values={{ prepend: banner.prepend, append: banner.append }}
            save={(form) => api.put(`/banners/${banner.id}/advanced`, form)}
          >
            <Card title="Code around the banner">
              <AreaRow name="prepend" label="Always prepend this code" code rows={6} />
              <AreaRow name="append" label="Always append this code" code rows={6} />
            </Card>
          </ApiForm>
        </>
      )}
    </Loaded>
  );
}
