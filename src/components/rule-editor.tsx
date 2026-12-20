import { useQuery } from "@tanstack/react-query";
import { ArrowDown, ArrowUp, Trash2 } from "lucide-react";
import { type ReactNode, useId } from "react";

import type { Rule } from "@/api/types/Rule";
import type { RuleSetView } from "@/api/types/RuleSetView";
import { Button } from "@/components/ui/button";
import { Badge, Card, Empty, Status } from "@/components/ui/card";
import { Combobox, MultiCombobox } from "@/components/ui/combobox";
import { Checkbox, Input, LinesInput, NumberInput, Select } from "@/components/ui/controls";
import { DateInput } from "@/components/ui/date-input";
import { useConfirm } from "@/components/ui/overlay";
import targeting from "@/data/targeting.json";
import { useApi } from "@/lib/api";
import { WEEKDAYS } from "@/lib/labels";
import { addRule, canApply, isGroupStart, moveItem, ruleGroups, RULES, type RuleType } from "@/lib/rules";
import { useSession } from "@/lib/session";
import { cn } from "@/lib/utils";

const SET_OPS = { any_of: "Is any of", none_of: "Is none of" };
const TEXT_OPS = {
  is: "Is equal to",
  is_not: "Is different from",
  contains: "Contains",
  not_contains: "Does not contain",
  matches: "Matches the regular expression",
  not_matches: "Does not match the regular expression",
};
const COMPARISONS = {
  equal: "Is equal to",
  not_equal: "Is different from",
  less: "Is less than",
  less_or_equal: "Is less than or equal to",
  greater: "Is greater than",
  greater_or_equal: "Is greater than or equal to",
};
const DATES = {
  equal: "Is on",
  not_equal: "Is not on",
  less: "Is before",
  less_or_equal: "Is on or before",
  greater: "Is after",
  greater_or_equal: "Is on or after",
};
const AREAS = { within: "Is within", outside: "Is outside" };
const RULE_SET_OPS = {
  any_of: "Matches any of",
  all_of: "Matches all of",
  none_of: "Matches none of",
};
const VARIABLE_OPS = {
  ...TEXT_OPS,
  less: COMPARISONS.less,
  less_or_equal: COMPARISONS.less_or_equal,
  greater: COMPARISONS.greater,
  greater_or_equal: COMPARISONS.greater_or_equal,
};

// The names the server finds in user agents.
const BROWSERS = [
  "Chrome",
  "Edge",
  "Firefox",
  "Google Search App",
  "Internet Explorer",
  "Opera",
  "Safari",
  "Samsung Internet",
  "Sleipnir",
  "Vivaldi",
  "Webview",
  "Yandex Browser",
];
const SYSTEMS = [
  "Android",
  "BlackBerry",
  "Chrome OS",
  "iOS",
  "Linux",
  "macOS",
  "Windows",
  "Windows Phone",
];
const CONNECTIONS = {
  cabledsl: "Cable or DSL",
  cellular: "Cellular",
  corporate: "Corporate",
  dialup: "Dial-up",
  unknown: "Unknown",
};

const choices = (names: Record<string, string>) =>
  Object.entries(names).map(([value, label]) => ({ value, label }));

const COUNTRIES = choices(targeting.countries);
const LISTS = {
  continent: choices(targeting.continents),
  country: COUNTRIES,
  language: choices(targeting.languages),
  us_metro: choices(targeting.metros),
  connection_type: choices(CONNECTIONS),
};

type OpProps = { ops: Record<string, string>; value: string; onChange: (op: string) => void; label?: string };

function Op({ ops, value, onChange, label = "Comparison" }: OpProps) {
  return (
    <Select aria-label={label} value={value} onChange={(event) => onChange(event.target.value)}>
      {Object.entries(ops).map(([op, text]) => (
        <option key={op} value={op}>
          {text}
        </option>
      ))}
    </Select>
  );
}

const ZONES = Intl.supportedValuesOf("timeZone");

function Timezone({ value, onChange }: { value: string; onChange: (timezone: string) => void }) {
  const zones = [...new Set(["UTC", value, ...ZONES])].toSorted();
  return (
    <Combobox
      label="Timezone"
      choices={zones.map((zone) => ({ value: zone, label: zone }))}
      value={value}
      onChange={onChange}
    />
  );
}

type Regions = Record<string, Record<string, string>>;
type NestedRegions = Record<string, Record<string, Record<string, string>>>;

/** The lists are long, and only needed for these two rules. */
function useRegions(level: 1 | 2) {
  const { data } = useQuery({
    queryKey: ["regions", level],
    staleTime: Infinity,
    queryFn: async () =>
      level === 1
        ? (await import("@/data/subdivisions1.json")).default
        : (await import("@/data/subdivisions2.json")).default,
  });
  return data;
}

type RegionRule = Extract<Rule, { type: "subdivision1" | "subdivision2" }>;

function RegionFields({ rule, set }: { rule: RegionRule; set: (changes: object) => void }) {
  const level = rule.type === "subdivision1" ? 1 : 2;
  const first = useRegions(1) as Regions | undefined;
  const second = useRegions(2) as NestedRegions | undefined;
  const regions =
    level === 1
      ? choices(first?.[rule.country] ?? {})
      : Object.entries(second?.[rule.country] ?? {}).flatMap(([parent, names]) =>
          choices(names).map((choice) => ({ ...choice, group: first?.[rule.country]?.[parent] })),
        );
  const known = Object.keys((level === 1 ? first : second) ?? {});
  return (
    <>
      <Combobox
        label="Country"
        choices={COUNTRIES.filter(({ value }) => known.includes(value))}
        value={rule.country}
        onChange={(country) => set({ country, values: [] })}
      />
      <Op ops={SET_OPS} value={rule.op} onChange={(op) => set({ op })} />
      <MultiCombobox
        label="Regions"
        choices={regions}
        values={rule.values}
        onChange={(values) => set({ values })}
      />
    </>
  );
}

function RuleSets({ ids, onChange }: { ids: number[]; onChange: (ids: number[]) => void }) {
  const { data = [] } = useApi<RuleSetView[]>("/rule-sets");
  return (
    <MultiCombobox
      label="Delivery rule sets"
      choices={data.map(({ id, name, website }) => ({ value: id, label: name, group: website ?? undefined }))}
      values={ids}
      onChange={onChange}
    />
  );
}

type Toggles = { values: number[]; all: [number, string][]; onChange: (values: number[]) => void };

function ToggleGrid({ values, all, onChange }: Toggles) {
  return (
    <div className="flex flex-wrap gap-x-4 gap-y-2">
      {all.map(([value, text]) => (
        <label key={value} className="flex min-w-16 items-center gap-2 tabular-nums">
          <Checkbox
            checked={values.includes(value)}
            onChange={(event) =>
              onChange(
                event.target.checked
                  ? [...values, value].toSorted((a, b) => a - b)
                  : values.filter((other) => other !== value),
              )
            }
          />
          {text}
        </label>
      ))}
    </div>
  );
}

const HOURS = Array.from({ length: 24 }, (_, hour): [number, string] => [
  hour,
  `${String(hour).padStart(2, "0")}-${String(hour + 1).padStart(2, "0")}`,
]);

function Line({ children }: { children: ReactNode }) {
  return <div className="flex flex-wrap items-center gap-2">{children}</div>;
}

type FieldsProps = { rule: Rule; onChange: (rule: Rule) => void };

function RuleFields({ rule, onChange }: FieldsProps) {
  const { preferences } = useSession();
  const set = (changes: object) => onChange({ ...rule, ...changes } as Rule);
  const text = (label: string, value: string, name = "value") => (
    <Input
      aria-label={label}
      className="max-w-xl"
      value={value}
      onChange={(event) => set({ [name]: event.target.value })}
    />
  );
  switch (rule.type) {
    case "browser":
    case "os":
      return (
        <Line>
          <Op
            label="Name"
            ops={Object.fromEntries(
              (rule.type === "browser" ? BROWSERS : SYSTEMS).map((name) => [name, name]),
            )}
            value={rule.name}
            onChange={(name) => set({ name })}
          />
          <Op
            label="Version"
            ops={{ "": "Any version", ...COMPARISONS }}
            value={rule.op ?? ""}
            onChange={(op) => set(op ? { op } : { op: null, version: "" })}
          />
          {rule.op && (
            <Input
              aria-label="Version number"
              className="w-28"
              inputMode="decimal"
              value={rule.version}
              onChange={(event) => set({ version: event.target.value })}
            />
          )}
        </Line>
      );
    case "client_domain":
    case "user_agent":
    case "postal_code":
    case "organisation":
    case "page_url":
    case "referrer":
    case "source":
      return (
        <>
          <Op ops={TEXT_OPS} value={rule.op} onChange={(op) => set({ op })} />
          {text(RULES[rule.type].label, rule.value)}
        </>
      );
    case "ip":
      return (
        <>
          <Op ops={AREAS} value={rule.op} onChange={(op) => set({ op })} />
          <Input
            aria-label="IP address"
            placeholder="192.0.2.*, 192.0.2.0/24"
            className="max-w-xl"
            value={rule.value}
            onChange={(event) => set({ value: event.target.value })}
          />
        </>
      );
    case "variable":
      return (
        <>
          <Line>
            <Input
              aria-label="Name of the variable"
              placeholder="Name"
              className="w-48"
              value={rule.name}
              onChange={(event) => set({ name: event.target.value })}
            />
            <Op ops={VARIABLE_OPS} value={rule.op} onChange={(op) => set({ op })} />
          </Line>
          {text("Value", rule.value)}
        </>
      );
    case "language":
    case "continent":
    case "country":
    case "us_metro":
    case "connection_type":
      return (
        <>
          <Op ops={SET_OPS} value={rule.op} onChange={(op) => set({ op })} />
          <MultiCombobox
            label={RULES[rule.type].label}
            choices={LISTS[rule.type]}
            values={rule.values}
            onChange={(values) => set({ values })}
          />
        </>
      );
    case "subdivision1":
    case "subdivision2":
      return <RegionFields rule={rule} set={set} />;
    case "city":
      return (
        <>
          <Line>
            <Combobox
              label="Country"
              choices={[{ value: "", label: "Any country" }, ...COUNTRIES]}
              value={rule.country}
              onChange={(country) => set({ country })}
            />
            <Op ops={SET_OPS} value={rule.op} onChange={(op) => set({ op })} />
          </Line>
          <LinesInput
            aria-label="Cities, one per line"
            placeholder="One per line"
            value={rule.values}
            onChange={(values) => set({ values })}
          />
        </>
      );
    case "hostname":
    case "registrable_domain":
      return (
        <>
          <Op ops={SET_OPS} value={rule.op} onChange={(op) => set({ op })} />
          <LinesInput
            aria-label={`${RULES[rule.type].label}, one per line`}
            placeholder="One per line"
            value={rule.values}
            onChange={(values) => set({ values })}
          />
        </>
      );
    case "lat_long": {
      const side = (name: "south" | "north" | "west" | "east", label: string, max: number) => (
        <label className="flex items-center gap-2">
          {label}
          <NumberInput
            min={-max}
            max={max}
            decimals={6}
            empty={0}
            value={rule[name]}
            onChange={(value) => set({ [name]: value })}
          />
        </label>
      );
      return (
        <>
          <Op ops={AREAS} value={rule.op} onChange={(op) => set({ op })} />
          <Line>
            {side("south", "South", 90)}
            {side("north", "North", 90)}
            {side("west", "West", 180)}
            {side("east", "East", 180)}
          </Line>
        </>
      );
    }
    case "rule_set":
      return (
        <>
          <Op ops={RULE_SET_OPS} value={rule.op} onChange={(op) => set({ op })} />
          <RuleSets ids={rule.ids} onChange={(ids) => set({ ids })} />
        </>
      );
    case "date":
      return (
        <Line>
          <Op ops={DATES} value={rule.op} onChange={(op) => set({ op })} />
          <DateInput aria-label="Date" value={rule.date || null} onChange={(date) => set({ date: date ?? "" })} />
          <Timezone value={rule.timezone} onChange={(timezone) => set({ timezone })} />
        </Line>
      );
    case "day": {
      const start = preferences.week_start_day;
      const days = WEEKDAYS.map((_, index): [number, string] => {
        const day = (index + start) % 7;
        return [day, WEEKDAYS[day] ?? ""];
      });
      return (
        <>
          <Line>
            <Op ops={SET_OPS} value={rule.op} onChange={(op) => set({ op })} />
            <Timezone value={rule.timezone} onChange={(timezone) => set({ timezone })} />
          </Line>
          <ToggleGrid values={rule.values} all={days} onChange={(values) => set({ values })} />
        </>
      );
    }
    case "hour":
      return (
        <>
          <Line>
            <Op ops={SET_OPS} value={rule.op} onChange={(op) => set({ op })} />
            <Timezone value={rule.timezone} onChange={(timezone) => set({ timezone })} />
          </Line>
          <ToggleGrid values={rule.values} all={HOURS} onChange={(values) => set({ values })} />
        </>
      );
  }
}

type Props = { rules: Rule[]; onChange: (rules: Rule[]) => void; withRuleSets?: boolean };

/** The rules that decide where, when and to whom something is shown. */
export function RuleEditor({ rules, onChange, withRuleSets = true }: Props) {
  const { preferences, features } = useSession();
  const confirm = useConfirm();
  const id = useId();
  const replace = (index: number, rule: Rule) =>
    onChange(rules.map((other, position) => (position === index ? rule : other)));
  return (
    <Card
      title="Delivery rules"
      actions={
        <div className="flex flex-wrap items-center gap-2">
          {rules.length > 0 && (
            <Button
              size="sm"
              onClick={async () => {
                if (await confirm({ title: "Remove all rules?", action: "Remove" })) onChange([]);
              }}
            >
              Remove all
            </Button>
          )}
          <Select
            aria-label="Add a rule"
            value=""
            onChange={(event) =>
              onChange(addRule(rules, event.target.value as RuleType, preferences.timezone))
            }
          >
            <option value="" disabled>
              Add a rule
            </option>
            {ruleGroups(withRuleSets, features.geo).map(([group, types]) => (
              <optgroup key={group} label={group}>
                {types.map((type) => (
                  <option key={type} value={type}>
                    {RULES[type].label}
                  </option>
                ))}
              </optgroup>
            ))}
          </Select>
        </div>
      }
    >
      {rules.length === 0 ? (
        <Empty>No rules</Empty>
      ) : (
        <ol>
          {rules.map((rule, index) => {
            const { group, label } = RULES[rule.type];
            return (
              <li
                // Rules have nothing else that tells them apart.
                key={`${index} ${rule.type}`}
                aria-labelledby={`${id}-${index}`}
                className={
                  cn("border-b", isGroupStart(rules, index) && "border-t-2 border-t-foreground")
                }
              >
                <div className="flex flex-wrap items-start gap-3 py-4">
                  <div className="w-20 shrink-0">
                    {index > 0 && (
                      <Select
                        aria-label="Joined to the rules above by"
                        value={rule.logical}
                        onChange={(event) =>
                          replace(index, { ...rule, logical: event.target.value as Rule["logical"] })
                        }
                      >
                        <option value="and">AND</option>
                        <option value="or">OR</option>
                      </Select>
                    )}
                  </div>
                  <div className="flex min-w-0 flex-1 basis-72 flex-col items-start gap-2">
                    <h3 id={`${id}-${index}`} className="flex min-h-11 items-center gap-2 font-semibold">
                      <Badge>{group}</Badge>
                      {label}
                    </h3>
                    {!canApply(rule.type, features.geo) && (
                      <Status tone="warning">No geotargeting database</Status>
                    )}
                    <RuleFields rule={rule} onChange={(rule) => replace(index, rule)} />
                  </div>
                  <div className="flex gap-1">
                    <Button
                      variant="ghost"
                      size="icon"
                      aria-label={`Move ${label} up`}
                      disabled={index === 0}
                      onClick={() => onChange(moveItem(rules, index, index - 1))}
                    >
                      <ArrowUp />
                    </Button>
                    <Button
                      variant="ghost"
                      size="icon"
                      aria-label={`Move ${label} down`}
                      disabled={index === rules.length - 1}
                      onClick={() => onChange(moveItem(rules, index, index + 1))}
                    >
                      <ArrowDown />
                    </Button>
                    <Button
                      variant="ghost"
                      size="icon"
                      aria-label={`Remove ${label}`}
                      onClick={() => onChange(rules.filter((_, position) => position !== index))}
                    >
                      <Trash2 />
                    </Button>
                  </div>
                </div>
              </li>
            );
          })}
        </ol>
      )}
    </Card>
  );
}
