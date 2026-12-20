import { CalendarDays } from "lucide-react";
import { useState } from "react";
import { DayPicker } from "react-day-picker";

import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/controls";
import { Panel } from "@/components/ui/overlay";
import { today } from "@/lib/format";
import { useSession } from "@/lib/session";
import { cn } from "@/lib/utils";

/** The first days of a month are complete too, but somebody may be about to type a later one. */
const isComplete = (text: string) => /^\s*\d{4}-\d{2}-\d{2}\s*$/.test(text);

/** A day as YYYY-MM-DD, if the text is one. */
export function parseDay(text: string): string | null {
  const match = /^\s*(\d{4})-(\d{1,2})-(\d{1,2})\s*$/.exec(text);
  if (!match) return null;
  const [, year, month, day] = match as unknown as [string, string, string, string];
  const date = new Date(Date.UTC(Number(year), Number(month) - 1, Number(day)));
  const isSame = date.getUTCMonth() === Number(month) - 1 && date.getUTCDate() === Number(day);
  return isSame ? date.toISOString().slice(0, 10) : null;
}

const toDate = (day: string) => {
  const [year, month, date] = day.split("-").map(Number) as [number, number, number];
  return new Date(year, month - 1, date);
};

const toDay = (date: Date) => {
  const two = (value: number) => String(value).padStart(2, "0");
  return `${date.getFullYear()}-${two(date.getMonth() + 1)}-${two(date.getDate())}`;
};

type Props = {
  id?: string;
  name?: string;
  value: string | null;
  onChange: (day: string | null) => void;
  invalid?: boolean;
  disabled?: boolean;
  "aria-label"?: string;
  "aria-describedby"?: string;
};

const DAY = "size-8 rounded-sm text-center text-sm hover:bg-foreground/8";

/** Days are typed or picked. An unfinished day changes nothing. */
export function DateInput({ value, onChange, invalid, disabled, ...props }: Props) {
  const { preferences } = useSession();
  const [text, setText] = useState(value ?? "");
  const [open, setOpen] = useState(false);
  const [last, setLast] = useState(value);
  if (last !== value) {
    setLast(value);
    setText(value ?? "");
  }
  const finish = () => {
    const day = parseDay(text);
    if (day && day !== value) onChange(day);
    else setText(value ?? "");
  };
  return (
    <div className="flex items-center gap-1">
      <Input
        {...props}
        value={text}
        disabled={disabled}
        placeholder="YYYY-MM-DD"
        autoComplete="off"
        className="w-32 tabular-nums"
        aria-invalid={invalid || undefined}
        onChange={(event) => {
          setText(event.target.value);
          const day = isComplete(event.target.value) && parseDay(event.target.value);
          if (day) onChange(day);
          else if (event.target.value.trim() === "") onChange(null);
        }}
        onBlur={finish}
        // Enter saves a form without leaving the field.
        onKeyDown={(event) => event.key === "Enter" && finish()}
      />
      <Panel
        open={open}
        onOpenChange={setOpen}
        className="p-3"
        trigger={
          <Button variant="ghost" size="icon" aria-label="Calendar" disabled={disabled}>
            <CalendarDays />
          </Button>
        }
      >
        <DayPicker
          mode="single"
          required
          autoFocus
          weekStartsOn={(preferences.week_start_day % 7) as 0 | 1 | 2 | 3 | 4 | 5 | 6}
          today={toDate(today(preferences.timezone))}
          selected={value ? toDate(value) : undefined}
          defaultMonth={value ? toDate(value) : undefined}
          onSelect={(date) => {
            onChange(toDay(date));
            setOpen(false);
          }}
          classNames={{
            root: "relative",
            nav: "absolute end-0 top-0 flex gap-1",
            button_previous: "grid size-7 place-items-center rounded-sm hover:bg-foreground/8",
            button_next: "grid size-7 place-items-center rounded-sm hover:bg-foreground/8",
            chevron: "size-4 fill-current",
            month_caption: "flex h-7 items-center px-1 font-semibold",
            weekday: "size-8 text-xs font-medium text-muted-foreground",
            day_button: cn(DAY),
            selected: "rounded-sm bg-primary text-primary-foreground",
            today: "font-bold",
            outside: "text-muted-foreground",
          }}
        />
      </Panel>
    </div>
  );
}
