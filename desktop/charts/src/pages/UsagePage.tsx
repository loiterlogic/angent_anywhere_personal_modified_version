import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invokeCmd, errorText } from "@/api";
import { useApp } from "@/AppContext";
import { ChartCard } from "@/components/ui/chart-card";
import { DashboardGrid, DashboardGridItem } from "@/components/ui/dashboard-grid";
import { PageHeader } from "@/components/ui/page-header";
import { StatCard } from "@/components/ui/stat-card";
import { StatCardGroup } from "@/components/ui/stat-card-group";
import { Widget } from "@/components/ui/widget";
import { DropdownSelect, type DropdownOption } from "@/components/DropdownSelect";
import TrendCard, { type TrendMode, type TrendPayload } from "@/TrendCard";
import {
  Icon,
  PALETTE,
  TOOL_ORDER,
  fmtCost,
  fmtNum,
  fmtPercent,
  fmtTokens,
  toolColor,
  toolLabel,
} from "@/lib/appFormat";

const PERIODS = [
  { id: "today", label: "今日" },
  { id: "7d", label: "7 天" },
  { id: "30d", label: "30 天" },
  { id: "90d", label: "90 天" },
  { id: "all", label: "全部" },
];

function usageFilterCatalog(res: any, usageTools: string[]) {
  const options = (res && res.ok && res.report && res.report.options) || {};
  const keys = (list: any) =>
    Array.isArray(list)
      ? list
          .filter((item) => item && !item.deleted && typeof item.key === "string" && item.key)
          .map((item) => item.key)
      : [];
  let tools: string[] = keys(options.tools);
  if (!tools.length) tools = TOOL_ORDER.slice();
  const models: string[] = keys(options.models);
  const byTool =
    options.toolModels && typeof options.toolModels === "object" ? options.toolModels : null;
  let toolModels = models;
  if (usageTools.length && byTool) {
    const allowed = new Set<string>();
    let missing = false;
    usageTools.forEach((tool) => {
      if (Array.isArray(byTool[tool])) {
        byTool[tool].forEach((key: any) => {
          if (typeof key === "string" && key) allowed.add(key);
        });
      } else {
        missing = true;
      }
    });
    if (missing) {
      toolModels = models;
    } else {
      const ordered = models.filter((model) => allowed.has(model));
      const extras = Array.from(allowed)
        .filter((model) => !models.includes(model))
        .sort();
      toolModels = [...ordered, ...extras];
    }
  }
  return { tools, models: toolModels };
}

function buildTrendPayload(days: any[], dayTools: any[]): TrendPayload {
  const sorted = Array.isArray(days)
    ? days.slice().sort((a, b) => String(a?.date).localeCompare(String(b?.date)))
    : [];
  const dates = sorted.map((day) => String(day.date == null ? "" : day.date));
  const labels = dates.map((date) => date.slice(5));

  const perDay = new Map<string, Map<string, { tokens: number; cost: number }>>();
  const toolTotals = new Map<string, { tokens: number; cost: number }>();
  (Array.isArray(dayTools) ? dayTools : []).forEach((row) => {
    if (!row) return;
    const date = String(row.date == null ? "" : row.date);
    const tool = String(row.tool == null ? "" : row.tool);
    if (!date || !tool) return;
    const tokens = Number(row.tokens) || 0;
    const cost = Number(row.costCny) || 0;
    if (!perDay.has(date)) perDay.set(date, new Map());
    const map = perDay.get(date)!;
    const prev = map.get(tool) || { tokens: 0, cost: 0 };
    prev.tokens += tokens;
    prev.cost += cost;
    map.set(tool, prev);
    const total = toolTotals.get(tool) || { tokens: 0, cost: 0 };
    total.tokens += tokens;
    total.cost += cost;
    toolTotals.set(tool, total);
  });

  const tools = Array.from(toolTotals.keys())
    .filter((tool) => {
      const total = toolTotals.get(tool);
      return total && (total.tokens > 0 || total.cost > 0);
    })
    .sort((a, b) => {
      const ia = TOOL_ORDER.indexOf(a);
      const ib = TOOL_ORDER.indexOf(b);
      if (ia >= 0 || ib >= 0) {
        if (ia < 0) return 1;
        if (ib < 0) return -1;
        return ia - ib;
      }
      return a.localeCompare(b);
    });

  const valueFor = (tool: string, date: string, field: "tokens" | "cost") => {
    const map = perDay.get(date);
    const cell = map && map.get(tool);
    return cell ? cell[field] : 0;
  };

  return {
    dates,
    labels,
    series: tools.map((tool) => ({
      key: tool,
      label: toolLabel(tool),
      color: toolColor(tool),
      tokens: dates.map((date) => valueFor(tool, date, "tokens")),
      cost: dates.map((date) => valueFor(tool, date, "cost")),
    })),
    totalTokens: sorted.map((day) => Number(day.tokens) || 0),
    totalCost: sorted.map((day) => Number(day.costCny) || 0),
  };
}

function buildHourlyTrendPayload(date: string, dayHours: any[], dayOnly: any[]): TrendPayload {
  const tokens = new Array<number>(24).fill(0);
  const costs = new Array<number>(24).fill(0);
  (Array.isArray(dayHours) ? dayHours : []).forEach((row) => {
    if (!row) return;
    const rowDate = String(row.date == null ? "" : row.date);
    if (date && rowDate && rowDate !== date) return;
    const hour = Number(row.hour);
    if (!Number.isInteger(hour) || hour < 0 || hour > 23) return;
    tokens[hour] += Number(row.tokens) || 0;
    costs[hour] += Number(row.costCny) || 0;
  });
  let unassignedTokens = 0;
  let unassignedCost = 0;
  (Array.isArray(dayOnly) ? dayOnly : []).forEach((row) => {
    if (!row) return;
    const rowDate = String(row.date == null ? "" : row.date);
    if (date && rowDate && rowDate !== date) return;
    unassignedTokens += Number(row.tokens) || 0;
    unassignedCost += Number(row.costCny) || 0;
  });
  const labels = Array.from({ length: 24 }, (_, hour) =>
    `${String(hour).padStart(2, "0")}:00`
  );
  return {
    dates: labels.map((label) => `${date}T${label}:00`),
    labels,
    series: [],
    totalTokens: tokens,
    totalCost: costs,
    granularity: "hour",
    unassignedTokens,
    unassignedCost,
  };
}

function UsageGuide({
  title,
  text,
  expired,
  expiredText,
}: {
  title: string;
  text: string;
  expired?: boolean;
  expiredText?: string;
}) {
  const app = useApp();
  return (
    <div className="ui-panel" style={{ backgroundImage: "var(--hero-glow)" }}>
      <div className="empty-state">
        <h3>{title}</h3>
        <p>{text}</p>
        <div className="row-actions">
          <button className="primary" data-action="login" type="button">
            <Icon name="key" size={14} />
            浏览器登录
          </button>
          <button type="button" onClick={() => app.switchTab("settings")}>
            打开设置
          </button>
        </div>
        {expired ? (
          <p className="small" style={{ marginTop: 14 }}>
            {expiredText || "账号令牌已过期，重新登录后可继续查看用量。"}
          </p>
        ) : null}
      </div>
    </div>
  );
}

function sortByTokens(items: any[]): any[] {
  return (Array.isArray(items) ? items : [])
    .slice()
    .sort(
      (a, b) =>
        (Number(b?.tokens) || 0) - (Number(a?.tokens) || 0) ||
        (Number(b?.costCny) || 0) - (Number(a?.costCny) || 0)
    );
}

function RankList({ items, type }: { items: any[]; type: "tool" | "model" }) {
  const sorted = useMemo(() => sortByTokens(items || []), [items]);
  if (!sorted.length) return <p className="muted small">暂无数据</p>;
  const maxTokens = Math.max(...sorted.map((item) => Number(item.tokens) || 0), 1);
  const isTool = type === "tool";
  return (
    <>
      {sorted.map((item, index) => {
        const tokens = Number(item.tokens) || 0;
        const cost = Number(item.costCny) || 0;
        const width = Math.max(2, Math.min(100, (tokens / maxTokens) * 100));
        const key = String(item.key == null ? "" : item.key);
        const label = isTool ? toolLabel(key) : key || "未知";
        const color = isTool ? toolColor(key) : PALETTE[index % PALETTE.length];
        return (
          <div className="rank-row" key={`${key}-${index}`}>
            <div className="rank-head">
              <span className="rank-key" title={key}>
                {label}
              </span>
              <span className="rank-vals">
                {fmtTokens(tokens)} · {fmtCost(cost)}
              </span>
            </div>
            <div className="rank-bar">
              <span style={{ width: `${width.toFixed(1)}%`, background: color }} />
            </div>
          </div>
        );
      })}
    </>
  );
}

function ModelRankList({ items, scopeTool }: { items: any[]; scopeTool: string }) {
  const sorted = useMemo(() => sortByTokens(items || []), [items]);
  if (!sorted.length) return <p className="muted small">暂无数据</p>;
  const maxTokens = Math.max(...sorted.map((item) => Number(item.tokens) || 0), 1);
  return (
    <>
      {sorted.map((item, index) => {
        const tool = String(item.tool == null ? "" : item.tool);
        const model = String(item.model == null ? "" : item.model);
        const tokens = Number(item.tokens) || 0;
        const cost = Number(item.costCny) || 0;
        const width = Math.max(2, Math.min(100, (tokens / maxTokens) * 100));
        const label =
          tool && !scopeTool ? `${toolLabel(tool)} · ${model || "未知"}` : model || "未知";
        return (
          <div className="rank-row" key={`${tool}-${model}-${index}`}>
            <div className="rank-head">
              <span
                className="rank-key"
                title={tool && model ? `${toolLabel(tool)} · ${model}` : model}
              >
                {label}
              </span>
              <span className="rank-vals">
                {fmtTokens(tokens)} · {fmtCost(cost)}
              </span>
            </div>
            <div className="rank-bar">
              <span style={{ width: `${width.toFixed(1)}%`, background: toolColor(tool) }} />
            </div>
          </div>
        );
      })}
    </>
  );
}

export default function UsagePage({ active }: { active: boolean }) {
  const app = useApp();
  const { snapshot, refreshState, sessionKey } = app;
  const [period, setPeriod] = useState("today");
  const [usageTools, setUsageTools] = useState<string[]>([]);
  const [usageModels, setUsageModels] = useState<string[]>([]);
  const [res, setRes] = useState<any>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [mode, setMode] = useState<TrendMode>("tokens");
  const seqRef = useRef(0);
  const cacheKeyRef = useRef<string>("");

  const accountKey = snapshot?.account
    ? `${snapshot.account.userId}|${snapshot.apiBaseUrl}`
    : "guest";

  const loadUsage = useCallback(
    async (force: boolean) => {
      if (!snapshot) {
        try {
          await refreshState();
        } catch (err) {
          setError(errorText(err));
          return;
        }
      }
      const key = [period, usageTools.join(","), usageModels.join(","), accountKey].join("|");
      if (!force && res && cacheKeyRef.current === key) return;
      const seq = seqRef.current + 1;
      seqRef.current = seq;
      setLoading(true);
      setError(null);
      try {
        const next = await invokeCmd("get_usage", {
          period,
          tools: usageTools,
          models: usageModels,
        });
        if (seq !== seqRef.current) return;
        setRes(next);
        cacheKeyRef.current = key;
      } catch (err) {
        if (seq !== seqRef.current) return;
        setError(errorText(err));
        setRes(null);
      } finally {
        if (seq === seqRef.current) setLoading(false);
      }
    },
    [accountKey, period, usageModels, usageTools, refreshState, snapshot, res]
  );

  useEffect(() => {
    if (active) loadUsage(false);
  }, [active, period, usageTools, usageModels, accountKey, sessionKey, refreshState]);

  useEffect(() => {
    if (sessionKey !== 0) {
      setUsageTools([]);
      setUsageModels([]);
      cacheKeyRef.current = "";
      if (active) loadUsage(true);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [sessionKey]);

  const catalog = useMemo(
    () => usageFilterCatalog(res, usageTools),
    [res, usageTools]
  );

  const toolOptions: DropdownOption[] = useMemo(() => {
    const list = catalog.tools.slice();
    usageTools.forEach((tool) => {
      if (!list.includes(tool)) list.unshift(tool);
    });
    return [
      { value: "", label: "全部 Agent" },
      ...list.map((key) => ({ value: key, label: toolLabel(key) })),
    ];
  }, [catalog.tools, usageTools]);

  const modelOptions: DropdownOption[] = useMemo(() => {
    const list = catalog.models.slice();
    usageModels.forEach((model) => {
      if (!list.includes(model)) list.unshift(model);
    });
    if (!list.length) {
      return [{ value: "", label: "该 Agent 暂无可选模型", disabled: true }];
    }
    return [
      { value: "", label: "全部模型" },
      ...list.map((key) => ({ value: key, label: key })),
    ];
  }, [catalog.models, usageModels]);

  const account = snapshot?.account;
  const noModels = !catalog.models.length;

  let body: React.ReactNode;
  if (!snapshot) {
    body = (
      <div className="ui-panel">
        <div className="empty-state">
          <span className="spinner" />
          正在加载…
        </div>
      </div>
    );
  } else if (!account) {
    body = (
      <UsageGuide
        title="登录后查看用量统计"
        text="展示 Token 与费用汇总、工具/模型消耗和按天/分时趋势，数据来自自托管 Server（含 DSH）。"
      />
    );
  } else if (error) {
    body = (
      <div className="banner err">
        <span>加载用量失败：{error}</span>
        <button className="small-btn" type="button" onClick={() => loadUsage(true)}>
          重试
        </button>
      </div>
    );
  } else if (!res) {
    body = (
      <div className="ui-panel">
        <div className="empty-state">
          <span className="spinner" />
          正在加载用量…
        </div>
      </div>
    );
  } else if (!res.ok) {
    if (res.reason === "not_logged_in") {
      body = <UsageGuide title="尚未登录" text="请先使用浏览器登录账号。" />;
    } else if (res.reason === "expired") {
      body = (
        <UsageGuide
          title="登录已失效"
          text={res.error || "请重新登录后查看用量。"}
          expired
        />
      );
    } else {
      body = (
        <div className="banner err">
          <span>加载用量失败：{res.error || "未知错误"}</span>
          <button className="small-btn" type="button" onClick={() => loadUsage(true)}>
            重试
          </button>
        </div>
      );
    }
  } else {
    const report = res.report || {};
    const totals = report.totals || {};
    const days = Array.isArray(report.days) ? report.days : [];
    const dayTools = Array.isArray(report.dayTools) ? report.dayTools : [];
    const tools = report.rankings?.tools || [];
    const models = report.rankings?.models || [];
    const modelTools = report.rankings?.modelTools || [];
    const totalTokens =
      Number(totals.tokens) || days.reduce((sum: number, d: any) => sum + (Number(d.tokens) || 0), 0);
    const isEmpty =
      !totalTokens &&
      !(Number(totals.costCny) || 0) &&
      days.every((d: any) => !(Number(d.tokens) || 0) && !(Number(d.costCny) || 0));

    if (isEmpty) {
      const filtered = usageTools.length > 0 || usageModels.length > 0;
      body = (
        <div className="ui-panel">
          <div className="empty-state">
            <h3>{filtered ? "当前筛选条件暂无用量数据" : "该周期暂无用量数据"}</h3>
            <p>
              {filtered
                ? "切换周期，或把 Agent / 模型筛选改回「全部」。"
                : "切换到其他周期，或确认 Connector 正在运行并已同步用量。"}
            </p>
          </div>
        </div>
      );
    } else {
      const dayHours = Array.isArray(report.dayHours) ? report.dayHours : null;
      const dayOnly = Array.isArray(report.dayOnly) ? report.dayOnly : [];
      const isHourly = period === "today" && dayHours != null;
      const hourDate = String(
        report.toDate ||
          (days.length ? days[days.length - 1]?.date : "") ||
          dayHours?.[0]?.date ||
          dayOnly[0]?.date ||
          ""
      );
      const trend =
        isHourly && hourDate
          ? buildHourlyTrendPayload(hourDate, dayHours, dayOnly)
          : buildTrendPayload(days, dayTools);
      body = (
        <>
          {account.expired ? (
            <div className="banner warn">
              <span>账号登录已失效，当前仍展示已缓存的数据；请重新登录。</span>
              <button className="small-btn" type="button" data-action="login">
                <Icon name="key" size={12} />
                重新登录
              </button>
            </div>
          ) : null}

          <StatCardGroup columns={4} className="aa-kpi-row">
            <StatCard label="总 Token" value={fmtTokens(totals.tokens)} />
            <StatCard label="总费用" value={fmtCost(totals.costCny)} />
            <StatCard label="缓存命中率" value={fmtPercent(report.cacheHitRate)} />
            <StatCard label="调用次数" value={fmtNum(totals.calls)} />
          </StatCardGroup>

          <DashboardGrid className="aa-usage-grid">
            <DashboardGridItem colSpan={{ base: 12 }}>
              <ChartCard
                title={isHourly ? "今日分时" : "按天趋势"}
                height={300}
                actions={
                  <div className="segmented" role="group" aria-label="趋势指标">
                    <button
                      type="button"
                      className={mode === "tokens" ? "active" : ""}
                      aria-pressed={mode === "tokens"}
                      onClick={() => setMode("tokens")}
                    >
                      Token
                    </button>
                    <button
                      type="button"
                      className={mode === "cost" ? "active" : ""}
                      aria-pressed={mode === "cost"}
                      onClick={() => setMode("cost")}
                    >
                      费用
                    </button>
                  </div>
                }
              >
                <TrendCard payload={trend} mode={mode} />
              </ChartCard>
            </DashboardGridItem>
            <DashboardGridItem colSpan={{ base: 12, md: 6 }}>
              <Widget title="工具消耗">
                <RankList items={tools} type="tool" />
              </Widget>
            </DashboardGridItem>
            <DashboardGridItem colSpan={{ base: 12, md: 6 }}>
              <Widget title="模型消耗">
                {modelTools.length ? (
                  <ModelRankList
                    items={modelTools}
                    scopeTool={usageTools.length === 1 ? usageTools[0] : ""}
                  />
                ) : (
                  <RankList items={models} type="model" />
                )}
              </Widget>
            </DashboardGridItem>
          </DashboardGrid>
          {loading ? (
            <p className="muted small" style={{ marginTop: 14 }}>
              <span className="spinner" />
              正在刷新…
            </p>
          ) : null}
        </>
      );
    }
  }

  return (
    <>
      <PageHeader
        className="aa-page-header"
        title="用量统计"
        actions={
          <div className="controls">
            <div className="segmented" role="group" aria-label="统计周期">
              {PERIODS.map((item) => (
                <button
                  key={item.id}
                  type="button"
                  className={period === item.id ? "active" : ""}
                  onClick={() => setPeriod(item.id)}
                >
                  {item.label}
                </button>
              ))}
            </div>
            <button className="ghost" type="button" onClick={() => loadUsage(true)}>
              <Icon name="refresh" size={13.5} />
              刷新
            </button>
          </div>
        }
      />
      <div className="filter-row">
        <div className="filter-field">
          <DropdownSelect
            ariaLabel="Agent"
            values={usageTools}
            options={toolOptions}
            onChange={(nextTools) => {
              const allowed = new Set(usageFilterCatalog(res, nextTools).models);
              setUsageTools(nextTools);
              setUsageModels((current) => current.filter((model) => allowed.has(model)));
            }}
          />
        </div>
        <div className="filter-field">
          <DropdownSelect
            ariaLabel="模型"
            values={usageModels}
            options={modelOptions}
            disabled={noModels}
            title={
              usageTools.length && noModels
                ? "该 Agent 暂无可选模型"
                : usageModels.map((model) => model).join("、")
            }
            onChange={(nextModels) => setUsageModels(nextModels)}
          />
        </div>
      </div>
      <div
        className={`aa-page-body${loading && res ? " is-refreshing" : ""}`}
        aria-busy={loading}
      >
        {body}
      </div>
    </>
  );
}
