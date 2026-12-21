import { notifyManager, useQueryClient } from "@tanstack/react-query";
import { type ComponentProps, type ReactNode, useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import {
  Controller,
  type DefaultValues,
  type FieldPath,
  type FieldValues,
  FormProvider,
  get,
  set,
  useForm,
  useFormContext,
  type UseFormReturn,
} from "react-hook-form";
import { toast } from "sonner";

import { Button } from "@/components/ui/button";
import { Notice } from "@/components/ui/card";
import {
  Checkbox,
  Input,
  LinesInput,
  NumberInput,
  type NumberProps,
  Radio,
  Select,
  Textarea,
} from "@/components/ui/controls";
import { DateInput } from "@/components/ui/date-input";
import { ApiError, refresh, useCrash, useWhere } from "@/lib/api";
import { cn } from "@/lib/utils";

type FormProps<T extends FieldValues, R> = {
  values: T;
  save: (values: T) => Promise<R>;
  onSaved?: (result: R, values: T) => void;
  /** What to say once it is saved. */
  done?: string;
  submit?: string;
  cancel?: ReactNode | ((isDirty: boolean) => ReactNode);
  disabled?: boolean;
  children: ReactNode | ((form: UseFormReturn<T>) => ReactNode);
};

/** The server does not know in which group of a form a field is. */
function fieldOf(name: string): string | undefined {
  const names = [...document.querySelectorAll<HTMLInputElement>("form [name]")].map(({ name }) => name);
  return names.find((field) => field === name) ?? names.find((field) => field.endsWith(`.${name}`));
}

type Change = [path: string, value: unknown];

const isRecord = (value: unknown): value is Record<string, unknown> =>
  Object.prototype.toString.call(value) === "[object Object]";

/** A copy that can be changed without changing the original. Files stay what they are. */
const copyOf = (value: unknown): unknown =>
  Array.isArray(value)
    ? value.map(copyOf)
    : isRecord(value)
      ? Object.fromEntries(Object.entries(value).map(([key, item]) => [key, copyOf(item)]))
      : value;

/** Where `after` differs from `before`: field by field, and item by item in lists of the same length. */
function changesOf(before: unknown, after: unknown, path = ""): Change[] {
  const isList = Array.isArray(before) && Array.isArray(after) && before.length === after.length;
  if (isList || (isRecord(before) && isRecord(after))) {
    return Object.entries(after as object).flatMap(([key, value]: [string, unknown]) =>
      changesOf((before as Record<string, unknown>)[key], value, path ? `${path}.${key}` : key),
    );
  }
  return Object.is(before, after) ? [] : [[path, after]];
}

/** A form whose problems are found by the server, and shown next to the field they are about. */
export function ApiForm<T extends FieldValues, R>(props: FormProps<T, R>) {
  const { values, save, onSaved, done = "Saved", submit = "Save changes", cancel } = props;
  const client = useQueryClient();
  const where = useWhere();
  const crash = useCrash();
  const form = useForm<T>({ defaultValues: values as DefaultValues<T> });
  const { isDirty, isSubmitting } = form.formState;
  // From the click until the form has what the server made of it. `isSubmitting` ends earlier, as
  // the form is reset to what was saved before that is loaded again.
  const [saving, setSaving] = useState(false);
  const busy = isSubmitting || saving;
  // What the form shows where nothing has been changed here.
  const base = useRef<unknown>(values);
  /** Shows `next`, with what has been changed here on top. */
  const restart = (next: T, changes: Change[]) => {
    base.current = next;
    form.reset(next as DefaultValues<T>);
    for (const [path, value] of changes) {
      form.setValue(path as FieldPath<T>, value as T[FieldPath<T>], { shouldDirty: true });
    }
  };
  // What was changed elsewhere is taken over, except where somebody has changed it here.
  const latest = useRef(values);
  useLayoutEffect(() => {
    latest.current = values;
  });
  const shown = useRef(JSON.stringify(values));
  const takeOver = () => {
    const next = JSON.stringify(latest.current);
    if (shown.current === next) return;
    shown.current = next;
    restart(latest.current, changesOf(base.current, form.getValues()));
  };
  useEffect(() => {
    if (!busy) takeOver();
  });
  const [problem, setProblem] = useState<string[]>([]);
  const element = useRef<HTMLFormElement>(null);
  useEffect(() => {
    // Fields are only marked once the problem has been rendered.
    if (problem.length > 0) element.current?.querySelector<HTMLElement>("[aria-invalid=true]")?.focus();
  }, [problem]);
  const send = async (values: T) => {
    setSaving(true);
    try {
      await sendNow(values);
    } finally {
      setSaving(false);
    }
  };
  const sendNow = async (values: T) => {
    setProblem([]);
    const started = where();
    try {
      const result = await save(values);
      // Typed while it was being saved, so this is still to be done.
      const typed = changesOf(values, form.getValues());
      const saved = copyOf(values) as T;
      // Passwords and files are not kept once they are saved.
      const secrets = element.current?.querySelectorAll<HTMLInputElement>("input[type=password], input[type=file]");
      for (const input of secrets ?? []) {
        if (typed.some(([path]) => path === input.name)) continue;
        set(saved, input.name, input.type === "file" ? null : "");
        input.value = "";
      }
      restart(saved, typed);
      if (done) toast.success(done);
      await refresh(client);
      // What the server made of it reaches this form in TanStack's next batch. Until it is here, a
      // second save would send new rows without the ids they were given.
      await new Promise((resolve) => notifyManager.schedule(() => resolve(null)));
      takeOver();
      // Unless somebody has gone elsewhere meanwhile.
      if (where() === started) onSaved?.(result, values);
    } catch (error) {
      if (!(error instanceof ApiError)) return crash(error);
      const { message, fields } = error.problem;
      const elsewhere: string[] = [];
      for (const [name, text] of Object.entries(fields)) {
        // Only some kinds of an object have all fields.
        const field = fieldOf(name);
        if (field) {
          form.setError(field as FieldPath<T>, { type: "server", message: text });
        } else {
          elsewhere.push(`${name.replaceAll("_", " ")}: ${text}`);
        }
      }
      setProblem([message, ...elsewhere]);
    }
  };
  return (
    <FormProvider {...form}>
      <form ref={element} onSubmit={(event) => void form.handleSubmit(send)(event)} noValidate>
        {problem.length > 0 && (
          <Notice kind="error">
            {problem.map((line) => (
              <p key={line}>{line}</p>
            ))}
          </Notice>
        )}
        <fieldset disabled={props.disabled} className="contents">
          {typeof props.children === "function" ? props.children(form) : props.children}
        </fieldset>
        {!props.disabled && (
          <div className="sticky bottom-0 z-10 flex flex-wrap items-center justify-end gap-3 bg-background/95 py-4 in-[[role=dialog]]:bg-card/95">
            {typeof cancel === "function" ? cancel(isDirty) : cancel}
            <Button type="submit" variant="primary" className="min-w-36" busy={busy}>
              {submit}
            </Button>
          </div>
        )}
      </form>
    </FormProvider>
  );
}

type RowProps = { label: ReactNode; required?: boolean; children: ReactNode; htmlFor?: string };

/** A label and what belongs to it. */
export function Row({ label, required, children, htmlFor }: RowProps) {
  const Label = htmlFor ? "label" : "span";
  return (
    <div className="grid gap-x-6 gap-y-1.5 border-b py-3 md:grid-cols-[14rem_minmax(0,1fr)]">
      <Label htmlFor={htmlFor} className={cn("font-medium md:pt-3", !label && "max-md:hidden")}>
        {label}
        {required && (
          <span className="ms-0.5 text-destructive" aria-hidden>
            *
          </span>
        )}
      </Label>
      <div className="min-w-0">{children}</div>
    </div>
  );
}

type FieldProps = {
  name: string;
  label: ReactNode;
  required?: boolean;
  /** Follows the control: a unit, for example. */
  suffix?: ReactNode;
  disabled?: boolean;
};

/** What a control needs to show the problem the server has found. */
export function useField(name: string) {
  const id = useId();
  const { formState } = useFormContext();
  const message = (get(formState.errors, name) as { message?: string } | undefined)?.message;
  const errorId = `${id}-error`;
  return {
    id,
    error: message && (
      <p id={errorId} className="mt-1 text-[0.8125rem] text-destructive">
        {message}
      </p>
    ),
    control: {
      id,
      "aria-invalid": message ? (true as const) : undefined,
      "aria-describedby": message ? errorId : undefined,
    },
  };
}

function WithSuffix({ suffix, children }: { suffix?: ReactNode; children: ReactNode }) {
  // A suffix can come and go while somebody types. The box around has to stay, or the field
  // would be replaced by a new one without the focus.
  return (
    <div className="flex flex-wrap items-center gap-2">
      {children}
      {suffix && <span className="text-muted-foreground">{suffix}</span>}
    </div>
  );
}

type TextProps = FieldProps &
  Pick<ComponentProps<"input">, "type" | "autoComplete" | "placeholder" | "className" | "autoFocus">;

export function TextRow({ name, label, required, suffix, className, ...input }: TextProps) {
  const { register } = useFormContext();
  const { id, error, control } = useField(name);
  return (
    <Row label={label} required={required} htmlFor={id}>
      <WithSuffix suffix={suffix}>
        <Input
          {...register(name)}
          {...control}
          {...input}
          aria-required={required}
          className={cn("max-w-xl", className)}
        />
      </WithSuffix>
      {error}
    </Row>
  );
}

export function AreaRow({ name, label, required, code, rows }: FieldProps & { code?: boolean; rows?: number }) {
  const { register } = useFormContext();
  const { id, error, control } = useField(name);
  return (
    <Row label={label} required={required} htmlFor={id}>
      <Textarea
        {...register(name)}
        {...control}
        rows={rows}
        aria-required={required}
        spellCheck={!code}
        className={cn(code && "font-mono text-[0.8125rem]")}
      />
      {error}
    </Row>
  );
}

type NumberRowProps = FieldProps &
  Pick<NumberProps<number | null>, "min" | "max" | "decimals" | "placeholder"> & {
    /** Can be left empty. Otherwise an empty box is the least there can be. */
    optional?: boolean;
  };

export function NumberField({
  name,
  label,
  ...limits
}: { name: string; label: string } & Pick<
  NumberProps<number | null>,
  "min" | "max" | "decimals" | "disabled" | "className" | "placeholder"
>) {
  const { control } = useFormContext();
  const field = useField(name);
  return (
    <>
      <Controller
        name={name}
        control={control}
        render={({ field: { ref, value, ...input } }) => (
          <NumberInput
            {...limits}
            {...input}
            {...field.control}
            ref={ref}
            value={value ?? null}
            empty={null}
            aria-label={label}
          />
        )}
      />
      {field.error}
    </>
  );
}

export function NumberRow(props: NumberRowProps) {
  const { name, label, required, suffix, disabled, optional, min = 0, ...limits } = props;
  const { control } = useFormContext();
  const field = useField(name);
  return (
    <Row label={label} required={required} htmlFor={field.id}>
      <WithSuffix suffix={suffix}>
        <Controller
          name={name}
          control={control}
          render={({ field: { ref, value, ...input } }) => (
            <NumberInput
              {...limits}
              {...input}
              {...field.control}
              ref={ref}
              min={min}
              empty={optional ? null : min}
              disabled={disabled}
              value={value ?? null}
              aria-required={required}
            />
          )}
        />
      </WithSuffix>
      {field.error}
    </Row>
  );
}

type Options = readonly (readonly [string, string])[];

export function SelectRow({ name, label, required, options, disabled }: FieldProps & { options: Options }) {
  const { control: form } = useFormContext();
  const { id, error, control } = useField(name);
  return (
    <Row label={label} required={required} htmlFor={id}>
      <Controller
        name={name}
        control={form}
        // Controlled, so that a value whose option only comes with a later answer is still chosen.
        render={({ field: { value, ...input } }) => (
          <Select {...input} {...control} value={(value as string | null) ?? ""} disabled={disabled}>
            {options.map(([value, text]) => (
              <option key={value} value={value}>
                {text}
              </option>
            ))}
          </Select>
        )}
      />
      {error}
    </Row>
  );
}

export function RadioRow({ name, label, options }: FieldProps & { options: Options }) {
  const { register } = useFormContext();
  const { error } = useField(name);
  return (
    <Row label={label}>
      <div role="radiogroup" aria-label={typeof label === "string" ? label : name} className="flex flex-col gap-3 py-1 md:py-3">
        {options.map(([value, text]) => (
          <label key={value} className="flex items-center gap-2">
            <Radio {...register(name)} value={value} />
            {text}
          </label>
        ))}
      </div>
      {error}
    </Row>
  );
}

/** A single yes or no. The box is below the other controls, and before its text on phones. */
export function SwitchRow({ label, error, children }: { label: ReactNode; error?: ReactNode; children: ReactNode }) {
  return (
    <div className="border-b py-3">
      <label className="flex min-h-11 w-fit flex-row-reverse items-center justify-end gap-x-2 md:grid md:grid-cols-[14rem_auto] md:gap-x-6">
        <span className="font-medium">{label}</span>
        {children}
      </label>
      {error && <div className="md:ps-62">{error}</div>}
    </div>
  );
}

export function CheckRow({ name, label, disabled }: Omit<FieldProps, "required" | "suffix">) {
  const { register } = useFormContext();
  const { error, control } = useField(name);
  return (
    <SwitchRow label={label} error={error}>
      <Checkbox {...register(name)} {...control} disabled={disabled} />
    </SwitchRow>
  );
}

export function DateRow({ name, label, required }: FieldProps) {
  const { control } = useFormContext();
  const field = useField(name);
  return (
    <Row label={label} required={required} htmlFor={field.id}>
      <Controller
        name={name}
        control={control}
        render={({ field: { value, onChange } }) => (
          <DateInput
            id={field.id}
            // Lets problems that the server finds with the date be shown here.
            name={name}
            value={value ?? null}
            onChange={onChange}
            invalid={!!field.error}
            aria-describedby={field.control["aria-describedby"]}
          />
        )}
      />
      {field.error}
    </Row>
  );
}

/** Addresses, hosts and the like: one per line. */
export function LinesRow({ name, label }: FieldProps) {
  const { control } = useFormContext();
  const field = useField(name);
  return (
    <Row label={label} htmlFor={field.id}>
      <Controller
        name={name}
        control={control}
        render={({ field: { value, ...input } }) => (
          <LinesInput {...field.control} {...input} value={value as string[]} />
        )}
      />
      {field.error}
    </Row>
  );
}

/** A file to upload. It is part of the form like everything else. */
export function FileRow({ name, label, required, accept }: FieldProps & { accept: string }) {
  const { control } = useFormContext();
  const field = useField(name);
  return (
    <Row label={label} required={required} htmlFor={field.id}>
      <Controller
        name={name}
        control={control}
        render={({ field: { onChange, onBlur, ref } }) => (
          <input
            {...field.control}
            type="file"
            name={name}
            ref={ref}
            accept={accept}
            required={required}
            onBlur={onBlur}
            onChange={(event) => onChange(event.target.files?.[0] ?? null)}
            className="max-w-full text-sm file:me-3 file:h-11 file:cursor-pointer file:rounded-sm file:border file:border-solid file:border-input file:bg-card file:px-4 file:font-semibold file:text-foreground"
          />
        )}
      />
      {field.error}
    </Row>
  );
}

const UNITS = [
  { label: "hours", seconds: 3600 },
  { label: "minutes", seconds: 60 },
  { label: "seconds", seconds: 1 },
] as const;

/** A number of seconds, entered as hours, minutes and seconds. */
export function DurationRow({ name, label }: FieldProps) {
  const { control } = useFormContext();
  const field = useField(name);
  return (
    <Row label={label}>
      <Controller
        name={name}
        control={control}
        render={({ field: { value, onChange, ref } }) => {
          const total = (value as number | null) ?? 0;
          let rest = total;
          return (
            <div role="group" aria-label={String(label)} className="flex flex-wrap items-center gap-2">
              {UNITS.map((unit, index) => {
                const amount = Math.floor(rest / unit.seconds);
                rest -= amount * unit.seconds;
                return (
                  <label key={unit.label} className="flex items-center gap-2">
                    <NumberInput
                      className="w-20"
                      min={0}
                      max={index === 0 ? 100_000 : 59}
                      name={index === 0 ? name : undefined}
                      ref={index === 0 ? ref : undefined}
                      aria-invalid={field.control["aria-invalid"]}
                      aria-describedby={field.control["aria-describedby"]}
                      value={amount}
                      empty={0}
                      onChange={(next) => onChange(total + (next - amount) * unit.seconds)}
                    />
                    <span className="text-muted-foreground">{unit.label}</span>
                  </label>
                );
              })}
            </div>
          );
        }}
      />
      {field.error}
    </Row>
  );
}

/** How often a viewer sees something. 0 is as often as possible. */
export function CapFields({ children }: { children?: ReactNode }) {
  return (
    <>
      <NumberRow name="total_cap" label="Limit views to" suffix="in total" />
      <NumberRow name="session_cap" label="Limit views to" suffix="per session" />
      <DurationRow name="block_seconds" label="Reset view counters after" />
      {children}
    </>
  );
}
