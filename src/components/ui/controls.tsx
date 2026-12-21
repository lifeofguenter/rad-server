import { type ComponentProps, type ReactNode, useState } from "react";

import { cn } from "@/lib/utils";

const CONTROL =
  "font-normal text-foreground rounded-sm border border-input bg-card px-3 text-sm placeholder:text-muted-foreground disabled:opacity-60 aria-invalid:border-destructive";

export function Input({ className, ...props }: ComponentProps<"input">) {
  return <input type="text" {...props} className={cn(CONTROL, "h-11 w-full", className)} />;
}

export function Textarea({ className, ...props }: ComponentProps<"textarea">) {
  return <textarea rows={4} {...props} className={cn(CONTROL, "w-full py-2.5", className)} />;
}

/** The browser's own select box works with every keyboard, phone and screen reader. */
export function Select({ className, ...props }: ComponentProps<"select">) {
  return (
    <select
      {...props}
      className={cn(
        CONTROL,
        "h-11 max-w-full appearance-none bg-(image:--chevron) bg-size-[1rem] bg-position-[right_0.75rem_center] bg-no-repeat pe-9",
        className,
      )}
    />
  );
}

export function Checkbox({ className, ...props }: ComponentProps<"input">) {
  return (
    <input {...props} type="checkbox" className={cn("size-4 shrink-0 accent-primary", className)} />
  );
}

export function Radio({ className, ...props }: ComponentProps<"input">) {
  return (
    <input {...props} type="radio" className={cn("size-4 shrink-0 accent-primary", className)} />
  );
}

type ChoicesProps<T extends string> = {
  label: string;
  choices: readonly (readonly [T, ReactNode])[];
  value: T | null;
  onChange: (value: T) => void;
  className?: string;
  children?: ReactNode;
};

/** A few choices that are all visible, such as the measures of a chart. */
export function Choices<T extends string>(props: ChoicesProps<T>) {
  const { label, choices, value, onChange, className, children } = props;
  return (
    <div role="group" aria-label={label} className={cn("flex flex-wrap gap-x-6", className)}>
      {choices.map(([choice, text]) => (
        <button
          key={choice}
          type="button"
          aria-pressed={choice === value}
          className={CHOICE}
          onClick={() => onChange(choice)}
        >
          {text}
        </button>
      ))}
      {children}
    </div>
  );
}

/** Looks the same in a row of choices that are not all of the same kind. */
export const CHOICE =
  "inline-flex min-h-11 items-center gap-1.5 text-secondary-foreground hover:text-foreground aria-pressed:font-semibold aria-pressed:text-foreground aria-pressed:shadow-[inset_0_-2px_0_var(--primary)]";

/** A control above a list, with its name above it. */
export function Filter({ label, className, children }: { label: string; className?: string; children: ReactNode }) {
  return (
    <label className={cn("flex flex-col gap-1 text-[0.8125rem] font-medium text-secondary-foreground", className)}>
      {label}
      {children}
    </label>
  );
}

export type NumberProps<Empty extends number | null> = Omit<
  ComponentProps<"input">,
  "value" | "onChange" | "type" | "min" | "max"
> & {
  value: number | null;
  /** What an empty box stands for, so the only value besides numbers that it gives. */
  empty: Empty;
  onChange: (value: number | Empty) => void;
  min?: number;
  max?: number;
  decimals?: number;
};

/**
 * Reads what people type or paste for a number: "1,000", " 12 ", "3.5" or "3,5". Without
 * `grouped`, no number reaches a thousand, so "13,405" is 13.405.
 */
export function parseNumber(text: string, decimals: number, grouped = true): number | null {
  const typed = text.replace(/[\s_']/g, "");
  const isGrouped = grouped && /^-?[1-9]\d{0,2}(,\d{3})+(\.\d*)?$/.test(typed);
  const isDecimal = /^-?\d*,\d*$/.test(typed);
  const digits = isGrouped ? typed.replaceAll(",", "") : isDecimal ? typed.replace(",", ".") : typed;
  if (!/^-?(\d+\.?\d*|\.\d+)$/.test(digits)) return null;
  const value = Number(digits);
  return Number.isFinite(value) ? Number(value.toFixed(decimals)) : null;
}

/** A text box for numbers. Nothing that cannot be read ever reaches the form. */
export function NumberInput<Empty extends number | null>(props: NumberProps<Empty>) {
  const { value, onChange, min, max, decimals = 0, empty, className, onBlur, ...rest } = props;
  const [text, setText] = useState(value === null ? "" : String(value));
  const [last, setLast] = useState(value);
  const grouped = Math.max(-(min ?? -Infinity), max ?? Infinity) >= 1000;
  const parse = (text: string) => parseNumber(text, decimals, grouped);
  if (last !== value) {
    setLast(value);
    // Only what came from somewhere else replaces the text, so that "1." can become "1.5".
    const typed = text.trim() === "" ? empty : parse(text);
    if (typed !== value) setText(String(value ?? ""));
  }
  const clamp = (number: number) => Math.min(max ?? number, Math.max(min ?? number, number));
  return (
    <Input
      {...rest}
      inputMode={decimals > 0 ? "decimal" : "numeric"}
      autoComplete="off"
      value={text}
      className={cn("w-32 text-end tabular-nums", className)}
      onChange={(event) => {
        setText(event.target.value);
        const number = parse(event.target.value);
        if (number !== null) onChange(clamp(number));
        else if (event.target.value.trim() === "") onChange(empty);
      }}
      onBlur={(event) => {
        setText(value === null ? "" : String(value));
        onBlur?.(event);
      }}
    />
  );
}

type LinesProps = Omit<ComponentProps<"textarea">, "value" | "onChange" | "defaultValue"> & {
  value: string[];
  onChange: (lines: string[]) => void;
};

const parseLines = (text: string) =>
  text.split("\n").flatMap((line) => line.trim() || []);

/** One value per line. Empty lines do not count. */
export function LinesInput({ value, onChange, className, ...props }: LinesProps) {
  const joined = value.join("\n");
  const [text, setText] = useState(joined);
  const [last, setLast] = useState(joined);
  if (last !== joined) {
    setLast(joined);
    // Only what came from somewhere else replaces the text, so that a new line can be begun.
    if (parseLines(text).join("\n") !== joined) setText(joined);
  }
  return (
    <Textarea
      {...props}
      spellCheck={false}
      className={cn("font-mono text-[0.8125rem]", className)}
      value={text}
      onChange={(event) => {
        setText(event.target.value);
        onChange(parseLines(event.target.value));
      }}
    />
  );
}
