import { useFormContext } from "react-hook-form";
import { Link } from "react-router";

import type { LinkedTracker } from "@/api/types/LinkedTracker";
import type { TrackerLink } from "@/api/types/TrackerLink";
import { ENTITIES } from "@/lib/entities";
import { Empty } from "@/components/ui/card";
import { Checkbox, Select } from "@/components/ui/controls";
import { CONVERSION_STATUSES, options } from "@/lib/labels";

type Props = { all: TrackerLink[]; kind: "tracker" | "campaign"; empty: string };

/** The trackers of a campaign or the campaigns of a tracker, as `links` of the form around it. */
export function TrackerLinks({ all, kind, empty }: Props) {
  const { watch, setValue } = useFormContext<{ links: LinkedTracker[] }>();
  const links = watch("links");
  const change = (links: LinkedTracker[]) => setValue("links", links, { shouldDirty: true });
  if (all.length === 0) return <Empty>{empty}</Empty>;
  return (
    <ul className="divide-y border-b">
      {all.map(({ id, name, status }) => {
        const link = links.find((link) => link.id === id);
        return (
          <li key={id} className="flex min-h-14 flex-wrap items-center gap-3 py-1.5">
            <Checkbox
              aria-label={name}
              checked={!!link}
              onChange={(event) =>
                change(
                  event.target.checked
                    ? [...links, { id, status }]
                    : links.filter((other) => other.id !== id),
                )
              }
            />
            <Link to={`${ENTITIES[kind].path}/${id}`} className="min-w-0 flex-1 truncate hover:underline">
              {name}
            </Link>
            <Select
              aria-label={`Status of new conversions of ${name}`}
              disabled={!link}
              value={link?.status ?? status}
              onChange={(event) => {
                const status = event.target.value as LinkedTracker["status"];
                change(links.map((other) => (other.id === id ? { id, status } : other)));
              }}
            >
              {options(CONVERSION_STATUSES)
                .filter(([status]) => ["ignored", "pending", "approved"].includes(status))
                .map(([value, text]) => (
                  <option key={value} value={value}>
                    {text}
                  </option>
                ))}
            </Select>
          </li>
        );
      })}
    </ul>
  );
}
