import { curveMonotoneX } from "d3-shape";
import { useMemo } from "react";
import ComposedChart from "@/components/charts/composed-chart";
import Grid from "@/components/charts/grid";
import Line from "@/components/charts/line";
import SeriesBar from "@/components/charts/series-bar";
import {
  ChartTooltip,
  TooltipContent,
  type TooltipRow,
} from "@/components/charts/tooltip";
import XAxis from "@/components/charts/x-axis";
import { YAxis } from "@/components/charts/y-axis";

export interface TrendSeries {
  key: string;
  label: string;
  color: string;
  tokens: number[];
  cost: number[];
}

export interface TrendPayload {
  dates: string[];
  labels: string[];
  series: TrendSeries[];
  totalTokens: number[];
  totalCost: number[];
}

export type TrendMode = "tokens" | "cost";

const TOTAL_BAR_FILL = "color-mix(in oklab, var(--ink-4) 32%, transparent)";
const TOTAL_SERIES_KEY = "__total";

const dayTitleFmt = new Intl.DateTimeFormat("zh-CN", {
  month: "long",
  day: "numeric",
  weekday: "short",
});

function fmtTokens(value: number): string {
  const n = Number(value) || 0;
  if (Math.abs(n) >= 1e9) return `${(n / 1e9).toFixed(2)}B`;
  if (Math.abs(n) >= 1e6) return `${(n / 1e6).toFixed(2)}M`;
  if (Math.abs(n) >= 1e3) return `${(n / 1e3).toFixed(1)}K`;
  return String(Math.round(n));
}

function fmtCostValue(value: number): string {
  const n = Number(value) || 0;
  let digits = 4;
  if (Math.abs(n) >= 1) digits = 2;
  return `¥${n.toFixed(digits)}`;
}

function fmtCostAxis(value: number): string {
  const n = Number(value) || 0;
  if (Math.abs(n) >= 1e6) return `¥${(n / 1e6).toFixed(1)}M`;
  if (Math.abs(n) >= 1e3) return `¥${(n / 1e3).toFixed(1)}k`;
  if (Math.abs(n) >= 1) return `¥${n.toFixed(1)}`;
  return `¥${n.toFixed(2)}`;
}

function parseDay(date: string): Date {
  return new Date(`${date}T00:00:00`);
}

export default function TrendCard({
  payload,
  mode,
}: {
  payload: TrendPayload;
  mode: TrendMode;
}) {
  const { dates, labels, series, totalTokens, totalCost } = payload;

  const chartData = useMemo(() => {
    return dates.map((date, index) => {
      const row: Record<string, unknown> = {
        date: parseDay(date),
        [TOTAL_SERIES_KEY]:
          mode === "tokens"
            ? (totalTokens[index] ?? 0)
            : (totalCost[index] ?? 0),
      };
      for (const item of series) {
        row[item.key] =
          mode === "tokens"
            ? (item.tokens[index] ?? 0)
            : (item.cost[index] ?? 0);
      }
      return row;
    });
  }, [dates, series, totalTokens, totalCost, mode]);

  const isTokens = mode === "tokens";
  const valueFormatter = isTokens ? fmtTokens : fmtCostValue;

  if (!dates.length) {
    return <p className="muted small">暂无按天数据</p>;
  }

  return (
    <div className="aa-trend-root">
      <div className="aa-trend-chart">
        <ComposedChart
          data={chartData}
          aspectRatio=""
          style={{ height: 260 }}
          margin={{ top: 18, right: 16, bottom: 34, left: 52 }}
          maxBarSize={36}
        >
          <Grid horizontal stroke="var(--border)" numTicksRows={4} />
          <SeriesBar
            dataKey={TOTAL_SERIES_KEY}
            fill={TOTAL_BAR_FILL}
            radius={6}
          />
          {series.map((item) => (
            <Line
              key={item.key}
              dataKey={item.key}
              stroke={item.color}
              strokeWidth={2}
              curve={curveMonotoneX}
            />
          ))}
          <XAxis labels={labels} />
          <YAxis
            numTicks={4}
            formatLargeNumbers={false}
            formatValue={(value: number) =>
              isTokens ? fmtTokens(value) : fmtCostAxis(value)
            }
          />
          <ChartTooltip
            dateLabels={labels}
            indicatorColor="var(--ink-3)"
            dotSize={4}
            datePillStyle={{
              background: "var(--tooltip-bg)",
              color: "var(--tooltip-ink)",
            }}
            content={({ point }) => {
              const date = point.date instanceof Date ? point.date : new Date();
              const rows: TooltipRow[] = [
                {
                  color: TOTAL_BAR_FILL,
                  label: isTokens ? "总用量" : "总费用",
                  value: valueFormatter(Number(point[TOTAL_SERIES_KEY]) || 0),
                },
                ...series.map((item) => ({
                  color: item.color,
                  label: item.label,
                  value: valueFormatter(Number(point[item.key]) || 0),
                })),
              ];
              return <TooltipContent title={dayTitleFmt.format(date)} rows={rows} />;
            }}
          />
        </ComposedChart>
      </div>
    </div>
  );
}
