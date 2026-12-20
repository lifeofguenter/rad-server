import { Command } from "cmdk";
import { Check, ChevronDown, X } from "lucide-react";
import { type ReactNode, useState } from "react";

import { Button } from "@/components/ui/button";
import { Panel } from "@/components/ui/overlay";
import { cn } from "@/lib/utils";

export type Choice<T extends string | number> = { value: T; label: string; group?: string };

type ListProps<T extends string | number> = {
  choices: Choice<T>[];
  label: string;
  isChosen: (value: T) => boolean;
  onChoose: (value: T) => void;
  onSearch?: (text: string) => void;
};

function ChoiceList<T extends string | number>(props: ListProps<T>) {
  const { choices, label, isChosen, onChoose, onSearch } = props;
  const groups = Map.groupBy(choices, (choice) => choice.group ?? "");
  const items = (choices: Choice<T>[]): ReactNode =>
    choices.map((choice) => (
      <Command.Item
        key={choice.value}
        value={`${choice.label} ${choice.value}`}
        onSelect={() => onChoose(choice.value)}
        className="flex cursor-pointer items-center gap-2 rounded-sm px-2 py-2 data-[selected=true]:bg-foreground/8"
      >
        <Check className={cn("size-4 shrink-0", !isChosen(choice.value) && "invisible")} aria-hidden />
        <span className="min-w-0 truncate">{choice.label}</span>
      </Command.Item>
    ));
  return (
    // The server searches by itself.
    <Command label={label} shouldFilter={!onSearch}>
      <Command.Input
        placeholder="Search"
        onValueChange={onSearch}
        className="mb-1 h-10 w-full rounded-sm border border-input bg-card px-3 text-sm placeholder:text-muted-foreground"
      />
      <Command.List className="max-h-72 overflow-y-auto">
        <Command.Empty className="px-3 py-4 text-center text-sm text-muted-foreground">
          Nothing found
        </Command.Empty>
        {[...groups].map(([group, choices]) =>
          group ? (
            <Command.Group
              key={group}
              heading={group}
              className="[&_[cmdk-group-heading]]:px-2 [&_[cmdk-group-heading]]:py-1 [&_[cmdk-group-heading]]:text-xs [&_[cmdk-group-heading]]:font-semibold [&_[cmdk-group-heading]]:text-muted-foreground"
            >
              {items(choices)}
            </Command.Group>
          ) : (
            items(choices)
          ),
        )}
      </Command.List>
    </Command>
  );
}

type SingleProps<T extends string | number> = {
  id?: string;
  label: string;
  choices: Choice<T>[];
  value: T | null;
  onChange: (value: T) => void;
  onSearch?: (text: string) => void;
  className?: string;
  disabled?: boolean;
  /** Precedes the choice. */
  before?: ReactNode;
};

/** One of many choices, with a search box. */
export function Combobox<T extends string | number>(props: SingleProps<T>) {
  const { id, label, choices, value, onChange, onSearch, className, disabled, before } = props;
  const [open, setOpen] = useState(false);
  const chosen = choices.find((choice) => choice.value === value);
  const change = (open: boolean) => {
    setOpen(open);
    // The text is gone with the box, so everything is listed again.
    if (!open) onSearch?.("");
  };
  return (
    <Panel
      open={open}
      onOpenChange={change}
      className="w-80"
      trigger={
        <Button
          id={id}
          disabled={disabled}
          aria-label={chosen ? `${label}: ${chosen.label}` : label}
          className={cn("w-72 max-w-full justify-between bg-card px-3 font-normal text-foreground", className)}
        >
          {/* With a space, what one sees reads like the name of the button. */}
          {before}{" "}
          <span className="truncate">{chosen?.label ?? label}</span>
          <ChevronDown aria-hidden />
        </Button>
      }
    >
      <ChoiceList
        label={label}
        choices={choices}
        onSearch={onSearch}
        isChosen={(choice) => choice === value}
        onChoose={(choice) => {
          onChange(choice);
          change(false);
        }}
      />
    </Panel>
  );
}

type ManyProps<T extends string | number> = {
  label: string;
  choices: Choice<T>[];
  values: T[];
  onChange: (values: T[]) => void;
  disabled?: boolean;
};

/** Several of many choices. The chosen ones are listed and can be removed one by one. */
export function MultiCombobox<T extends string | number>(props: ManyProps<T>) {
  const { label, choices, values, onChange, disabled } = props;
  const names = new Map(choices.map((choice) => [choice.value, choice.label]));
  const remove = (value: T) => onChange(values.filter((other) => other !== value));
  return (
    <div className="flex flex-col items-start gap-2">
      <Panel
        className="w-80"
        trigger={
          <Button disabled={disabled} className="w-72 max-w-full justify-between bg-card px-3 font-normal">
            <span>{label}</span>
            <ChevronDown aria-hidden />
          </Button>
        }
      >
        <ChoiceList
          label={label}
          choices={choices}
          isChosen={(value) => values.includes(value)}
          onChoose={(value) =>
            values.includes(value) ? remove(value) : onChange([...values, value])
          }
        />
      </Panel>
      {values.length > 0 && (
        <ul className="flex flex-wrap gap-1.5">
          {values.map((value) => (
            <li
              key={value}
              className="flex items-center gap-1 rounded-sm border border-input ps-3 pe-1 text-[0.8125rem]"
            >
              {names.get(value) ?? value}
              <button
                type="button"
                aria-label={`Remove ${names.get(value) ?? value}`}
                className="grid size-6 place-items-center rounded-sm hover:bg-foreground/8"
                onClick={() => remove(value)}
              >
                <X className="size-3.5" aria-hidden />
              </button>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
