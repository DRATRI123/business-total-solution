import { dec, formatDate, formatDayMonth, inr, inrCompact, sum } from "@businessos/format";
import type { ReactNode } from "react";
import { Bar, BarChart, CartesianGrid, ResponsiveContainer, Tooltip, XAxis, YAxis } from "recharts";
import { cn } from "./cn";

export interface DayPoint {
  date: string;
  value: string;
  note?: string;
}

const tick = { fill: "var(--ink-3)", fontSize: 12.5, fontFamily: "var(--font-sans)" };

/** Geometry may use floats: they place pixels and are never shown. Labels come from the original strings. */
const px = (v: string) => dec(v).toNumber();

/** One column per day, or per week or month when the range is long. */
export function DayColumns({ points, label }: { points: DayPoint[]; label: string }) {
  const { data, unit } = bucket(points);
  return (
    <figure>
      <div className="h-56 w-full" aria-hidden>
        <ResponsiveContainer width="100%" height="100%" initialDimension={{ width: 600, height: 224 }}>
          <BarChart data={data} margin={{ top: 8, right: 0, left: 0, bottom: 0 }} accessibilityLayer={false}>
            <CartesianGrid vertical={false} stroke="var(--line)" />
            <XAxis
              dataKey="date"
              tick={tick}
              tickLine={false}
              axisLine={{ stroke: "var(--line)" }}
              minTickGap={28}
              tickFormatter={formatDayMonth}
            />
            <YAxis
              tick={tick}
              tickLine={false}
              axisLine={false}
              width={62}
              tickCount={4}
              tickFormatter={(v: number) => inrCompact(v)}
            />
            <Tooltip
              cursor={{ fill: "var(--sunken)", opacity: 0.6 }}
              isAnimationActive={false}
              content={({ active, payload }) => {
                const p = payload?.[0]?.payload as Bucket | undefined;
                if (!active || !p) return null;
                return (
                  <div className="rounded-md border border-line bg-surface px-3 py-2 shadow-pop">
                    <p className="figure-type">{inr(p.value)}</p>
                    <p className="text-sm text-ink-2">
                      {p.date === p.end ? formatDate(p.date) : `${formatDayMonth(p.date)} to ${formatDate(p.end)}`}
                    </p>
                  </div>
                );
              }}
            />
            <Bar dataKey="y" fill="var(--series)" radius={[4, 4, 0, 0]} maxBarSize={24} isAnimationActive={false} />
          </BarChart>
        </ResponsiveContainer>
      </div>
      <details className="mt-1 text-sm">
        <summary className="w-fit cursor-pointer text-ink-2 hover:text-ink">Show as table</summary>
        <div className="mt-2 max-h-60 overflow-y-auto">
          <table className="w-full max-w-sm">
            <caption className="sr-only">{label}</caption>
            <thead className="text-left text-ink-2">
              <tr>
                <th scope="col" className="head-type py-1">
                  {{ day: "Date", week: "Week from", month: "Month from" }[unit]}
                </th>
                <th scope="col" className="head-type py-1 text-right">
                  Net sales
                </th>
              </tr>
            </thead>
            <tbody>
              {data.map((d) => (
                <tr key={d.date} className="border-t border-line">
                  <td className="py-1">{formatDate(d.date)}</td>
                  <td className="num py-1 text-right">{inr(d.value)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </details>
    </figure>
  );
}

interface Bucket {
  date: string;
  end: string;
  value: string;
  y: number;
}

export function bucket(points: DayPoint[]): { data: Bucket[]; unit: "day" | "week" | "month" } {
  const unit = points.length <= 45 ? "day" : points.length <= 190 ? "week" : "month";
  const groups: DayPoint[][] = [];
  points.forEach((p, i) => {
    const last = groups.at(-1);
    const starts =
      unit === "day" || !last || (unit === "week" ? i % 7 === 0 : p.date.slice(0, 7) !== last[0]!.date.slice(0, 7));
    if (starts) groups.push([p]);
    else last.push(p);
  });
  return {
    unit,
    data: groups.map((g) => {
      const value = sum(g.map((p) => p.value)).toFixed(2);
      return { date: g[0]!.date, end: g.at(-1)!.date, value, y: px(value) };
    }),
  };
}

/** Horizontal bars in one hue: the length is the message, the label names the row. */
export function RankBars({
  rows,
}: {
  rows: { key: string; label: ReactNode; value: string; display: string; note?: ReactNode }[];
}) {
  const max = Math.max(...rows.map((r) => px(r.value)), 0);
  return (
    <ul className="space-y-3">
      {rows.map((r) => (
        <li key={r.key}>
          <div className="flex items-baseline justify-between gap-3">
            <span className="min-w-0 truncate">{r.label}</span>
            <span className="num font-[600]">{r.display}</span>
          </div>
          <div aria-hidden className="mt-1 h-2">
            <div
              className="h-full rounded-r-sm bg-(--series)"
              style={{ width: max > 0 ? `${Math.max(0, (px(r.value) / max) * 100)}%` : 0 }}
            />
          </div>
          {r.note && <p className="mt-0.5 text-sm text-ink-3">{r.note}</p>}
        </li>
      ))}
    </ul>
  );
}

/** Parts of one whole in order, light to dark (at most five). */
export function SegmentedBar({ parts }: { parts: { label: string; value: string }[] }) {
  const visible = parts.map((p, i) => ({ ...p, i })).filter((p) => dec(p.value).gt(0));
  return (
    <figure>
      <div aria-hidden className="flex h-3 gap-0.5 overflow-hidden rounded-sm">
        {visible.map((p) => (
          <div
            key={p.label}
            style={{ flexGrow: px(p.value), background: `var(--ramp-${p.i + 1})` }}
            className="min-w-0.5"
          />
        ))}
      </div>
      <figcaption className="mt-3 flex flex-wrap gap-x-7 gap-y-2">
        {parts.map((p, i) => (
          <span key={p.label} className="flex items-start gap-2">
            <span
              aria-hidden
              className={cn("mt-1.5 size-2.5 rounded-xs")}
              style={{ background: `var(--ramp-${i + 1})` }}
            />
            <span>
              <span className="block text-sm text-ink-2">{p.label}</span>
              <span className="num font-[600]">{inr(p.value)}</span>
            </span>
          </span>
        ))}
      </figcaption>
    </figure>
  );
}
