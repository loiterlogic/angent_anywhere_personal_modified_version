import { useCallback, useEffect, useRef, useState } from "react";
import type { PointerEvent as ReactPointerEvent } from "react";
import { errorText, invokeCmd } from "@/api";
import { useApp } from "@/AppContext";
import { PageHeader } from "@/components/ui/page-header";
import { Widget } from "@/components/ui/widget";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { EmptyState } from "@/components/ui/empty-state";
import { ErrorState } from "@/components/ui/error-state";

type ChannelId =
  | "trae"
  | "raccoon"
  | "workbuddy"
  | "workbuddy-global"
  | "minimax";

type GatewayModel = {
  id: string;
  name?: string;
  input?: string[];
  reasoning?: boolean;
  contextWindow?: number | null;
  maxTokens?: number | null;
};

type GatewayAccount = {
  id: string;
  nickname?: string;
  region?: string | null;
  disabled?: boolean;
  coolUntil?: number | null;
  coolReason?: string | null;
  authError?: string | null;
};

type ProviderConfig = {
  enabledModels?: string[];
  accounts?: GatewayAccount[];
  catalog?: { fetchedAt?: number | null; models?: GatewayModel[] };
};

type GatewayConfig = {
  version?: number;
  port?: number;
  apiKey?: string;
  providers?: Record<string, ProviderConfig>;
};

type CreditInfo = {
  total: number | null;
  unit?: string;
  error?: string;
};

type CreditsResult = {
  accounts?: Record<string, CreditInfo>;
  fetchedAt?: number;
};

type GatewayStatus = {
  state?: string;
  running?: boolean;
  pid?: number | null;
  port?: number;
  readable?: boolean;
  error?: string | null;
  config?: GatewayConfig;
  credentialAccounts?: number;
  configPath?: string;
};

const CHANNELS: { id: ChannelId; title: string; icon: string }[] = [
  { id: "trae", title: "TRAE", icon: "activity" },
  { id: "raccoon", title: "小浣熊", icon: "key" },
  { id: "workbuddy", title: "WorkBuddy", icon: "bar" },
  { id: "workbuddy-global", title: "WorkBuddy 国际版", icon: "bar" },
  { id: "minimax", title: "MiniMax Code", icon: "activity" },
];

const OAUTH_LOGIN_CHANNELS = new Set(["minimax", "workbuddy", "workbuddy-global", "raccoon"]);

type CheckinAccount = {
  accountId?: string;
  nickname?: string;
  status?: string;
  points?: number;
  message?: string;
};

type CheckinChannel = {
  channel: string;
  title: string;
  total: number;
  claimed: number;
  already: number;
  failed: number;
  inactive: number;
  points: number;
  accounts: CheckinAccount[];
};

type CheckinResult = {
  channels?: CheckinChannel[];
};

type TestAccountRow = {
  accountId: string;
  nickname?: string;
  available: boolean;
  message?: string;
};

type TestAccountsResult = {
  channel?: string;
  accounts?: TestAccountRow[];
  available?: number;
  failed?: number;
};

type LiveAccount = {
  inUse?: number;
  lastUsedAt?: number | null;
};

/// 最近一次调用在这个窗口内才显示“最近使用”标记；超过后视为空闲。
const RECENT_USE_MS = 10 * 60 * 1000;

type SyncClaudeResult = {
  ok?: boolean;
  models?: { id: string; backend: string; label: string }[];
  serverChanged?: boolean;
  settingsChanged?: boolean;
  restarted?: boolean;
};

function describeCheckin(channel: CheckinChannel): string {
  if (channel.failed > 0) return `${channel.title}：${channel.failed}个账号签到失败`;
  if (channel.inactive > 0 && channel.claimed === 0 && channel.already === 0) {
    const first = channel.accounts.find((a) => a.status === "inactive");
    return `${channel.title}：${first?.message || "暂无可签到"}`;
  }
  if (channel.claimed > 0) {
    const pts = formatCredits(channel.points || 0);
    return `${channel.title}：${channel.claimed}个账号+${pts}积分`;
  }
  if (channel.already > 0) return `${channel.title}：${channel.already}个账号今日已签`;
  if (channel.inactive > 0) return `${channel.title}：暂无可用签到`;
  return `${channel.title}：无账号`;
}

const STATUS_LABELS: Record<string, [string, string]> = {
  running: ["运行中", "ok"],
  starting: ["启动中", "warn"],
  stopped: ["已停止", "muted"],
  error: ["异常", "err"],
};

function fmtTime(value?: number | null): string {
  if (value == null || !Number.isFinite(Number(value))) return "—";
  const ms = Number(value);
  try {
    return new Date(ms).toLocaleString("zh-CN", { hour12: false });
  } catch {
    return String(value);
  }
}

function coolRemaining(until: number, nowMs: number): string {
  const seconds = Math.max(0, Math.round((until - nowMs) / 1000));
  if (seconds < 60) return `${seconds} 秒`;
  const minutes = Math.round(seconds / 60);
  return `${minutes} 分钟`;
}

function formatCredits(value: number): string {
  if (!Number.isFinite(value)) return "—";
  if (Math.abs(value - Math.round(value)) < 1e-6) return String(Math.round(value));
  return value.toFixed(2).replace(/\.?0+$/, "");
}

function providerOf(config: GatewayConfig | undefined, channel: ChannelId): ProviderConfig {
  return config?.providers?.[channel] || {};
}

export default function GatewayPage({ active }: { active: boolean }) {
  const { toast } = useApp();
  const [status, setStatus] = useState<GatewayStatus | null>(null);
  const [config, setConfig] = useState<GatewayConfig | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [channel, setChannel] = useState<ChannelId>("trae");
  const [busy, setBusy] = useState<Record<string, boolean>>({});
  const [importOpen, setImportOpen] = useState(false);
  const [importText, setImportText] = useState("");
  const [importNickname, setImportNickname] = useState("");
  const [nowMs, setNowMs] = useState(() => Date.now());
  const [dragOrder, setDragOrder] = useState<string[] | null>(null);
  const [dragId, setDragId] = useState<string | null>(null);
  const dragOrderRef = useRef<string[] | null>(null);
  const dragStartOrderRef = useRef<string[] | null>(null);
  const dragMetaRef = useRef<{ pointerId: number; channel: ChannelId } | null>(null);
  const dragMovedRef = useRef(false);
  const listRef = useRef<HTMLDivElement | null>(null);
  const [loaded, setLoaded] = useState(false);
  const [credits, setCredits] = useState<Record<string, CreditInfo>>({});
  const [creditsBusy, setCreditsBusy] = useState(false);
  const [checkinOpen, setCheckinOpen] = useState(false);
  const [checkinResult, setCheckinResult] = useState<CheckinChannel[]>([]);
  const [testing, setTesting] = useState<Record<string, boolean>>({});
  const [testResult, setTestResult] = useState<Record<string, { ok: boolean; message: string }>>({});
  const [testOpen, setTestOpen] = useState(false);
  const [testRows, setTestRows] = useState<TestAccountRow[]>([]);
  const [testChannel, setTestChannel] = useState<ChannelId>("trae");
  // 运行中网关的实时账号状态：`channel` → `{ [accountId]: { inUse, lastUsedAt } }`。
  const [live, setLive] = useState<Record<string, Record<string, LiveAccount>>>({});

  const refresh = useCallback(async () => {
    try {
      const result = await invokeCmd<GatewayStatus>("gateway_status");
      setStatus(result);
      setConfig(result?.config || null);
      setLoadError(null);
      setLoaded(true);
    } catch (err) {
      setLoadError(errorText(err));
      setLoaded(true);
    }
  }, []);

  const loadCredits = useCallback(async (silent = false) => {
    setCreditsBusy(true);
    try {
      const result = await invokeCmd<CreditsResult>("gateway_credits");
      setCredits(result?.accounts || {});
    } catch (err) {
      if (!silent) toast(errorText(err), "err");
    } finally {
      setCreditsBusy(false);
    }
  }, [toast]);

  const runCheckin = useCallback(async () => {
    setBusy((b) => ({ ...b, checkin: true }));
    try {
      const result = await invokeCmd<CheckinResult>("gateway_checkin");
      setCheckinResult(Array.isArray(result?.channels) ? result.channels : []);
      setCheckinOpen(true);
    } catch (err) {
      toast(errorText(err), "err");
    } finally {
      setBusy((b) => ({ ...b, checkin: false }));
    }
  }, [toast]);

  const testChannelAvailability = useCallback(
    async (channelId: ChannelId) => {
      setTesting((t) => ({ ...t, [channelId]: true }));
      try {
        const result = await invokeCmd<TestAccountsResult>("gateway_test_accounts", {
          channel: channelId,
        });
        const rows = Array.isArray(result?.accounts) ? result.accounts : [];
        setTestRows(rows);
        setTestChannel(channelId);
        setTestResult((r) => {
          const next = { ...r };
          for (const row of rows) {
            next[`${channelId}/${row.accountId}`] = {
              ok: row.available === true,
              message: row.message || (row.available ? "可用" : "不可用"),
            };
          }
          return next;
        });
        setTestOpen(true);
      } catch (err) {
        toast(errorText(err), "err");
      } finally {
        setTesting((t) => ({ ...t, [channelId]: false }));
      }
    },
    [toast]
  );

  useEffect(() => {
    if (active) void refresh();
  }, [active, refresh]);

  useEffect(() => {
    if (loaded) void loadCredits(true);
  }, [loaded, loadCredits]);

  useEffect(() => {
    const timer = window.setInterval(() => setNowMs(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, []);

  // 网关运行时每 2 秒拉一次在途请求数 / 最近调用时间，页面不可见时暂停。
  useEffect(() => {
    if (!active || !status?.running) return;
    let cancelled = false;
    const pull = async () => {
      if (document.hidden) return;
      try {
        const result = await invokeCmd<Record<string, { accounts?: (LiveAccount & { id: string })[] }>>(
          "gateway_live_accounts"
        );
        if (cancelled) return;
        const next: Record<string, Record<string, LiveAccount>> = {};
        for (const [ch, provider] of Object.entries(result || {})) {
          const map: Record<string, LiveAccount> = {};
          for (const acc of provider?.accounts || []) {
            map[acc.id] = { inUse: acc.inUse ?? 0, lastUsedAt: acc.lastUsedAt ?? null };
          }
          next[ch] = map;
        }
        setLive(next);
      } catch {
        // 网关短暂不可达时保持上次结果，下一轮再试。
      }
    };
    void pull();
    const timer = window.setInterval(() => void pull(), 2000);
    return () => {
      cancelled = true;
      window.clearInterval(timer);
    };
  }, [active, status?.running]);

  const run = useCallback(
    async (key: string, action: () => Promise<void>) => {
      if (busy[key]) return;
      setBusy((b) => ({ ...b, [key]: true }));
      try {
        await action();
      } catch (err) {
        toast(errorText(err), "err");
      } finally {
        setBusy((b) => ({ ...b, [key]: false }));
      }
    },
    [busy, toast]
  );

  const syncClaudeModels = useCallback(
    () =>
      run("sync-claude", async () => {
        const result = await invokeCmd<SyncClaudeResult>("gateway_sync_claude_models");
        const count = Array.isArray(result?.models) ? result.models.length : 0;
        if (count === 0) {
          toast("网关没有已勾选的模型，Claude 配置未改动", "err");
          return;
        }
        toast(
          `已同步 ${count} 个模型到 Claude${result?.restarted ? "，桥接已重启" : ""}`,
          "ok"
        );
      }),
    [run, toast]
  );

  const applyConfig = useCallback((result: any) => {
    if (result?.config) setConfig(result.config);
  }, []);

  const start = () =>
    run("start", async () => {
      const result = await invokeCmd("gateway_start");
      setStatus((prev) => ({ ...(prev || {}), ...(result || {}) }));
      await refresh();
      toast("网关已启动", "ok");
    });

  const stop = () =>
    run("stop", async () => {
      await invokeCmd("gateway_stop");
      await refresh();
      toast("网关已停止", "info");
    });

  const restart = () =>
    run("restart", async () => {
      await invokeCmd("gateway_restart");
      await refresh();
      toast("网关已重启", "ok");
    });

  const toggleModel = (channelId: ChannelId, modelId: string, enabled: boolean) =>
    run(`model:${modelId}`, async () => {
      const result = await invokeCmd("gateway_set_model", { channel: channelId, model: modelId, enabled });
      applyConfig(result);
    });

  const reorderAccounts = (channelId: ChannelId, order: string[]) =>
    run(`reorder:${channelId}`, async () => {
      const result = await invokeCmd("gateway_reorder_accounts", { channel: channelId, order });
      applyConfig(result);
    });

  const removeAccount = (channelId: ChannelId, accountId: string, nickname?: string) => {
    const label = nickname || accountId;
    if (!window.confirm(`删除账号「${label}」？该账号的凭据会一并移除，此操作不可撤销。`)) return;
    run(`remove:${accountId}`, async () => {
      const result = await invokeCmd("gateway_remove_account", {
        channel: channelId,
        accountId,
      });
      applyConfig(result);
      setTestResult((r) => {
        const next = { ...r };
        delete next[`${channelId}/${accountId}`];
        return next;
      });
      await refresh();
      toast(`已删除账号：${label}`, "ok");
    });
  };

  const switchRaccoonAccount = (accountId: string, nickname?: string) => {
    const label = nickname || accountId;
    run(`raccoon-switch:${accountId}`, async () => {
      const result = await invokeCmd<{ nickname?: string }>("gateway_raccoon_switch_account", {
        accountId,
      });
      toast(`小浣熊客户端已切换到：${result?.nickname || label}`, "ok");
      // 切号后立刻测一遍：被新登录顶掉/失效的账号会在这里现形，而不是等到
      // 下一次聊天请求才发现整池 401。
      void testChannelAvailability("raccoon");
    });
  };

  const refreshModels = () =>
    run(`catalog:${channel}`, async () => {
      await invokeCmd("gateway_refresh_models", { channel });
      await refresh();
      toast("模型清单已刷新", "ok");
    });

  const submitImport = () =>
    run("import", async () => {
      const result = await invokeCmd("gateway_import_credential", {
        channel,
        jsonText: importText,
        nickname: importNickname || null,
      });
      applyConfig(result);
      setImportOpen(false);
      setImportText("");
      setImportNickname("");
      await refresh();
      toast("凭据已导入", "ok");
    });

  const openLogin = () =>
    run("login", async () => {
      const result = await invokeCmd("gateway_open_login", { channel });
      if (OAUTH_LOGIN_CHANNELS.has(channel)) {
        const title = CHANNELS.find((c) => c.id === channel)?.title || channel;
        toast(`已打开 ${title} 授权页，登录完成后会自动添加账号…`, "info");
        for (let i = 0; i < 200; i++) {
          await new Promise((resolve) => window.setTimeout(resolve, 1500));
          const state = await invokeCmd<{ status?: string; message?: string }>(
            "gateway_channel_login_status",
            { channel }
          );
          if (state?.status === "success") {
            await refresh();
            toast(state.message || `${title} 账号已添加`, "ok");
            return;
          }
          if (state?.status === "failed") {
            toast(state.message || `${title} 登录失败`, "err");
            return;
          }
        }
        toast(`等待 ${title} 登录超时`, "err");
        return;
      }
      toast(`已在浏览器打开登录页：${result?.url || ""}`, "info");
    });

  const provider = providerOf(config || undefined, channel);
  const catalogModels = provider.catalog?.models || [];
  const enabled = provider.enabledModels || [];
  // 已勾选的模型排到最前，其余保持目录原顺序（排序稳定）。
  const sortedModels = [
    ...catalogModels.filter((m) => enabled.includes(m.id)),
    ...catalogModels.filter((m) => !enabled.includes(m.id)),
  ];
  const accounts = provider.accounts || [];
  const catalogIds = new Set(catalogModels.map((m) => m.id));
  const unknownEnabled = enabled.filter((id) => !catalogIds.has(id));
  const statusLabel = STATUS_LABELS[status?.state || "stopped"] || [status?.state || "未知", "muted"];

  const [copiedKey, setCopiedKey] = useState(false);
  const copyApiKey = useCallback(
    async (key: string) => {
      // Tauri WebView 在非安全上下文下可能没有 navigator.clipboard，回退到 execCommand。
      try {
        if (navigator.clipboard?.writeText) {
          await navigator.clipboard.writeText(key);
        } else {
          const el = document.createElement("textarea");
          el.value = key;
          el.style.position = "fixed";
          el.style.opacity = "0";
          document.body.appendChild(el);
          el.select();
          document.execCommand("copy");
          document.body.removeChild(el);
        }
        setCopiedKey(true);
        window.setTimeout(() => setCopiedKey(false), 1500);
      } catch {
        toast("复制失败，请手动选中复制", "err");
      }
    },
    [toast]
  );

  const moveAccount = useCallback(
    (accountId: string, delta: number) => {
      const ids = accounts.map((a) => a.id);
      const from = ids.indexOf(accountId);
      const to = from + delta;
      if (from < 0 || to < 0 || to >= ids.length) return;
      const next = ids.slice();
      next.splice(from, 1);
      next.splice(to, 0, accountId);
      void reorderAccounts(channel, next);
    },
    [accounts, channel, reorderAccounts]
  );

  const startDrag = (event: ReactPointerEvent, accountId: string) => {
    if (event.button !== 0) return;
    const ids = accounts.map((a) => a.id);
    if (ids.length < 2) return;
    event.preventDefault();
    event.stopPropagation();
    dragOrderRef.current = ids;
    dragStartOrderRef.current = ids;
    dragMovedRef.current = false;
    dragMetaRef.current = { pointerId: event.pointerId, channel };
    setDragOrder(ids);
    setDragId(accountId);
  };

  useEffect(() => {
    if (!dragId) return;
    const meta = dragMetaRef.current;
    if (!meta) return;
    const move = (event: PointerEvent) => {
      if (event.pointerId !== meta.pointerId) return;
      event.preventDefault();
      const order = dragOrderRef.current;
      const list = listRef.current;
      if (!order || !list) return;
      const rows = Array.from(list.querySelectorAll<HTMLElement>(".gateway-account-row"));
      if (rows.length === 0) return;
      let target = rows.length - 1;
      for (let i = 0; i < rows.length; i++) {
        const rect = rows[i].getBoundingClientRect();
        if (event.clientY < rect.top + rect.height / 2) {
          target = i;
          break;
        }
      }
      const from = order.indexOf(dragId);
      if (from < 0 || target === from) return;
      const next = order.slice();
      next.splice(from, 1);
      next.splice(target, 0, dragId);
      dragOrderRef.current = next;
      dragMovedRef.current = true;
      setDragOrder(next);
      if (event.clientY > window.innerHeight - 72) window.scrollBy(0, 16);
      else if (event.clientY < 72) window.scrollBy(0, -16);
    };
    const finish = (event: PointerEvent) => {
      if (event.pointerId !== meta.pointerId) return;
      const order = dragOrderRef.current;
      const moved = dragMovedRef.current;
      dragOrderRef.current = null;
      dragStartOrderRef.current = null;
      dragMetaRef.current = null;
      dragMovedRef.current = false;
      setDragOrder(null);
      setDragId(null);
      if (!moved || !order) return;
      const base = accounts.map((a) => a.id);
      if (order.join("\u0000") === base.join("\u0000")) return;
      void reorderAccounts(meta.channel, order);
    };
    const cancel = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      dragOrderRef.current = null;
      dragStartOrderRef.current = null;
      dragMetaRef.current = null;
      dragMovedRef.current = false;
      setDragOrder(null);
      setDragId(null);
    };
    window.addEventListener("pointermove", move, { passive: false });
    window.addEventListener("pointerup", finish);
    window.addEventListener("pointercancel", finish);
    window.addEventListener("keydown", cancel);
    return () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", finish);
      window.removeEventListener("pointercancel", finish);
      window.removeEventListener("keydown", cancel);
    };
  }, [dragId, accounts, reorderAccounts]);

  return (
    <div className="aa-page-body">
      <PageHeader
        title="模型网关"
        actions={
          <div className="flex items-center gap-2">
            <span className={`badge ${statusLabel[1]}`}>{statusLabel[0]}</span>
            {status?.running ? (
              <Button variant="outline" size="sm" onClick={stop} disabled={busy.stop}>
                停止
              </Button>
            ) : (
              <Button size="sm" onClick={start} disabled={busy.start}>
                启动
              </Button>
            )}
            <Button variant="outline" size="sm" onClick={restart} disabled={busy.restart}>
              重启
            </Button>
          </div>
        }
      />

      {loadError ? <ErrorState title="网关状态读取失败" description={loadError} /> : null}
      {!loaded ? <div className="ui-panel">加载中…</div> : null}

      <div className="ui-panel gateway-summary">
        <div className="gateway-summary-item">
          <span className="gateway-summary-label">地址</span>
          <span className="font-mono text-sm">http://127.0.0.1:{status?.port || 18832}</span>
        </div>
        <div className="gateway-summary-item">
          <span className="gateway-summary-label">API Key</span>
          <span className="gateway-api-key font-mono text-xs" title={config?.apiKey || undefined}>
            {config?.apiKey || "—"}
          </span>
          {config?.apiKey ? (
            <button
              type="button"
              className="gateway-copy-key"
              title="复制 API Key"
              onClick={() => copyApiKey(config.apiKey || "")}
            >
              {copiedKey ? "已复制" : "复制"}
            </button>
          ) : null}
        </div>
        <div className="gateway-summary-item">
          <span className="gateway-summary-label">凭据账号</span>
          <span className="text-sm">{status?.credentialAccounts ?? 0} 个</span>
        </div>
        <div className="gateway-summary-item gateway-summary-actions">
          <div className="flex items-center gap-2">
            <Button variant="outline" size="sm" onClick={() => void runCheckin()} disabled={busy.checkin}>
              {busy.checkin ? "签到中…" : "一键签到"}
            </Button>
          </div>
        </div>
      </div>

      <div className="segmented gateway-channel-tabs" role="tablist" aria-label="模型渠道">
        {CHANNELS.map((item) => (
          <button
            key={item.id}
            type="button"
            role="tab"
            aria-selected={channel === item.id}
            className={channel === item.id ? "active" : ""}
            onClick={() => setChannel(item.id)}
          >
            {item.title}
          </button>
        ))}
      </div>

      <div className="aa-settings-layout flex flex-col gap-4">
        <div className="flex flex-col gap-4">
          <Widget
            title="账号池"
            actions={
              <div className="flex items-center gap-2">
                <Button
                  variant="outline"
                  size="sm"
                  onClick={() => void loadCredits()}
                  disabled={creditsBusy}
                >
                  {creditsBusy ? "查询积分中…" : "刷新积分"}
                </Button>
                <Button variant="outline" size="sm" onClick={openLogin} disabled={busy.login}>
                  网页登录
                </Button>
                <Button variant="outline" size="sm" onClick={() => setImportOpen(true)}>
                  JSON 导入
                </Button>
              </div>
            }
          >
            {accounts.length === 0 ? (
              <EmptyState
                title="暂无账号"
                description="使用 JSON 导入或网页登录添加账号。"
              />
            ) : (
              <div
                ref={listRef}
                className={`gateway-account-list${dragId ? " is-dragging" : ""}`}
              >
                {(dragOrder
                  ? dragOrder
                      .map((id) => accounts.find((a) => a.id === id))
                      .filter((a): a is GatewayAccount => Boolean(a))
                  : accounts
                ).map((account, index) => {
                  const cooling = account.coolUntil != null && Number(account.coolUntil) > nowMs;
                  const dragging = dragId === account.id;
                  return (
                    <div
                      key={account.id}
                      className={`gateway-account-row${dragging ? " is-dragging" : ""}`}
                    >
                      <span className="gateway-account-order">{index + 1}</span>
                      <span
                        className="gateway-drag-handle"
                        role="button"
                        tabIndex={0}
                        aria-label={`拖动调整 ${account.nickname || account.id} 的顺序`}
                        title="拖动调整顺序（可用上下方向键）"
                        onPointerDown={(e) => startDrag(e, account.id)}
                        onKeyDown={(e) => {
                          if (e.key === "ArrowUp") {
                            e.preventDefault();
                            moveAccount(account.id, -1);
                          } else if (e.key === "ArrowDown") {
                            e.preventDefault();
                            moveAccount(account.id, 1);
                          }
                        }}
                      >
                        ⋮⋮
                      </span>
                      <div className="gateway-account-main">
                        <span className="gateway-account-name">
                          {account.nickname || account.id}
                        </span>
                        <span className="gateway-account-id font-mono">{account.id}</span>
                      </div>
                      {(() => {
                        const info = live[channel]?.[account.id];
                        const inUse = info?.inUse ?? 0;
                        if (inUse > 0) {
                          return (
                            <span className="badge ok gateway-account-live" title="当前有请求正在使用此账号">
                              <span className="gateway-live-dot" />
                              调用中{inUse > 1 ? ` ×${inUse}` : ""}
                            </span>
                          );
                        }
                        const last = info?.lastUsedAt;
                        if (last && nowMs - last < RECENT_USE_MS) {
                          return (
                            <span className="badge muted" title={`最近调用：${fmtTime(last)}`}>
                              最近使用
                            </span>
                          );
                        }
                        return null;
                      })()}
                      <span
                        className="gateway-account-credits"
                        title={
                          credits[`${channel}/${account.id}`]?.error ||
                          "剩余积分"
                        }
                      >
                        {(() => {
                          const info = credits[`${channel}/${account.id}`];
                          if (!info) return <span className="gateway-credits is-unknown">—</span>;
                          if (info.total == null) {
                            return <span className="badge muted">积分未知</span>;
                          }
                          return <span className="gateway-credits">{formatCredits(info.total)} 积分</span>;
                        })()}
                      </span>
                      {account.region ? <span className="badge muted">{account.region}</span> : null}
                      {account.disabled ? (
                        <span className="badge muted">已停用</span>
                      ) : cooling ? (
                        <span className="badge warn">冷却中 · {coolRemaining(Number(account.coolUntil), nowMs)}</span>
                      ) : account.authError ? (
                        <span className="badge err" title={account.authError}>
                          登录态失效 · 需重新登录
                        </span>
                      ) : account.coolReason && String(account.coolReason).includes("登录态失效") ? (
                        <span className="badge err" title={account.coolReason}>
                          登录态失效 · 需重新登录
                        </span>
                      ) : (() => {
                        const key = `${channel}/${account.id}`;
                        const checking = testing[channel] === true;
                        const answer = testResult[key];
                        const label = checking
                          ? "测试中…"
                          : answer
                          ? answer.ok
                            ? "可用"
                            : "不可用"
                          : "可用";
                        const tone = answer && !answer.ok ? "err" : "ok";
                        const tip = answer?.message
                          ? `${answer.message}（点击测试本组全部账号）`
                          : "点击测试本组全部账号可用性";
                        return (
                          <button
                            type="button"
                            className={`badge ${tone} gateway-availability`}
                            title={tip}
                            onClick={() => void testChannelAvailability(channel)}
                          >
                            {label}
                          </button>
                        );
                      })()}
                      {channel === "raccoon" ? (
                        <button
                          type="button"
                          className="gateway-switch-account"
                          title="把小浣熊桌面客户端切到此账号"
                          aria-label={`切换桌面端到 ${account.nickname || account.id}`}
                          disabled={busy[`raccoon-switch:${account.id}`]}
                          onClick={() => switchRaccoonAccount(account.id, account.nickname)}
                        >
                          {busy[`raccoon-switch:${account.id}`] ? "切换中…" : "切号"}
                        </button>
                      ) : null}
                      <button
                        type="button"
                        className="gateway-remove-account"
                        title="删除此账号"
                        aria-label={`删除 ${account.nickname || account.id}`}
                        onClick={() => removeAccount(channel, account.id, account.nickname)}
                      >
                        删除
                      </button>
                    </div>
                  );
                })}
              </div>
            )}
            <p className="gateway-hint">拖动账号调整尝试顺序：第一个不可用（限流 / 过期 / 槽位满）时自动尝试下一个。</p>
          </Widget>

          <Widget
            title={`${CHANNELS.find((c) => c.id === channel)?.title} 模型`}
            actions={
              <div className="flex items-center gap-2">
                <Button
                  variant="outline"
                  size="sm"
                  onClick={() => void syncClaudeModels()}
                  disabled={busy["sync-claude"]}
                >
                  {busy["sync-claude"] ? "同步中…" : "同步 Claude 模型"}
                </Button>
                <Button variant="outline" size="sm" onClick={refreshModels} disabled={busy[`catalog:${channel}`]}>
                  刷新清单
                </Button>
              </div>
            }
          >
            {catalogModels.length === 0 ? (
              <EmptyState
                title="暂无模型清单"
                description="点击「刷新清单」从上游拉取一次，结果会缓存到本机。"
                action={
                  <Button variant="outline" size="sm" onClick={refreshModels} disabled={busy[`catalog:${channel}`]}>
                    刷新清单
                  </Button>
                }
              />
            ) : (
              <div className="gateway-model-list">
                {sortedModels.map((model) => {
                  const checked = enabled.includes(model.id);
                  return (
                    <label key={model.id} className="gateway-model-row">
                      <input
                        type="checkbox"
                        checked={checked}
                        onChange={(e) => toggleModel(channel, model.id, e.target.checked)}
                      />
                      <span className="gateway-model-name">{model.name || model.id}</span>
                      <span className="gateway-model-id font-mono">{model.id}</span>
                      {model.reasoning ? <span className="badge muted">推理</span> : null}
                      {(model.input || []).includes("image") ? <span className="badge muted">图片</span> : null}
                    </label>
                  );
                })}
                {unknownEnabled.map((id) => (
                  <label key={id} className="gateway-model-row">
                    <input type="checkbox" checked onChange={(e) => toggleModel(channel, id, e.target.checked)} />
                    <span className="gateway-model-name">{id}</span>
                    <span className="badge muted">已启用</span>
                  </label>
                ))}
              </div>
            )}
            <p className="gateway-hint">
              上次刷新：{fmtTime(provider.catalog?.fetchedAt)}
            </p>
          </Widget>
        </div>
      </div>

      <Dialog open={testOpen} onOpenChange={setTestOpen}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>可用性测试</DialogTitle>
            <DialogDescription>
              {CHANNELS.find((c) => c.id === testChannel)?.title || testChannel} 账号池测试结果，失败优先显示。
            </DialogDescription>
          </DialogHeader>
          <div className="gateway-checkin-list">
            {testRows
              .slice()
              .sort((a, b) => Number(a.available) - Number(b.available))
              .map((row) => (
                <div key={row.accountId} className="gateway-checkin-row">
                  <span className={row.available ? "gateway-checkin-line" : "gateway-checkin-line is-failed"}>
                    {row.nickname || row.accountId}：{row.available ? "可用" : "不可用"}
                    {row.message ? ` · ${row.message}` : ""}
                  </span>
                </div>
              ))}
            {testRows.length === 0 ? <p className="gateway-hint">该渠道暂无账号。</p> : null}
          </div>
          <DialogFooter>
            <Button size="sm" onClick={() => setTestOpen(false)}>
              关闭
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      <Dialog open={checkinOpen} onOpenChange={setCheckinOpen}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>签到结果</DialogTitle>
            <DialogDescription>按渠道汇总本次一键签到结果，失败优先显示。</DialogDescription>
          </DialogHeader>
          <div className="gateway-checkin-list">
            {checkinResult
              .slice()
              .sort((a, b) => Number(b.failed > 0) - Number(a.failed > 0))
              .map((item) => (
                <div key={item.channel} className="gateway-checkin-row">
                  <span className={item.failed > 0 ? "gateway-checkin-line is-failed" : "gateway-checkin-line"}>
                    {describeCheckin(item)}
                  </span>
                </div>
              ))}
            {checkinResult.length === 0 ? <p className="gateway-hint">没有可签到的账号。</p> : null}
          </div>
          <DialogFooter>
            <Button size="sm" onClick={() => setCheckinOpen(false)}>
              关闭
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

            <Dialog open={importOpen} onOpenChange={setImportOpen}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>JSON 导入凭据</DialogTitle>
            <DialogDescription>
              粘贴账号凭据 JSON，导入后仅保存在本机 0600 权限文件中。
            </DialogDescription>
          </DialogHeader>
          <div className="flex flex-col gap-2">
            <input
              className="field"
              placeholder="昵称（可选）"
              value={importNickname}
              onChange={(e) => setImportNickname(e.target.value)}
            />
            <textarea
              className="field gateway-import-textarea"
              rows={10}
              placeholder='{"access_token": "...", ...}'
              value={importText}
              onChange={(e) => setImportText(e.target.value)}
            />
          </div>
          <DialogFooter>
            <Button variant="outline" size="sm" onClick={() => setImportOpen(false)}>
              取消
            </Button>
            <Button size="sm" disabled={!importText.trim() || busy.import} onClick={submitImport}>
              导入
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </div>
  );
}
