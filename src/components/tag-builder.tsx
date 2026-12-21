import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { useEffect, useId, useState } from "react";

import type { Tag } from "@/api/types/Tag";
import type { TagKind } from "@/api/types/TagKind";
import { CopyBox } from "@/components/copy";
import { Row, SwitchRow } from "@/components/form";
import { Loaded } from "@/components/page";
import { Card, Empty } from "@/components/ui/card";
import { Checkbox, Input, NumberInput, Select } from "@/components/ui/controls";
import { api, type ApiError, withQuery } from "@/lib/api";
import { useSession } from "@/lib/session";
import { TAG_KINDS, type TagOption, tagOptions, tagParams } from "@/lib/tag-options";

/** Follows a value once it has stopped changing. */
function useSettled<T>(value: T, delay = 250): T {
  const [settled, setSettled] = useState(value);
  useEffect(() => {
    const timer = setTimeout(() => setSettled(value), delay);
    return () => clearTimeout(timer);
  }, [value, delay]);
  return settled;
}

type OptionProps = { option: TagOption; value: string; onChange: (value: string) => void };

function OptionRow({ option, value, onChange }: OptionProps) {
  const id = useId();
  const { label, type, suffix, placeholder, choices = [], isOn = false } = option;
  if (type === "switch") {
    return (
      <SwitchRow label={label}>
        <Checkbox
          checked={value === "" ? isOn : value === "1"}
          onChange={(event) =>
            onChange(event.target.checked === isOn ? "" : event.target.checked ? "1" : "0")
          }
        />
      </SwitchRow>
    );
  }
  return (
    <Row label={label} htmlFor={id}>
      <div className="flex flex-wrap items-center gap-2">
        {type === "select" && (
          <Select id={id} value={value} onChange={(event) => onChange(event.target.value)}>
            {choices.map(([value, text]) => (
              <option key={value} value={value}>
                {text}
              </option>
            ))}
          </Select>
        )}
        {type === "number" && (
          <NumberInput
            id={id}
            placeholder={placeholder}
            value={value === "" ? null : Number(value)}
            empty={null}
            onChange={(number) => onChange(number === null ? "" : String(number))}
          />
        )}
        {(type === "text" || type === "color") && (
          <Input
            id={id}
            placeholder={placeholder}
            className={type === "color" ? "w-32" : "max-w-xl"}
            value={value}
            onChange={(event) => onChange(event.target.value)}
          />
        )}
        {suffix && <span className="text-muted-foreground">{suffix}</span>}
      </div>
    </Row>
  );
}

type Props = {
  /** Where the tags come from. The kind is added. */
  path: string;
  kinds: TagKind[];
  /** What the tag shows, if the path does not say it. */
  ad?: Record<string, string>;
  ready?: boolean;
};

/** A tag for a page, and what can be changed about it. */
export function TagBuilder({ path, kinds: suitable, ad = {}, ready = true }: Props) {
  const { features } = useSession();
  const kinds = suitable.filter((kind) => !features.disabled_tags.includes(kind));
  const [chosen, setChosen] = useState<TagKind>();
  const [values, setValues] = useState<Record<string, string>>({});
  const kind = chosen && kinds.includes(chosen) ? chosen : (kinds[0] ?? "async");
  const address = withQuery(`${path}/${kind}`, { ...ad, ...tagParams(kind, values) });
  const settled = useSettled(address);
  const query = useQuery<Tag, ApiError>({
    queryKey: [settled],
    queryFn: () => api.get<Tag>(settled),
    enabled: ready && kinds.length > 0,
    placeholderData: keepPreviousData,
  });
  const isOutdated = settled !== address || query.isPlaceholderData;
  if (kinds.length === 0) {
    return (
      <Card>
        <Empty>No allowed codes</Empty>
      </Card>
    );
  }
  return (
    <>
      {ready && (
        <Loaded query={query}>
          {({ header, code }) => (
            <>
              {header && (
                <Card title="Once per page, in the head" className="py-3">
                  <CopyBox label="Code for the head" text={header} />
                </Card>
              )}
              <Card title="Code" className="py-3">
                <CopyBox label="Code" text={code} disabled={isOutdated} />
              </Card>
            </>
          )}
        </Loaded>
      )}
      <Card title="Options">
        <Row label="Type" htmlFor="tag-kind">
          <Select
            id="tag-kind"
            value={kind}
            onChange={(event) => setChosen(event.target.value as TagKind)}
          >
            {kinds.map((kind) => (
              <option key={kind} value={kind}>
                {TAG_KINDS[kind]}
              </option>
            ))}
          </Select>
        </Row>
        {tagOptions(kind, values).map((option) => (
          <OptionRow
            key={`${kind} ${option.name}`}
            option={option}
            value={values[option.name] ?? ""}
            onChange={(value) => setValues({ ...values, [option.name]: value })}
          />
        ))}
      </Card>
    </>
  );
}
