import {
  Area,
  AreaChart,
  CartesianGrid,
  ReferenceLine,
  ResponsiveContainer,
  Tooltip,
  XAxis,
  YAxis,
} from "recharts";

type Props = {
  label: string;
  points: { name: string; value: number }[];
  average: number;
  format: (value: number) => string;
  /** Short form for the axis. */
  formatTick: (value: number) => string;
};

const TICK = { fill: "var(--muted-foreground)", fontSize: "0.75rem" };

/** One measure over time. A table with the same numbers is below it, or linked next to it. */
export default function HistoryChart({ label, points, average, format, formatTick }: Props) {
  const highest = points.reduce((best, point) => (point.value > best.value ? point : best), {
    name: "",
    value: 0,
  });
  return (
    <div
      role="img"
      aria-label={`${label}: average ${format(average)}, highest ${format(highest.value)} (${highest.name || "-"})`}
      className="pt-2 pb-4"
    >
      <p className="mb-2 flex items-center justify-end gap-2 text-xs text-muted-foreground tabular-nums">
        <span className="w-6 border-t-[1.5px] border-dashed border-muted-foreground" />
        Average {format(average)}
      </p>
      <ResponsiveContainer width="100%" height={240}>
        <AreaChart data={points} accessibilityLayer={false} margin={{ top: 8, right: 12, bottom: 0, left: 0 }}>
          <CartesianGrid vertical={false} stroke="var(--border)" />
          <XAxis
            dataKey="name"
            tick={TICK}
            tickLine={false}
            axisLine={{ stroke: "var(--border)" }}
            padding={{ left: 24, right: 24 }}
            minTickGap={16}
          />
          {/* Starts at 0: an area that begins anywhere else makes changes look larger than they are. */}
          <YAxis
            tick={TICK}
            tickLine={false}
            axisLine={false}
            width={56}
            tickFormatter={formatTick}
            domain={[0, "auto"]}
          />
          <Tooltip
            cursor={{ stroke: "var(--input)" }}
            isAnimationActive={false}
            content={({ active, payload }) => {
              const point = payload?.[0]?.payload as Props["points"][number] | undefined;
              if (!active || !point) return null;
              return (
                <div className="rounded-sm border border-input bg-card px-3 py-2">
                  <p className="font-semibold tabular-nums">{format(point.value)}</p>
                  <p className="text-muted-foreground">{point.name}</p>
                </div>
              );
            }}
          />
          <ReferenceLine
            y={average}
            stroke="var(--muted-foreground)"
            strokeWidth={1.5}
            strokeDasharray="6 4"
          />
          <Area
            dataKey="value"
            type="linear"
            stroke="var(--primary)"
            strokeWidth={2.5}
            strokeLinejoin="round"
            strokeLinecap="round"
            fill="var(--primary)"
            fillOpacity={0.12}
            // One point alone is no line.
            dot={points.length === 1 && { r: 5, fill: "var(--primary)", fillOpacity: 1, strokeWidth: 0 }}
            activeDot={{ r: 5, fill: "var(--primary)", stroke: "var(--background)", strokeWidth: 2 }}
            isAnimationActive={false}
          />
        </AreaChart>
      </ResponsiveContainer>
    </div>
  );
}
