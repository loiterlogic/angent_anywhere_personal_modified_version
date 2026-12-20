import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { errorText, invokeCmd } from "@/api";
import { useApp } from "@/AppContext";
import { PageHeader } from "@/components/ui/page-header";
import { Icon } from "@/lib/appFormat";

const CODEX_USAGE_INTERVAL_MS = 60000;
const CODEX_LOGIN_POLL_MS = 800;

function fmtCodexTime(value: any, fallback?: string): string {
  if (value == null || value === "") return fallback || "—";
  let ms: number;
  if (typeof value === "number") ms = value;
  else ms = Date.parse(String(value));
  if (!Number.isFinite(ms)) return String(value);
  try {
    return new Date(ms).toLocaleString("zh-CN", { hour12: false });
  } catch {
    return String(value);
  }
}

function codexRemainingPercent(usedPercent: any): number | null {
  if (usedPercent == null || usedPercent === "") return null;
  const used = Number(usedPercent);
  if (!Number.isFinite(used)) return null;
  return Math.max(0, Math.min(100, 100 - used));
}

function codexResetText(resetsAt: any): string {
  if (resetsAt == null || resetsAt === "") return "";
  const sec = Number(resetsAt);
  if (!Number.isFinite(sec)) return "";
  try {
    const parts = new Intl.DateTimeFormat("zh-CN", {
      year: "numeric",
      month: "2-digit",
      day: "2-digit",
      hour: "2-digit",
      minute: "2-digit",
      hourCycle: "h23",
    }).formatToParts(new Date(sec * 1000));
    const map: Record<string, string> = {};
    parts.forEach((part) => {
      map[part.type] = part.value;
    });
    return `${map.year}-${map.month}-${map.day} ${map.hour}:${map.minute}`;
  } catch {
    return "";
  }
}

function normalizeCodexLogin(raw: any) {
  const login = raw && typeof raw === "object" ? raw : {};
  const statuses = ["idle", "authorizing", "ready", "error"];
  const status = statuses.indexOf(login.status) >= 0 ? login.status : "idle";
  return {
    status,
    message: login.message != null ? String(login.message) : "",
    url: login.url ? String(login.url) : null,
  };
}

function codexMergeUsage(oldUsage: any, newUsage: any) {
  if (!newUsage) return oldUsage || null;
  if (!oldUsage) return newUsage;
  const merged = { ...newUsage };
  const hasNewPrimary =
    merged.primaryUsedPercent != null && Number.isFinite(Number(merged.primaryUsedPercent));
  const hasNewSecondary =
    merged.secondaryUsedPercent != null && Number.isFinite(Number(merged.secondaryUsedPercent));
  if (merged.error && !hasNewPrimary && oldUsage.primaryUsedPercent != null) {
    merged.primaryUsedPercent = oldUsage.primaryUsedPercent;
    merged.primaryWindowMinutes = oldUsage.primaryWindowMinutes;
    merged.primaryResetsAt = oldUsage.primaryResetsAt;
  }
  if (merged.error && !hasNewSecondary && oldUsage.secondaryUsedPercent != null) {
    merged.secondaryUsedPercent = oldUsage.secondaryUsedPercent;
    merged.secondaryWindowMinutes = oldUsage.secondaryWindowMinutes;
    merged.secondaryResetsAt = oldUsage.secondaryResetsAt;
  }
  return merged;
}

function quotaLevel(remaining: number | null): string {
  if (remaining == null) return "muted";
  if (remaining <= 50) return remaining >= 20 ? "warn" : "err";
  return "ok";
}

function quotaLabel(remaining: number | null): string {
  if (remaining == null) return "暂无数据";
  if (remaining > 50) return "正常";
  return remaining >= 20 ? "偏低" : "危险";
}

function QuotaGauge({ label, usedPercent, resetsAt }: { label: string; usedPercent: any; resetsAt: any }) {
  const remaining = codexRemainingPercent(usedPercent);
  const level = quotaLevel(remaining);
  const resetText = codexResetText(resetsAt);
  if (remaining == null) {
    return (
      <div className="quota-gauge">
        <div className="quota-gauge-head">
          <span className="quota-gauge-label">{label}</span>
          <span className="quota-gauge-state muted">暂无数据</span>
        </div>
        <div className="quota-gauge-value">—</div>
        <div className="quota-progress">
          <span className="muted" style={{ width: "0%" }} />
        </div>
      </div>
    );
  }
  return (
    <div className="quota-gauge">
      <div className="quota-gauge-head">
        <span className="quota-gauge-label">{label}</span>
        <span className={`quota-gauge-state ${level}`}>{quotaLabel(remaining)}</span>
      </div>
      <div className="quota-gauge-value">
        {Math.round(remaining)}
        <small>%</small>
      </div>
      <div className="quota-progress">
        <span className={level} style={{ width: `${remaining.toFixed(1)}%` }} />
      </div>
      <div className="quota-gauge-foot">
        <span className="font-mono-num">已消耗 {Number(usedPercent)}%</span>
        {resetText ? <span className="font-mono-num">{resetText}</span> : null}
      </div>
    </div>
  );
}

function CodexUsageView({ usage }: { usage: any }) {
  if (!usage) return <div className="codex-usage-empty">暂无额度数据</div>;
  const hasPrimary =
    usage.primaryUsedPercent != null && Number.isFinite(Number(usage.primaryUsedPercent));
  const hasSecondary =
    usage.secondaryUsedPercent != null && Number.isFinite(Number(usage.secondaryUsedPercent));
  const fetched = fmtCodexTime(usage.fetchedAt, "");
  return (
    <>
      {usage.error ? <div className="codex-usage-error">额度获取失败：{usage.error}</div> : null}
      {!hasPrimary && !hasSecondary ? (
        !usage.error ? <div className="codex-usage-empty">暂无额度数据</div> : null
      ) : (
        <div className="quota-grid">
          <QuotaGauge
            label="5 小时窗口额度"
            usedPercent={hasPrimary ? usage.primaryUsedPercent : null}
            resetsAt={hasPrimary ? usage.primaryResetsAt : null}
          />
          <QuotaGauge
            label="7 天周额度"
            usedPercent={hasSecondary ? usage.secondaryUsedPercent : null}
            resetsAt={hasSecondary ? usage.secondaryResetsAt : null}
          />
        </div>
      )}
      {fetched ? <div className="codex-usage-fetched">更新于 {fetched}</div> : null}
    </>
  );
}



function AccountName({
  acc,
  editing,
  editingValue,
  onChangeEditing,
  onStartRename,
  onFinishRename,
}: {
  acc: any;
  editing: boolean;
  editingValue: string;
  onChangeEditing: (value: string) => void;
  onStartRename: () => void;
  onFinishRename: (save: boolean) => void;
}) {
  const inputRef = useRef<HTMLInputElement>(null);
  const displayName = acc?.name ? String(acc.name) : acc?.email ? String(acc.email) : "未命名账号";

  useEffect(() => {
    if (!editing) return;
    const input = inputRef.current;
    if (!input) return;
    input.focus();
    input.select();
  }, [editing]);

  if (editing) {
    return (
      <input
        ref={inputRef}
        type="text"
        className="codex-name-input"
        value={editingValue}
        spellCheck={false}
        autoComplete="off"
        onChange={(event) => onChangeEditing(event.target.value)}
        onKeyDown={(event) => {
          if (event.key === "Enter") {
            event.preventDefault();
            onFinishRename(true);
          } else if (event.key === "Escape") {
            event.preventDefault();
            onFinishRename(false);
          }
        }}
        onBlur={() => onFinishRename(true)}
      />
    );
  }
  return (
    <button type="button" className="codex-name-btn" title="点击重命名" onClick={onStartRename}>
      {displayName}
    </button>
  );
}

export default function CodexPage({ active }: { active: boolean }) {
  const app = useApp();
  const { toast, refreshState, sessionKey } = app;
  const [accounts, setAccounts] = useState<any[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [login, setLogin] = useState({ status: "idle", message: "", url: null as string | null });
  const [busy, setBusy] = useState<Record<string, boolean>>({});
  const [usageLoading, setUsageLoading] = useState(false);
  const [editingId, setEditingId] = useState<string | null>(null);
  const [editingValue, setEditingValue] = useState("");
  const usageCacheRef = useRef<Record<string, any>>({});
  const listSeqRef = useRef(0);
  const loginPollRef = useRef<number | null>(null);
  const usageTimerRef = useRef<number | null>(null);
  const loginPollingRef = useRef(false);
  const renamingRef = useRef(false);
  const accountsRef = useRef<any[] | null>(null);
  accountsRef.current = accounts;

  const applyCachedUsage = useCallback((list: any[]) => {
    const cache = usageCacheRef.current || {};
    return list.map((acc) => {
      if (!acc || !Object.prototype.hasOwnProperty.call(cache, acc.id)) return acc;
      const cached = cache[acc.id];
      if (!cached) return acc;
      const accFetched = acc.usage?.fetchedAt ? Number(acc.usage.fetchedAt) : 0;
      const cacheFetched = cached.fetchedAt ? Number(cached.fetchedAt) : 0;
      if (acc.usage && accFetched > cacheFetched) return acc;
      const nextUsage = codexMergeUsage(acc.usage, cached);
      return {
        ...acc,
        usage: nextUsage,
        planType: nextUsage?.planType ? nextUsage.planType : acc.planType,
      };
    });
  }, []);

  const loadAccounts = useCallback(async () => {
    const seq = listSeqRef.current + 1;
    listSeqRef.current = seq;
    setError(null);
    try {
      const res = await invokeCmd("codex_list_accounts");
      if (seq !== listSeqRef.current) return;
      const list = Array.isArray(res?.accounts) ? res.accounts : [];
      setAccounts(applyCachedUsage(list));
      if (res?.login) setLogin(normalizeCodexLogin(res.login));
      setError(null);
    } catch (err) {
      if (seq !== listSeqRef.current) return;
      setError(errorText(err));
    }
  }, [applyCachedUsage]);

  const applyUsageMap = useCallback(
    (map: any) => {
      if (!map || typeof map !== "object") return;
      Object.keys(map).forEach((key) => {
        const entry = map[key];
        if (!entry || typeof entry !== "object") return;
        usageCacheRef.current[key] = codexMergeUsage(usageCacheRef.current[key], entry);
      });
      setAccounts((current) => (current ? applyCachedUsage(current) : current));
    },
    [applyCachedUsage]
  );

  const refreshUsage = useCallback(async () => {
    if (usageLoading) return;
    setUsageLoading(true);
    try {
      const res = await invokeCmd("codex_refresh_usage", {});
      if (res?.usage && typeof res.usage === "object") applyUsageMap(res.usage);
    } catch (err) {
      toast(`刷新额度失败：${errorText(err)}`, "err");
    } finally {
      setUsageLoading(false);
    }
  }, [applyUsageMap, toast, usageLoading]);

  const stopLoginPoll = useCallback(() => {
    if (loginPollRef.current != null) {
      window.clearInterval(loginPollRef.current);
      loginPollRef.current = null;
    }
  }, []);

  const pollLoginState = useCallback(async () => {
    if (loginPollingRef.current) return;
    loginPollingRef.current = true;
    try {
      const res = await invokeCmd("codex_login_state");
      const next = normalizeCodexLogin(res);
      setLogin(next);
      if (next.status !== "authorizing") {
        stopLoginPoll();
        if (next.status === "ready") {
          toast(next.message || "账号添加成功", "ok");
          await loadAccounts();
        } else if (next.status === "error" && next.message) {
          toast(next.message, "err");
        }
      }
    } catch (err) {
      stopLoginPoll();
      setLogin({
        status: "error",
        message: `获取登录状态失败：${errorText(err)}`,
        url: null,
      });
    } finally {
      loginPollingRef.current = false;
    }
  }, [loadAccounts, stopLoginPoll, toast]);

  const startLoginPoll = useCallback(() => {
    stopLoginPoll();
    loginPollRef.current = window.setInterval(() => {
      void pollLoginState();
    }, CODEX_LOGIN_POLL_MS);
  }, [pollLoginState, stopLoginPoll]);

  useEffect(() => {
    if (!active) {
      if (loginPollRef.current != null) stopLoginPoll();
      if (usageTimerRef.current != null) {
        window.clearInterval(usageTimerRef.current);
        usageTimerRef.current = null;
      }
      setEditingId(null);
      setEditingValue("");
      return;
    }
    setError(null);
    void loadAccounts();
    void refreshUsage();
    usageTimerRef.current = window.setInterval(() => {
      if (document.visibilityState === "visible" && active) void refreshUsage();
    }, CODEX_USAGE_INTERVAL_MS);
    return () => {
      if (usageTimerRef.current != null) {
        window.clearInterval(usageTimerRef.current);
        usageTimerRef.current = null;
      }
      stopLoginPoll();
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [active, sessionKey]);

  useEffect(() => {
    if (active && login.status === "authorizing" && loginPollRef.current == null) {
      startLoginPoll();
    }
  }, [active, login.status, startLoginPoll]);

  useEffect(() => {
    if (!active) return undefined;
    const onVisible = () => {
      if (document.visibilityState === "visible") {
        void loadAccounts();
        void refreshUsage();
      }
    };
    const onFocus = () => {
      void loadAccounts();
      void refreshUsage();
    };
    document.addEventListener("visibilitychange", onVisible);
    window.addEventListener("focus", onFocus);
    return () => {
      document.removeEventListener("visibilitychange", onVisible);
      window.removeEventListener("focus", onFocus);
    };
  }, [active, loadAccounts, refreshUsage]);

  const startLogin = async () => {
    if (busy.add) return;
    stopLoginPoll();
    setBusy((b) => ({ ...b, add: true }));
    setLogin({ status: "authorizing", message: "正在启动浏览器授权…", url: null });
    try {
      const res = await invokeCmd("codex_start_login");
      const next = normalizeCodexLogin(res);
      if (next.status !== "authorizing") next.status = "authorizing";
      setLogin(next);
      if (active) startLoginPoll();
    } catch (err) {
      const message = `发起登录失败：${errorText(err)}`;
      setLogin({ status: "error", message, url: null });
      toast(message, "err");
    } finally {
      setBusy((b) => ({ ...b, add: false }));
    }
  };

  const cancelLogin = async () => {
    stopLoginPoll();
    try {
      const res = await invokeCmd("codex_cancel_login");
      const next = normalizeCodexLogin(res);
      const message = next.message || "已取消登录";
      setLogin({ status: "idle", message, url: null });
      toast(message, "info");
    } catch (err) {
      toast(`取消登录失败：${errorText(err)}`, "err");
    }
  };

  const startRename = (acc: any) => {
    setEditingId(String(acc.id));
    setEditingValue(String(acc.name == null ? "" : acc.name));
  };

  const finishRename = async (save: boolean) => {
    const accountId = editingId;
    if (accountId == null || renamingRef.current) return;
    const acc = (accountsRef.current || []).find((item) => item && String(item.id) === accountId);
    if (!acc) {
      setEditingId(null);
      setEditingValue("");
      return;
    }
    if (!save) {
      setEditingId(null);
      setEditingValue("");
      return;
    }
    const name = String(editingValue || "").trim();
    if (!name) {
      toast("账号名称不能为空", "err");
      return;
    }
    if (String(acc.name == null ? "" : acc.name) === name) {
      setEditingId(null);
      setEditingValue("");
      return;
    }
    renamingRef.current = true;
    try {
      await invokeCmd("codex_rename_account", { accountId, name });
      setAccounts((current) =>
        current ? current.map((item) => (item && item.id === acc.id ? { ...item, name } : item)) : current
      );
      setEditingId(null);
      setEditingValue("");
      toast("账号已重命名", "ok");
      await loadAccounts();
    } catch (err) {
      toast(`重命名失败：${errorText(err)}`, "err");
    } finally {
      renamingRef.current = false;
    }
  };

  const switchAccount = async (accountId: string) => {
    const key = `switch:${accountId}`;
    if (busy[key]) return;
    setBusy((b) => ({ ...b, [key]: true }));
    const acc = (accountsRef.current || []).find((item) => item && String(item.id) === accountId);
    try {
      await invokeCmd("codex_switch_account", { accountId });
      const label = acc ? acc.name || acc.email || accountId : accountId;
      toast(`已切换到 ${label}`, "ok");
      await loadAccounts();
    } catch (err) {
      toast(`切换失败：${errorText(err)}`, "err");
    } finally {
      setBusy((b) => ({ ...b, [key]: false }));
    }
  };

  const deleteAccount = async (accountId: string) => {
    const acc = (accountsRef.current || []).find((item) => item && String(item.id) === accountId);
    if (!acc) return;
    const label = acc.name || acc.email || accountId;
    const message = acc.isActive
      ? `确定删除当前账号「${label}」吗？删除后将自动切换到剩余的第一个账号。`
      : `确定删除账号「${label}」吗？`;
    if (!window.confirm(message)) return;
    const key = `delete:${accountId}`;
    if (busy[key]) return;
    setBusy((b) => ({ ...b, [key]: true }));
    try {
      await invokeCmd("codex_delete_account", { accountId });
      toast("账号已删除", "ok");
      if (editingId === accountId) {
        setEditingId(null);
        setEditingValue("");
      }
      delete usageCacheRef.current[accountId];
      await loadAccounts();
    } catch (err) {
      toast(`删除失败：${errorText(err)}`, "err");
    } finally {
      setBusy((b) => ({ ...b, [key]: false }));
    }
  };

  const importAccounts = async () => {
    if (busy.import) return;
    setBusy((b) => ({ ...b, import: true }));
    try {
      const res = await invokeCmd("codex_import_accounts");
      if (!res || res.cancelled) return;
      if (res.ok) {
        const added = res.added != null ? res.added : 0;
        const skipped = res.skipped != null ? res.skipped : 0;
        toast(`已导入新增 ${added} 个账号，跳过 ${skipped} 个`, "ok");
        await loadAccounts();
      } else if (res.message) {
        toast(String(res.message), "err");
      }
    } catch (err) {
      toast(`导入失败：${errorText(err)}`, "err");
    } finally {
      setBusy((b) => ({ ...b, import: false }));
    }
  };

  const exportAccounts = async () => {
    if (busy.export) return;
    setBusy((b) => ({ ...b, export: true }));
    try {
      const res = await invokeCmd("codex_export_accounts");
      if (!res || res.cancelled) return;
      if (res.ok) {
        toast(`已导出到 ${String(res.path || "")}（导出文件包含登录凭据，请妥善保管）`, "ok");
      } else if (res.message) {
        toast(String(res.message), "err");
      }
    } catch (err) {
      toast(`导出失败：${errorText(err)}`, "err");
    } finally {
      setBusy((b) => ({ ...b, export: false }));
    }
  };

  const renderLoginStatus = () => {
    const status = login.status || "idle";
    const message = login.message || "";
    if (status === "idle" && !message) return null;
    const cls = status === "ready" ? "ok" : status === "error" ? "err" : "info";
    const fallback =
      status === "authorizing" ? "等待浏览器完成授权…" : status === "ready" ? "登录完成。" : status === "error" ? "登录失败。" : "";
    const url = login.url || "";
    return (
      <div className={`codex-login-status ${cls}`}>
        {status === "authorizing" ? <span className="spinner" /> : null}
        <span className="codex-login-text">{message || fallback}</span>
        {status === "authorizing" && url ? (
          /^https?:\/\//i.test(url) ? (
            <a href={url} target="_blank" rel="noopener noreferrer">
              打开授权页面
            </a>
          ) : (
            <span className="mono">{url}</span>
          )
        ) : null}
        {status === "authorizing" ? (
          <button type="button" className="small-btn" onClick={cancelLogin}>
            取消
          </button>
        ) : null}
      </div>
    );
  };

  const renderAccountCard = (acc: any) => {
    const id = String(acc?.id ?? "");
    const email = acc?.email ? String(acc.email) : "";
    const planType = acc?.planType ? String(acc.planType) : "";
    const deleteKey = `delete:${id}`;
    const switchKey = `switch:${id}`;
    return (
      <div className="ui-panel codex-active" key={id}>
        <div className="codex-active-head">
          <div className="codex-card-id">
            <div className="codex-name-row">
              <AccountName
                acc={acc}
                editing={editingId === id}
                editingValue={editingValue}
                onChangeEditing={setEditingValue}
                onStartRename={() => startRename(acc)}
                onFinishRename={finishRename}
              />
              {acc?.isActive ? <span className="badge accent">当前</span> : null}
              {planType ? <span className="badge muted codex-plan">{planType}</span> : null}
            </div>
            {email ? (
              <div className="codex-meta">
                <span className="codex-email">{email}</span>
              </div>
            ) : null}
          </div>
          <div className="codex-actions">
            {!acc?.isActive ? (
              <button
                type="button"
                className="small-btn"
                disabled={!!busy[switchKey]}
                onClick={() => switchAccount(id)}
              >
                切换
              </button>
            ) : null}
            <button
              type="button"
              className="small-btn danger"
              disabled={!!busy[deleteKey]}
              onClick={() => deleteAccount(id)}
            >
              <Icon name="trash" size={13} />
              删除
            </button>
          </div>
        </div>
        <div className="codex-active-usage">
          <CodexUsageView usage={acc?.usage} />
        </div>
      </div>
    );
  };

  const accountsList = accounts;
  const orderedAccounts = useMemo(() => {
    if (!accountsList) return [];
    return accountsList
      .filter(Boolean)
      .slice()
      .sort((a, b) => Number(!!b.isActive) - Number(!!a.isActive));
  }, [accountsList]);

  return (
    <>
      <PageHeader
        className="aa-page-header"
        title="Codex 账号"
        actions={
          <div className="controls codex-controls">
            <button className="primary" type="button" disabled={!!busy.add} onClick={startLogin}>
              添加账号
            </button>
            <button type="button" disabled={!!busy.import} onClick={importAccounts}>
              导入
            </button>
            <button type="button" disabled={!!busy.export} onClick={exportAccounts}>
              导出
            </button>
            <button
              className="ghost"
              type="button"
              disabled={usageLoading}
              onClick={() => refreshUsage()}
            >
              {usageLoading ? "刷新中…" : "刷新额度"}
            </button>
          </div>
        }
      />
      {renderLoginStatus()}
      {accountsList === null ? (
        error ? (
          <div className="banner err">
            <span>加载 Codex 账号失败：{error}</span>
            <button
              type="button"
              className="small-btn"
              onClick={() => {
                void loadAccounts();
                void refreshUsage();
              }}
            >
              <Icon name="refresh" size={12} />
              重试
            </button>
          </div>
        ) : (
          <div className="ui-panel">
            <div className="empty-state">
              <span className="spinner" />
              正在加载 Codex 账号…
            </div>
          </div>
        )
      ) : (
        <>
          {error ? (
            <div className="banner err">
              <span>加载 Codex 账号失败：{error}</span>
              <button
                type="button"
                className="small-btn"
                onClick={() => {
                  void loadAccounts();
                  void refreshUsage();
                }}
              >
                <Icon name="refresh" size={12} />
                重试
              </button>
            </div>
          ) : null}
          {!accountsList.length ? (
            <div className="ui-panel">
              <div className="empty-state">
                <h3>暂无 Codex 账号</h3>
                <p>点击“添加账号”通过浏览器登录 ChatGPT，或从导出的 JSON 文件导入账号。</p>
                <div className="row-actions">
                  <button type="button" className="primary" onClick={startLogin}>
                    <Icon name="plus" size={14} />
                    添加账号
                  </button>
                </div>
              </div>
            </div>
          ) : (
            <div className="codex-layout">
              {orderedAccounts.map((acc) => renderAccountCard(acc))}
            </div>
          )}
        </>
      )}
    </>
  );
}
