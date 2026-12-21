import { useState } from "react";
import { Navigate, useParams } from "react-router";

import type { BannerItem } from "@/api/types/BannerItem";
import type { CampaignView } from "@/api/types/CampaignView";
import type { TagKind } from "@/api/types/TagKind";
import type { WebsiteTagKind } from "@/api/types/WebsiteTagKind";
import type { WebsiteTags as Tags } from "@/api/types/WebsiteTags";
import type { WebsiteView } from "@/api/types/WebsiteView";
import { CopyBox } from "@/components/copy";
import { Row } from "@/components/form";
import { Loaded, PageHead } from "@/components/page";
import { TagBuilder } from "@/components/tag-builder";
import { Card, Empty } from "@/components/ui/card";
import { Combobox } from "@/components/ui/combobox";
import { Input, Select } from "@/components/ui/controls";
import { useApi, withQuery } from "@/lib/api";
import { formatSize } from "@/lib/format";
import { options, ZONE_KINDS } from "@/lib/labels";
import { useObject } from "@/lib/object";
import { useSession } from "@/lib/session";
import { useWebsiteTabs } from "@/pages/accounts";

const KINDS: Record<WebsiteTagKind, string> = {
  async: "Asynchronous JavaScript",
  page: "All zones in one request",
};

/** The code of all zones of a website at once. */
function AllTags({ website }: { website: number }) {
  const { features } = useSession();
  const kinds = options(KINDS).filter(([kind]) => kind === "page" || !features.disabled_tags.includes(kind));
  // The first that is offered. The one for all zones always is.
  const [kind, setKind] = useState<WebsiteTagKind>(features.disabled_tags.includes("async") ? "page" : "async");
  const [source, setSource] = useState("");
  const query = useApi<Tags>(withQuery(`/websites/${website}/tags/${kind}`, { source }));
  return (
    <>
      <Card title="Options">
        <Row label="Type" htmlFor="website-tag-kind">
          <Select
            id="website-tag-kind"
            value={kind}
            onChange={(event) => setKind(event.target.value as WebsiteTagKind)}
          >
            {kinds.map(([value, text]) => (
              <option key={value} value={value}>
                {text}
              </option>
            ))}
          </Select>
        </Row>
        <Row label="Source" htmlFor="website-tag-source">
          <Input
            id="website-tag-source"
            className="max-w-xl"
            defaultValue={source}
            onBlur={(event) => setSource(event.target.value.trim())}
          />
        </Row>
      </Card>
      <Loaded query={query}>
        {({ header, zones }) => (
          <>
            <Card title="Once per page, in the head" className="py-3">
              <CopyBox label="Code for the head" text={header} />
            </Card>
            {zones.length === 0 && (
              <Card>
                <Empty>No zones</Empty>
              </Card>
            )}
            {zones.map((zone) => (
              <Card
                key={zone.id}
                title={zone.name}
                className="py-3"
                actions={
                  <span className="text-muted-foreground">
                    {zone.kind === "text" ? ZONE_KINDS.text : formatSize(zone.width, zone.height)}
                  </span>
                }
              >
                <CopyBox label={`Code of ${zone.name}`} text={zone.code} />
              </Card>
            ))}
          </>
        )}
      </Loaded>
    </>
  );
}

export function WebsiteTagsPage() {
  const id = Number(useParams().id);
  const tabs = useWebsiteTabs();
  const query = useObject<WebsiteView>("website", id, `/websites/${id}`);
  return (
    <Loaded isPage query={query}>
      {({ name }) => (
        <>
          <PageHead title={name} kind="website" id={id} tabs={tabs(id)} />
          <AllTags website={id} />
        </>
      )}
    </Loaded>
  );
}

/** The same for somebody who works as the website. */
export function OwnTags() {
  const { account } = useSession();
  if (account.entity_id === null) return <Navigate to="/" replace />;
  return (
    <>
      <PageHead title="Invocation codes" />
      <AllTags website={account.entity_id} />
    </>
  );
}

const DIRECT: TagKind[] = ["async", "javascript", "iframe", "image", "popup", "layer", "email"];

type What = "bannerid" | "campaignid" | "what";

/** Tags that name the ads themselves instead of a zone. */
export function DirectTags() {
  const [by, setBy] = useState<What>("bannerid");
  const [id, setId] = useState<number | null>(null);
  const [keywords, setKeywords] = useState("");
  const { data: banners = [] } = useApi<BannerItem[]>("/banners");
  const { data: campaigns = [] } = useApi<CampaignView[]>("/campaigns");
  const choices =
    by === "bannerid"
      ? banners.map(({ id, name, campaign }) => ({ value: id, label: name, group: campaign }))
      : campaigns.map(({ id, name, advertiser }) => ({ value: id, label: name, group: advertiser }));
  const value = by === "what" ? keywords.trim() : String(id ?? "");
  return (
    <>
      <PageHead title="Generate banner code" />
      <Card title="Banner selection">
        <Row label="Select by" htmlFor="select-by">
          <Select
            id="select-by"
            value={by}
            onChange={(event) => {
              setBy(event.target.value as What);
              setId(null);
            }}
          >
            <option value="bannerid">Banner</option>
            <option value="campaignid">Campaign</option>
            <option value="what">Keywords</option>
          </Select>
        </Row>
        {by === "what" ? (
          <Row label="Keywords" htmlFor="keywords">
            <Input
              id="keywords"
              className="max-w-xl"
              value={keywords}
              onChange={(event) => setKeywords(event.target.value)}
            />
          </Row>
        ) : (
          <Row label={by === "bannerid" ? "Banner" : "Campaign"}>
            <Combobox
              label={by === "bannerid" ? "Banner" : "Campaign"}
              choices={choices}
              value={id}
              onChange={setId}
            />
          </Row>
        )}
      </Card>
      <TagBuilder
        path="/tags"
        // Emails only work with a certain banner.
        kinds={DIRECT.filter((kind) => kind !== "email" || by === "bannerid")}
        ad={{ [by]: value }}
        ready={value !== ""}
      />
    </>
  );
}
