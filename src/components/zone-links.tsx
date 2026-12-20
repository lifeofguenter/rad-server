import { useState } from "react";
import { Link } from "react-router";

import type { ChangedLinks } from "@/api/types/ChangedLinks";
import type { LinkableWebsite } from "@/api/types/LinkableWebsite";
import type { LinkableZone } from "@/api/types/LinkableZone";
import type { LinkResult } from "@/api/types/LinkResult";
import { TableFrame, TableHead } from "@/components/data-table";
import { SearchFilter, Toolbar } from "@/components/list";
import { Loaded } from "@/components/page";
import { Button } from "@/components/ui/button";
import { Badge, Card, Empty } from "@/components/ui/card";
import { Checkbox, Filter, Select } from "@/components/ui/controls";
import { api, useApi, useChange } from "@/lib/api";
import { formatMoney, formatNumber, formatPercent, formatSize } from "@/lib/format";
import { useSession } from "@/lib/session";

const COLUMNS = [
  { key: "zone", title: "Website / zone", width: 17, grow: true },
  { key: "size", title: "Size", width: 8 },
  { key: "impressions", title: "Impressions", width: 8, end: true },
  { key: "clicks", title: "Clicks", width: 6, end: true },
  { key: "ctr", title: "CTR", width: 6, end: true },
  { key: "conversions", title: "Conversions", width: 8, end: true },
  { key: "ecpm", title: "eCPM", width: 6.5, end: true },
];

const SHOWN = { all: "All zones", linked: "Linked zones", available: "Available zones" };

/** Which zones a campaign or banner is shown in. Changes are saved together. */
export function ZoneLinks({ path }: { path: string }) {
  const { preferences } = useSession();
  const query = useApi<LinkableWebsite[]>(path);
  const [changed, setChanged] = useState<Map<number, boolean>>(new Map());
  const [search, setSearch] = useState("");
  const [shown, setShown] = useState<keyof typeof SHOWN>("all");
  const save = useChange((links: ChangedLinks) => api.put<LinkResult>(path, links), {
    done: "Saved",
    // Except for what has been changed since.
    onSuccess: (_result, { link, unlink }) =>
      setChanged(
        (changed) => new Map([...changed].filter(([id, linked]) => !(linked ? link : unlink).includes(id))),
      ),
  });
  const isLinked = ({ id, linked }: LinkableZone) => changed.get(id) ?? linked;
  const set = (zones: LinkableZone[], linked: boolean) => {
    const next = new Map(changed);
    for (const zone of zones) {
      if (zone.linked === linked && !save.isPending) next.delete(zone.id);
      else next.set(zone.id, linked);
    }
    setChanged(next);
  };
  const ids = (linked: boolean) =>
    [...changed].filter(([, value]) => value === linked).map(([id]) => id);
  const text = search.trim().toLowerCase();
  return (
    <Loaded query={query}>
      {(websites) => {
        const visible = websites
          .map((website) => {
            const isFound = website.name.toLowerCase().includes(text);
            const zones = website.zones.filter(
              (zone) =>
                (isFound || zone.name.toLowerCase().includes(text) || String(zone.id) === text) &&
                (shown === "all" || zone.linked === (shown === "linked")),
            );
            return { ...website, zones };
          })
          .filter(({ zones }) => zones.length > 0);
        return (
          <>
            <Toolbar>
              <Filter label="Zones">
                <Select
                  className="min-w-40"
                  value={shown}
                  onChange={(event) => setShown(event.target.value as keyof typeof SHOWN)}
                >
                  {Object.entries(SHOWN).map(([value, text]) => (
                    <option key={value} value={value}>
                      {text}
                    </option>
                  ))}
                </Select>
              </Filter>
              <SearchFilter value={search} onChange={setSearch} />
            </Toolbar>
            <Card>
              {visible.length === 0 ? (
                <Empty>No matching zones</Empty>
              ) : (
                <TableFrame widths={COLUMNS} label="Zones">
                  <TableHead columns={COLUMNS} />
                  {visible.map((website) => {
                    const linked = website.zones.filter(isLinked).length;
                    return (
                      <tbody key={website.id}>
                        <tr className="border-b">
                          <th scope="rowgroup" colSpan={COLUMNS.length} className="h-12 text-start">
                            <div className="flex items-center gap-3 font-semibold">
                              <Checkbox
                                aria-label={website.name}
                                checked={linked === website.zones.length}
                                ref={(box) => {
                                  if (box) box.indeterminate = linked > 0 && linked < website.zones.length;
                                }}
                                onChange={(event) => set(website.zones, event.target.checked)}
                              />
                              <Link
                                to={`/websites/${website.id}/zones`}
                                className="truncate hover:underline"
                              >
                                {website.name}
                              </Link>
                            </div>
                          </th>
                        </tr>
                        {website.zones.map((zone) => (
                          <tr key={zone.id} className="border-b">
                            <td className="h-12 ps-7 pe-3">
                              <div className="flex items-center gap-3">
                                <Checkbox
                                  aria-label={zone.name}
                                  checked={isLinked(zone)}
                                  onChange={(event) => set([zone], event.target.checked)}
                                />
                                <Link
                                  to={`/zones/${zone.id}`}
                                  title={zone.name}
                                  className="truncate hover:underline"
                                >
                                  {zone.name}
                                </Link>
                                {!zone.fits && <Badge>No banner fits</Badge>}
                              </div>
                            </td>
                            <td className="px-3">{formatSize(zone.width, zone.height)}</td>
                            <td className="px-3 text-end tabular-nums">{formatNumber(zone.impressions)}</td>
                            <td className="px-3 text-end tabular-nums">{formatNumber(zone.clicks)}</td>
                            <td className="px-3 text-end tabular-nums">
                              {formatPercent(
                                zone.impressions > 0 ? zone.clicks / zone.impressions : 0,
                                preferences.percentage_decimals,
                              )}
                            </td>
                            <td className="px-3 text-end tabular-nums">{formatNumber(zone.conversions)}</td>
                            <td className="px-3 text-end tabular-nums">{formatMoney(zone.ecpm)}</td>
                          </tr>
                        ))}
                      </tbody>
                    );
                  })}
                </TableFrame>
              )}
            </Card>
            <div className="sticky bottom-0 flex justify-end gap-2 bg-background/95 py-3">
              {changed.size > 0 && <Button onClick={() => setChanged(new Map())}>Cancel</Button>}
              <Button
                variant="primary"
                className="min-w-36"
                disabled={changed.size === 0}
                busy={save.isPending}
                onClick={() => save.mutate({ link: ids(true), unlink: ids(false) })}
              >
                Save changes
              </Button>
            </div>
          </>
        );
      }}
    </Loaded>
  );
}
