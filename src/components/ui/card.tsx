import { CircleAlert, CircleCheck, Info, TriangleAlert } from "lucide-react";
import { type ReactNode, useId } from "react";

import { cn } from "@/lib/utils";

type CardProps = { title?: ReactNode; actions?: ReactNode; className?: string; children: ReactNode };

/** A part of a page. It begins with a line and lies flat on the page. */
export function Card({ title, actions, className, children }: CardProps) {
  const id = useId();
  return (
    <section
      className="mb-9 min-w-0 border-t-2 border-foreground last:mb-0"
      aria-labelledby={title ? id : undefined}
    >
      {(title || actions) && (
        <header className="flex flex-wrap items-center justify-between gap-x-6 pt-1.5">
          <h2 id={id} className="py-2.5 font-display text-lg leading-6 font-bold">
            {title}
          </h2>
          {actions}
        </header>
      )}
      <div className={className}>{children}</div>
    </section>
  );
}

/** States differ by shape as well as by color. */
const MARKS = {
  success: "rounded-full bg-success",
  warning: "bg-warning",
  info: "rounded-full border-2 border-muted-foreground",
  neutral: "rounded-full bg-muted-foreground",
  destructive: "rotate-45 bg-destructive",
};

export type Tone = keyof typeof MARKS;

/** The state something is in. */
export function Status({ tone, children }: { tone: Tone; children: ReactNode }) {
  return (
    <span className="inline-flex items-center gap-2 whitespace-nowrap">
      <span aria-hidden className={cn("size-2 shrink-0", MARKS[tone])} />
      {children}
    </span>
  );
}

/** A short remark next to something. */
export function Badge({ children }: { children: ReactNode }) {
  return (
    <span className="inline-flex h-5.5 items-center rounded-sm border border-input px-1.5 text-xs font-medium whitespace-nowrap text-secondary-foreground">
      {children}
    </span>
  );
}

const NOTICES = {
  error: { icon: CircleAlert, line: "border-s-destructive", color: "text-destructive" },
  warning: { icon: TriangleAlert, line: "border-s-warning", color: "text-warning" },
  success: { icon: CircleCheck, line: "border-s-success", color: "text-success" },
  info: { icon: Info, line: "border-s-muted-foreground", color: "text-muted-foreground" },
};

export function Notice({ kind, children }: { kind: keyof typeof NOTICES; children: ReactNode }) {
  const { icon: Icon, line, color } = NOTICES[kind];
  return (
    <div
      role={kind === "error" || kind === "warning" ? "alert" : "status"}
      className={cn("mb-6 flex items-start gap-3 rounded-sm border border-s-3 bg-card px-4 py-3", line)}
    >
      <Icon className={cn("mt-px size-4.5 shrink-0", color)} aria-hidden />
      <div className="min-w-0 break-words">{children}</div>
    </div>
  );
}

export function Empty({ children }: { children: ReactNode }) {
  return (
    <div className="flex flex-col items-center gap-4 border-b px-6 py-12 text-center text-muted-foreground">
      {children}
    </div>
  );
}
