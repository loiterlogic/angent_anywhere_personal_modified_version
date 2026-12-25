import { curveMonotoneX } from "d3-shape";
import { useCallback, useMemo, useState, useSyncExternalStore } from "react";
import ComposedChart from "@/components/charts/composed-chart";
import Grid from "@/components/charts/grid";
import Line from "@/components/charts/line";
import SeriesBar from "@/components/charts/series-bar";
import { ChartTooltip } from "@/components/charts/tooltip";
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
  granularity?: "day" | "hour";
  unassignedTokens?: number;
  unassignedCost?: number;
}

export type TrendMode = "tokens" | "cost";

const TOTAL_BAR_FILL = "color-mix(in oklab, var(--ink-4) 32%, transparent)";
const TOTAL_SERIES_KEY = "__total";

const dayTitleFmt = new Intl.DateTimeFormat("zh-CN", {
  month: "long",
  day: "numeric",
  weekday: "short",
});

const hourTitleFmt = new Intl.DateTimeFormat("zh-CN", {
  month: "long",
  day: "numeric",
  hour: "2-digit",
  minute: "2-digit",
  hourCycle: "h23",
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

function parseHour(date: string): Date {
  return new Date(date);
}

interface TrendHover {
  index: number;
  point: Record<string, unknown>;
}

interface HoverStore {
  subscribe: (listener: () => void) => () => void;
  getSnapshot: () => TrendHover | null;
  set: (next: TrendHover | null) => void;
}

function createHoverStore(): HoverStore {
  let value: TrendHover | null = null;
  const listeners = new Set<() => void>();
  return {
    getSnapshot: () => value,
    subscribe: (listener) => {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
    set: (next) => {
      if (next === value) return;
      value = next;
      listeners.forEach((listener) => listener());
    },
  };
}

function TrendReadout({
  store,
  series,
  isHour,
  isTokens,
  valueFormatter,
}: {
  store: HoverStore;
  series: TrendSeries[];
  isHour: boolean;
  isTokens: boolean;
  valueFormatter: (value: number) => string;
}) {
  const hover = useSyncExternalStore(
    store.subscribe,
    store.getSnapshot,
    store.getSnapshot
  );
  const hoverDate = hover?.point?.date;
  const hoverTitle = hover
    ? (isHour ? hourTitleFmt : dayTitleFmt).format(
        hoverDate instanceof Date ? hoverDate : new Date()
      )
    : "";
  const rows = hover
    ? [
        {
          key: TOTAL_SERIES_KEY,
          color: TOTAL_BAR_FILL,
          label: isTokens ? "总用量" : "总费用",
          value: Number(hover.point[TOTAL_SERIES_KEY]) || 0,
        },
        ...series.map((item) => ({
          key: item.key,
          color: item.color,
          label: item.label,
          value: Number(hover.point[item.key]) || 0,
        })),
      ]
    : [];
  return (
    <div className={`aa-trend-readout${hover ? " is-active" : ""}`} aria-live="polite">
      {hover ? (
        <>
          <span className="aa-trend-readout-title">{hoverTitle}</span>
          <span className="aa-trend-readout-rows">
            {rows.map((row) => (
              <span className="aa-trend-readout-item" key={row.key}>
                <i style={{ background: row.color }} />
                <span>{row.label}</span>
                <b>{valueFormatter(row.value)}</b>
              </span>
            ))}
          </span>
        </>
      ) : (
        <span className="muted small">将鼠标移到图表上查看各时段明细</span>
      )}
    </div>
  );
}

export default function TrendCard({
  payload,
  mode,
}: {
  payload: TrendPayload;
  mode: TrendMode;
}) {
  const { dates, labels, series, totalTokens, totalCost } = payload;
  const isHour = payload.granularity === "hour";
  const unassignedTokens = Number(payload.unassignedTokens) || 0;
  const unassignedCost = Number(payload.unassignedCost) || 0;
  const [hoverStore] = useState(createHoverStore);
  const handleHoverChange = useCallback(
    (state: TrendHover | null) => {
      hoverStore.set(state);
    },
    [hoverStore]
  );

  const chartData = useMemo(() => {
    return dates.map((date, index) => {
      const row: Record<string, unknown> = {
        date: isHour ? parseHour(date) : parseDay(date),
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
  }, [dates, isHour, series, totalTokens, totalCost, mode]);

  const isTokens = mode === "tokens";
  const valueFormatter = isTokens ? fmtTokens : fmtCostValue;

  if (!dates.length) {
    return <p className="muted small">{isHour ? "暂无按小时数据" : "暂无按天数据"}</p>;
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
          {isHour && series.length === 0 ? (
            <Line
              dataKey={TOTAL_SERIES_KEY}
              stroke="var(--ink-3)"
              strokeWidth={2}
              curve={curveMonotoneX}
            />
          ) : null}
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
            showBox={false}
            onHoverChange={handleHoverChange}
            datePillStyle={{
              background: "var(--tooltip-bg)",
              color: "var(--tooltip-ink)",
            }}
          />
        </ComposedChart>
      </div>
      <TrendReadout
        store={hoverStore}
        series={series}
        isHour={isHour}
        isTokens={isTokens}
        valueFormatter={valueFormatter}
      />
      {isHour && (isTokens ? unassignedTokens > 0 : unassignedCost > 0) ? (
        <p className="muted small" style={{ marginTop: 8 }}>
          另有 {valueFormatter(isTokens ? unassignedTokens : unassignedCost)} 无小时明细，未计入分时
        </p>
      ) : null}
    </div>
  );
}
