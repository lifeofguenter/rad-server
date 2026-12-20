import { formatPercent } from "@/lib/format";

export type Kpi = {
  title: string;
  /** As it is shown. */
  value: string;
  /** Of the period before, if there is something to compare with. */
  change?: { now: number; before: number; isRatio?: boolean };
};

/** How much more or less there is than before. The difference of two ratios is in points. */
export function changeOf({ now, before, isRatio }: NonNullable<Kpi["change"]>): string | null {
  if (before <= 0) return null;
  const change = isRatio ? now - before : now / before - 1;
  const size = isRatio ? `${Math.abs(change * 100).toFixed(2)} pt` : formatPercent(Math.abs(change), 1);
  if (!/[1-9]/.test(size)) return `±${size}`;
  return `${change > 0 ? "+" : "−"}${size}`;
}

/** The most important figures of a page in one row. `before` names what they are compared with. */
export function Kpis({ items, before }: { items: Kpi[]; before?: string }) {
  const longest = Math.max(...items.map(({ value }) => value.length));
  return (
    <dl className="mb-9 grid grid-cols-[repeat(auto-fit,minmax(min(11rem,100%),1fr))] overflow-hidden border-t-2 border-b border-t-foreground">
      {items.map(({ title, value, change }) => {
        const text = change && changeOf(change);
        return (
          <div key={title} className="@container px-4 py-5 sm:px-6 shadow-[-1px_0_0_var(--border),0_-1px_0_var(--border)]">
            <dt className="text-[0.8125rem] font-medium text-secondary-foreground">{title}</dt>
            <dd>
              {/* Long numbers become smaller. Cut off, they would be wrong. */}
              <div
                className="my-1 font-display leading-10 font-bold tracking-[-0.01em] whitespace-nowrap tabular-nums"
                style={{ fontSize: `min(2rem, ${Math.floor(150 / longest)}cqi)` }}
              >
                {value}
              </div>
              {before && (
                <div className="min-h-5 text-[0.8125rem] text-muted-foreground">
                  {text && (
                    <>
                      <span
                        className={
                          text.startsWith("+")
                            ? "font-semibold text-success"
                            : text.startsWith("−")
                              ? "font-semibold text-warning"
                              : "font-semibold"
                        }
                      >
                        {text}
                      </span>{" "}
                      vs {before}
                    </>
                  )}
                </div>
              )}
            </dd>
          </div>
        );
      })}
    </dl>
  );
}
