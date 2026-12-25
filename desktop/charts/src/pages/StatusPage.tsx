import { useCallback, useEffect, useRef, useState } from "react";
import { errorText, invokeCmd } from "@/api";
import { useApp } from "@/AppContext";
import { PageHeader } from "@/components/ui/page-header";
import { SectionHeader } from "@/components/ui/section-header";
import { Icon } from "@/lib/appFormat";

const CONNECTOR_STATE_LABELS: Record<string, [string, string]> = {
  running: ["运行中", "ok"],
  starting: ["启动中", "warn"],
  connecting: ["连接中", "warn"],
  backoff: ["等待重启", "warn"],
  stopped: ["已停止", "muted"],
  auth_failed: ["认证失败", "err"],
  error: ["异常", "err"],
  unknown: ["守护未运行", "muted"],
};

function connectorStateInfo(connector: any): [string, string] {
  if (!connector) return ["未知", "muted"];
  return CONNECTOR_STATE_LABELS[connector.state] || [connector.state || "未知", "muted"];
}

function friendlyRuntimeError(message: any): string {
  const text = String(message || "");
  if (/connector is offline|connector_offline/i.test(text)) {
    return "Connector 当前离线，无法执行该操作；请先确认 Connector 在线。";
  }
  return text;
}

function filteredLog(raw: any, filterValue: string) {
  const text = raw && raw.length ? String(raw) : "";
  if (!text) return { text: "", label: "暂无日志" };
  const filter = String(filterValue || "").trim().toLowerCase();
  if (!filter) return { text, label: "暂无日志" };
  const lines = text.split(/\r?\n/).filter((line) => line.toLowerCase().indexOf(filter) >= 0);
  return { text: lines.join("\n"), label: "暂无匹配日志" };
}

function RuntimeCard({
  runtime,
  open,
  onToggle,
  onSaved,
  toast,
}: {
  runtime: any;
  open: boolean;
  onToggle: (open: boolean) => void;
  onSaved: (updated: any) => void;
  toast: (message: string, kind?: "info" | "ok" | "err") => void;
}) {
  const bodyRef = useRef<HTMLDivElement>(null);
  const [saving, setSaving] = useState(false);
  const [message, setMessage] = useState<{ text: string; kind: string } | null>(null);

  const runtimeId = runtime.runtimeId || "";
  const connectorId = runtime.connectorId || "";
  const title = runtime.displayName || runtime.name || runtime.runtimeType || runtimeId;
  const statusText = runtime.status || "unknown";
  const reason = runtime.reason || (runtime.error && runtime.error.message) || "";
  const props = (runtime.schema && runtime.schema.properties) || {};
  const order =
    runtime.uiSchema && Array.isArray(runtime.uiSchema.order) && runtime.uiSchema.order.length
      ? runtime.uiSchema.order
      : Object.keys(props);
  const current =
    runtime.config && typeof runtime.config === "object" && !Array.isArray(runtime.config)
      ? runtime.config
      : {};
  const defaults =
    runtime.defaults && typeof runtime.defaults === "object" && !Array.isArray(runtime.defaults)
      ? runtime.defaults
      : {};

  let statusBadge = "muted";
  if (runtime.available) statusBadge = "ok";
  else if (statusText === "error") statusBadge = "err";
  else if (statusText === "running" || statusText === "starting") statusBadge = "warn";

  const save = async () => {
    const root = bodyRef.current;
    if (!root) return;
    const config: Record<string, any> = { ...current };
    try {
      root.querySelectorAll<HTMLInputElement | HTMLTextAreaElement | HTMLSelectElement>("[data-runtime-field]").forEach((input) => {
        const key = input.dataset.runtimeField || "";
        const type = input.dataset.fieldType;
        if (type === "boolean") {
          config[key] = !!(input as HTMLInputElement).checked;
        } else if (type === "enum") {
          const raw = input.value.trim();
          if (raw === "") delete config[key];
          else config[key] = raw;
        } else if (type === "integer") {
          const raw = input.value.trim();
          if (raw === "") delete config[key];
          else {
            const num = Number(raw);
            if (!Number.isFinite(num) || Math.trunc(num) !== num) {
              throw new Error(`${key} 必须是整数`);
            }
            config[key] = num;
          }
        } else if (type === "number") {
          const raw = input.value.trim();
          if (raw === "") delete config[key];
          else {
            const num = Number(raw);
            if (!Number.isFinite(num)) throw new Error(`${key} 必须是数字`);
            config[key] = num;
          }
        } else if (type === "object") {
          const raw = input.value.trim();
          if (raw === "") delete config[key];
          else {
            let parsed: any;
            try {
              parsed = JSON.parse(raw);
            } catch (err: any) {
              throw new Error(`${key} 不是有效的 JSON：${err.message}`);
            }
            if (parsed === null || typeof parsed !== "object" || Array.isArray(parsed)) {
              throw new Error(`${key} 必须是 JSON 对象`);
            }
            config[key] = parsed;
          }
        } else {
          const raw = input.value.trim();
          if (raw === "") {
            if (Object.prototype.hasOwnProperty.call(current, key)) config[key] = "";
          } else {
            config[key] = raw;
          }
        }
      });
    } catch (err: any) {
      setMessage({ text: String(err.message || err), kind: "err" });
      return;
    }
    setSaving(true);
    setMessage({ text: "正在保存并校验配置…", kind: "info" });
    try {
      const updated = await invokeCmd("save_runtime_config", {
        connectorId,
        runtimeId,
        config,
      });
      onSaved(updated);
      toast("运行时配置已保存", "ok");
      setMessage(null);
    } catch (err) {
      setMessage({ text: `保存失败：${friendlyRuntimeError(errorText(err))}`, kind: "err" });
    } finally {
      setSaving(false);
    }
  };

  const fieldNodes = (() => {
    if (!props || Object.keys(props).length === 0) {
      return <p className="muted small">该运行时没有可配置项。</p>;
    }
    return (
      <div className="runtime-fields">
        {order.map((key: string) => {
          const prop = props[key];
          if (!prop) return null;
          const hasValue = Object.prototype.hasOwnProperty.call(current, key);
          const hasDefault = Object.prototype.hasOwnProperty.call(defaults, key);
          const value = hasValue ? current[key] : hasDefault ? defaults[key] : undefined;
          const type = Array.isArray(prop.type) ? prop.type[0] || "string" : prop.type || "string";
          const label = prop.title || key;
          if (type === "boolean") {
            return (
              <div className="field" key={key}>
                <div className="field-title">
                  {label} <span className="type">{key}</span>
                </div>
                <label className="switch">
                  <input
                    type="checkbox"
                    data-runtime-field={key}
                    data-field-type="boolean"
                    defaultChecked={!!value}
                  />
                  <span>{prop.description || "启用"}</span>
                </label>
              </div>
            );
          }
          if (Array.isArray(prop.enum)) {
            const options = prop.enum.map((item: any) => String(item));
            const selected = value === undefined || value === null ? "" : String(value);
            return (
              <label className="field" key={key}>
                <span className="field-title">
                  {label} <span className="type">{`enum · ${key}`}</span>
                </span>
                <select
                  data-runtime-field={key}
                  data-field-type="enum"
                  defaultValue={selected}
                >
                  {options.includes(selected) ? null : <option value="">（未设置）</option>}
                  {options.map((option: string) => (
                    <option key={option} value={option}>
                      {option}
                    </option>
                  ))}
                </select>
              </label>
            );
          }
          if (type === "integer" || type === "number") {
            const text = value === undefined || value === null ? "" : String(value);
            return (
              <label className="field" key={key}>
                <span className="field-title">
                  {label} <span className="type">{`${type} · ${key}`}</span>
                </span>
                <input
                  type="number"
                  step={type === "integer" ? "1" : "any"}
                  data-runtime-field={key}
                  data-field-type={type}
                  defaultValue={text}
                />
              </label>
            );
          }
          if (type === "object") {
            let text = "{}";
            try {
              text = JSON.stringify(value === undefined ? {} : value, null, 2);
            } catch {
              text = "{}";
            }
            return (
              <label className="field wide" key={key}>
                <span className="field-title">
                  {label} <span className="type">{`object (JSON) · ${key}`}</span>
                </span>
                <textarea data-runtime-field={key} data-field-type="object" defaultValue={text} />
              </label>
            );
          }
          const text = value === undefined || value === null ? "" : String(value);
          return (
            <label className="field" key={key}>
              <span className="field-title">
                {label} <span className="type">{`${type} · ${key}`}</span>
              </span>
              <input
                type="text"
                data-runtime-field={key}
                data-field-type="string"
                defaultValue={text}
                maxLength={prop.maxLength || undefined}
                spellCheck={false}
                autoComplete="off"
              />
            </label>
          );
        })}
      </div>
    );
  })();

  return (
    <details
      className="runtime-card"
      data-runtime-id={runtimeId}
      data-connector-id={connectorId}
      open={open}
      onToggle={(event) => onToggle((event.target as HTMLDetailsElement).open)}
    >
      <summary>
        <span className="runtime-title">{title}</span>
        <span className="runtime-type">{runtime.runtimeType || ""}</span>
        <span className="spacer" />
        {runtime.present ? (
          <span className="badge accent">已发现</span>
        ) : (
          <span className="badge muted">未发现</span>
        )}
        <span className={`badge ${statusBadge}`}>{statusText}</span>
        <span className={`badge ${runtime.available ? "ok" : "muted"}`}>
          {runtime.available ? "可用" : "不可用"}
        </span>
      </summary>
      <div className="runtime-body" ref={bodyRef}>
        {reason ? <div className="runtime-reason">{reason}</div> : null}
        {fieldNodes}
        <div className="row-actions">
          <button
            className="small-btn primary"
            type="button"
            disabled={saving}
            onClick={save}
          >
            保存配置
          </button>
        </div>
        {message ? <p className={`runtime-msg message ${message.kind}`}>{message.text}</p> : null}
      </div>
    </details>
  );
}

const SESSION_RUNTIME_LABELS: Record<string, string> = {
  claude: "Claude",
  codex: "Codex",
  "antigravity-acp": "Antigravity",
  antigravity: "Antigravity",
  dsh: "DSH",
};

const SESSION_STATUS_LABELS: Record<string, [string, string]> = {
  running: ["运行中", "ok"],
  waiting_approval: ["等待审批", "warn"],
  starting: ["启动中", "warn"],
  idle: ["空闲", "muted"],
  error: ["异常", "err"],
  blocked: ["已阻塞", "err"],
  disconnected: ["已断开", "muted"],
};

function sessionRuntimeLabel(row: any): string {
  const key = String(row.runtime || "").toLowerCase();
  if (SESSION_RUNTIME_LABELS[key]) return SESSION_RUNTIME_LABELS[key];
  return row.runtimeName || row.runtime || "—";
}

function sessionStatusInfo(row: any): [string, string] {
  const status = String(row.status || "unknown");
  if (SESSION_STATUS_LABELS[status]) return SESSION_STATUS_LABELS[status];
  return [status, "muted"];
}

function contextUsageLabel(usage: any): { text: string; pct: number | null } {
  if (!usage || typeof usage !== "object") return { text: "—", pct: null };
  const tokens = Number(usage.contextTokens || 0);
  const window = usage.contextWindow == null ? null : Number(usage.contextWindow);
  if (!Number.isFinite(tokens) || tokens <= 0) return { text: "—", pct: null };
  if (window == null || !Number.isFinite(window) || window <= 0) {
    return { text: `${tokens}`, pct: null };
  }
  const pct = Math.max(0, Math.min(100, Math.round((tokens / window) * 100)));
  return { text: `${tokens} / ${window} · ${pct}%`, pct };
}

function contextUsageBadge(pct: number | null): string {
  if (pct == null) return "muted";
  if (pct > 85) return "err";
  if (pct >= 60) return "warn";
  return "ok";
}

function noticeTitle(notice: any): string {
  return String(notice.title || notice.kind || notice.noticeId || "通知");
}

export default function StatusPage({ active }: { active: boolean }) {
  const app = useApp();
  const { snapshot, refreshState, toast, sessionKey } = app;
  const [statusTab, setStatusTab] = useState<"overview" | "logs">("overview");
  const [deviceStatus, setDeviceStatus] = useState<any>(null);
  const deviceStatusAtRef = useRef(0);
  const [logs, setLogs] = useState<any>(null);
  const logsLoadingRef = useRef(false);
  const [logsPaused, setLogsPaused] = useState(false);
  const [logsPausedSnapshot, setLogsPausedSnapshot] = useState<any>(null);
  const [logFilter, setLogFilter] = useState("");
  const [runtimesRes, setRuntimesRes] = useState<any>(null);
  const [runtimesError, setRuntimesError] = useState<string | null>(null);
  const [runtimesLoading, setRuntimesLoading] = useState(false);
  const [openRuntimes, setOpenRuntimes] = useState<Set<string>>(new Set());
  const pollingRef = useRef(false);
  const [sessionStatus, setSessionStatus] = useState<any>(null);
  const [sessionStatusError, setSessionStatusError] = useState<string | null>(null);
  const [sessionStatusLoading, setSessionStatusLoading] = useState(false);
  const sessionStatusBusyRef = useRef(false);
  const [copiedSessionId, setCopiedSessionId] = useState<string | null>(null);

  const refreshDeviceStatus = useCallback(async () => {
    const snap = app.snapshot;
    if (!snap || !snap.account) {
      setDeviceStatus({ available: false, reason: "not_logged_in", message: "尚未登录" });
      deviceStatusAtRef.current = Date.now();
      return;
    }
    try {
      const next = await invokeCmd("get_device_status");
      setDeviceStatus(next);
    } catch (err) {
      setDeviceStatus({ available: false, reason: "error", message: errorText(err) });
    }
    deviceStatusAtRef.current = Date.now();
  }, [app.snapshot]);

  const refreshLogs = useCallback(async () => {
    if (logsLoadingRef.current) return;
    const snap = app.snapshot;
    if (!snap || !snap.account) {
      setLogs({ trace: "", stdout: "", desktop: "", status: snap ? snap.connector : null });
      return;
    }
    logsLoadingRef.current = true;
    try {
      const next = await invokeCmd("get_connector_logs");
      setLogs((prev: any) => {
        if (
          prev &&
          prev.stdout === next.stdout &&
          prev.trace === next.trace &&
          prev.desktop === next.desktop &&
          prev.logsDir === next.logsDir
        ) {
          return prev;
        }
        return next;
      });
    } catch (err) {
      setLogs({ trace: "", stdout: "", desktop: "", error: errorText(err) });
    } finally {
      logsLoadingRef.current = false;
    }
  }, [app.snapshot]);

  const loadRuntimes = useCallback(
    async (discover: boolean) => {
      if (runtimesLoading) return;
      setRuntimesLoading(true);
      setRuntimesError(null);
      if (discover) {
        try {
          const res = await invokeCmd("discover_runtimes");
          setRuntimesRes(res);
          toast("运行时列表已更新", "ok");
        } catch (err) {
          setRuntimesError(friendlyRuntimeError(errorText(err)));
        }
        setRuntimesLoading(false);
        return;
      }
      try {
        const res = await invokeCmd("list_runtimes");
        setRuntimesRes(res);
      } catch (err) {
        setRuntimesError(friendlyRuntimeError(errorText(err)));
      }
      setRuntimesLoading(false);
    },
    [runtimesLoading, toast]
  );

  const loadSessionStatus = useCallback(async (silent = false) => {
    if (sessionStatusBusyRef.current) return;
    const snap = app.snapshot;
    if (!snap || !snap.account) {
      setSessionStatus(null);
      setSessionStatusError(null);
      return;
    }
    sessionStatusBusyRef.current = true;
    if (!silent) setSessionStatusLoading(true);
    try {
      const next = await invokeCmd("get_session_runtime_status");
      setSessionStatus(next);
      setSessionStatusError(null);
    } catch (err) {
      setSessionStatusError(friendlyRuntimeError(errorText(err)));
    } finally {
      sessionStatusBusyRef.current = false;
      setSessionStatusLoading(false);
    }
  }, [app.snapshot]);

  const copySessionId = useCallback((sessionId: string) => {
    const clipboard = typeof navigator !== "undefined" ? navigator.clipboard : undefined;
    if (!clipboard || typeof clipboard.writeText !== "function") {
      toast("无法访问剪贴板", "err");
      return;
    }
    clipboard.writeText(sessionId).then(
      () => {
        setCopiedSessionId(sessionId);
        window.setTimeout(() => setCopiedSessionId((current) => (current === sessionId ? null : current)), 1500);
      },
      () => toast("复制失败", "err")
    );
  }, [toast]);

  useEffect(() => {
    if (!active) return undefined;
    void refreshDeviceStatus();
    void refreshLogs();
    void loadRuntimes(false);
    void loadSessionStatus(false);
    return undefined;
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [active, sessionKey]);

  // Session status polling: only while the page tab is active and visible.
  useEffect(() => {
    if (!active) return undefined;
    const timer = window.setInterval(() => {
      if (document.visibilityState !== "visible") return;
      void loadSessionStatus(true);
    }, 4000);
    return () => window.clearInterval(timer);
  }, [active, loadSessionStatus]);

  useEffect(() => {
    if (!active) return undefined;
    const timer = window.setInterval(async () => {
      if (document.visibilityState !== "visible" || pollingRef.current) return;
      pollingRef.current = true;
      try {
        await refreshState();
        void refreshLogs();
        if (Date.now() - deviceStatusAtRef.current > 8000) void refreshDeviceStatus();
      } catch {
        /* transient */
      } finally {
        pollingRef.current = false;
      }
    }, 2000);
    return () => window.clearInterval(timer);
  }, [active, refreshDeviceStatus, refreshLogs, refreshState]);

  const refreshAll = async () => {
    await refreshState();
    void refreshLogs();
    void refreshDeviceStatus();
    void loadRuntimes(false);
    void loadSessionStatus(false);
    toast("已刷新状态", "info");
  };

  const restartConnector = async () => {
    try {
      await invokeCmd("restart_connector");
      toast("已请求重启 Connector", "ok");
      await refreshState();
      void refreshLogs();
    } catch (err) {
      toast(errorText(err), "err");
    }
  };

  const connectorCard = () => {
    if (!snapshot) {
      return (
        <div className="card status-card">
          <div className="card-head">
            <h2 className="card-title font-display">Connector</h2>
          </div>
          <p className="muted small">加载中…</p>
        </div>
      );
    }
    const c = snapshot.connector || {};
    const info = connectorStateInfo(c);
    const account = snapshot.account;
    let statusLine = "";
    if (!account) statusLine = "尚未登录，Connector 未启动。";
    else if (!snapshot.binding || !snapshot.binding.connectorId)
      statusLine = "尚未绑定设备，Connector 未启动。";
    else if (!snapshot.daemonRunning)
      statusLine = "后台守护进程未运行；点击“重启 Connector”可重新拉起。";
    const daemonText = snapshot.daemonRunning
      ? `运行中${c.daemonPid ? `（PID ${c.daemonPid}）` : ""}`
      : "未运行";
    return (
      <div className="card status-card">
        <div className="card-head">
          <h2 className="card-title font-display">Connector</h2>
          <span className={`badge ${info[1]}`}>{info[0]}</span>
        </div>
        {statusLine ? <p className="status-hint">{statusLine}</p> : null}
        <div className="kv">
          <span className="k">后台守护</span>
          <span className="v">{daemonText}</span>
          <span className="k">Connector ID</span>
          <span className="v mono">
            {(snapshot.binding && snapshot.binding.connectorId) || c.connectorId || "—"}
          </span>
          <span className="k">进程 PID</span>
          <span className="v font-mono-num">{c.pid || "—"}</span>
          <span className="k">控制通道</span>
          <span className="v">{c.controlReady ? "已就绪" : "未就绪"}</span>
          <span className="k">最近退出码</span>
          <span className="v font-mono-num">
            {c.lastExitCode == null ? "—" : c.lastExitCode}
          </span>
          <span className="k">自动重启次数</span>
          <span className="v font-mono-num">{c.restartAttempt || 0}</span>
          <span className="k">最近错误</span>
          <span className="v">{c.lastError || "无"}</span>
          <span className="k">最近输出</span>
          <span className="v mono">{c.lastLine || "—"}</span>
        </div>
        <div className="row-actions">
          <button className="small-btn" type="button" onClick={restartConnector}>
            <Icon name="refresh" size={13} />
            重启 Connector
          </button>
        </div>
      </div>
    );
  };

  const deviceCard = () => {
    if (!snapshot) {
      return (
        <div className="card status-card">
          <div className="card-head">
            <h2 className="card-title font-display">设备与账号</h2>
          </div>
          <p className="muted small">加载中…</p>
        </div>
      );
    }
    const account = snapshot.account;
    const binding = snapshot.binding;
    const device = deviceStatus;
    let onlineBadge = <span className="badge muted">未知</span>;
    let deviceLine = "尚未获取设备状态";
    if (device) {
      if (device.available) {
        onlineBadge = device.online ? (
          <span className="badge ok">在线</span>
        ) : (
          <span className="badge warn">离线</span>
        );
        deviceLine = `${device.name || device.id}（${device.status || "unknown"}）`;
      } else {
        if (device.reason === "not_logged_in")
          onlineBadge = <span className="badge muted">未登录</span>;
        else if (device.reason === "expired")
          onlineBadge = <span className="badge err">登录失效</span>;
        else onlineBadge = <span className="badge warn">不可用</span>;
        deviceLine = device.message || "无法获取设备状态";
      }
    }
    return (
      <div className="card status-card">
        <div className="card-head">
          <h2 className="card-title font-display">设备与账号</h2>
          {onlineBadge}
        </div>
        <div className="kv">
          <span className="k">账号</span>
          <span className="v">
            {account ? account.displayName || account.userId : "未登录"}
            {account && account.expired ? <span className="badge warn">已过期</span> : null}
          </span>
          <span className="k">服务器</span>
          <span className="v mono">{snapshot.apiBaseUrl}</span>
          <span className="k">设备</span>
          <span className="v">{deviceLine}</span>
          <span className="k">设备名称</span>
          <span className="v">{(binding && binding.name) || "—"}</span>
          <span className="k">最近在线</span>
          <span className="v font-mono-num">{(device && device.lastSeenAt) || "—"}</span>
        </div>
        <div className="row-actions">
          <button
            className="small-btn"
            type="button"
            onClick={() => refreshDeviceStatus()}
          >
            <Icon name="refresh" size={13} />
            刷新设备状态
          </button>
        </div>
      </div>
    );
  };

  const logsSource = logsPaused && logsPausedSnapshot ? logsPausedSnapshot : logs;
  const logsMeta = (() => {
    if (!logsSource) return "";
    const c = logsSource.status || snapshot?.connector || {};
    const info = connectorStateInfo(c);
    const pieces = [`状态：${info[0]}`];
    if (c.pid) pieces.push(`PID ${c.pid}`);
    if (c.lastExitCode != null) pieces.push(`退出码 ${c.lastExitCode}`);
    if (logsSource.logsDir) pieces.push(`目录：${logsSource.logsDir}`);
    return pieces.join(" · ");
  })();
  const stdout = filteredLog(logsSource?.stdout, logFilter);
  const trace = filteredLog(logsSource?.trace, logFilter);

  const runtimesBody = () => {
    if (!snapshot || !snapshot.account) {
      return (
        <div className="ui-panel">
          <div className="empty-state">
            <p>登录并绑定设备后可查看运行时。</p>
          </div>
        </div>
      );
    }
    if (snapshot.account.expired) {
      return (
        <div className="ui-panel">
          <div className="empty-state">
            <p>登录已失效，请重新登录后查看运行时。</p>
          </div>
        </div>
      );
    }
    if (runtimesError) {
      return (
        <div className="banner err">
          <span>{runtimesError}</span>
          <button className="small-btn" type="button" onClick={() => loadRuntimes(false)}>
            <Icon name="refresh" size={12} />
            重试
          </button>
        </div>
      );
    }
    if (runtimesLoading && !runtimesRes) {
      return (
        <div className="ui-panel">
          <div className="empty-state">
            <span className="spinner" />
            正在加载运行时…
          </div>
        </div>
      );
    }
    const list =
      runtimesRes && Array.isArray(runtimesRes.runtimes) ? runtimesRes.runtimes : [];
    if (!list.length) {
      return (
        <div className="ui-panel">
          <div className="empty-state">
            <p>尚未发现运行时。点击“重新发现”让 Connector 探测本机运行时。</p>
          </div>
        </div>
      );
    }
    return (
      <>
        {list.map((r: any) => {
          const runtimeId = r.runtimeId || "";
          return (
            <RuntimeCard
              key={runtimeId || String(Math.random())}
              runtime={r}
              open={openRuntimes.has(runtimeId)}
              onToggle={(isOpen) =>
                setOpenRuntimes((prev) => {
                  const next = new Set(prev);
                  if (isOpen) next.add(runtimeId);
                  else next.delete(runtimeId);
                  return next;
                })
              }
              onSaved={(updated) => {
                if (!updated || typeof updated !== "object") return;
                setRuntimesRes((current: any) => {
                  if (!current || !Array.isArray(current.runtimes)) return current;
                  return {
                    ...current,
                    runtimes: current.runtimes.map((item: any) =>
                      item.runtimeId === runtimeId ? updated : item
                    ),
                  };
                });
              }}
              toast={toast}
            />
          );
        })}
      </>
    );
  };

  const sessionRows: any[] = sessionStatus && Array.isArray(sessionStatus.sessions) ? sessionStatus.sessions : [];
  const sessionStatusBody = () => {
    if (!snapshot || !snapshot.account) {
      return (
        <div className="ui-panel">
          <div className="empty-state">
            <p>登录并绑定设备后可查看各会话的实时状态。</p>
          </div>
        </div>
      );
    }
    if (snapshot.account.expired) {
      return (
        <div className="ui-panel">
          <div className="empty-state">
            <p>登录已失效，请重新登录后查看会话状态。</p>
          </div>
        </div>
      );
    }
    if (sessionStatusError && !sessionStatus) {
      return (
        <div className="banner err">
          <span>{sessionStatusError}</span>
          <button className="small-btn" type="button" onClick={() => loadSessionStatus(false)}>
            <Icon name="refresh" size={12} />
            重试
          </button>
        </div>
      );
    }
    if (sessionStatusLoading && !sessionStatus) {
      return (
        <div className="ui-panel">
          <div className="empty-state">
            <span className="spinner" />
            正在加载会话状态…
          </div>
        </div>
      );
    }
    if (!sessionRows.length) {
      const connectorOffline = snapshot.connector && snapshot.connector.state && snapshot.connector.state !== "running";
      return (
        <div className="ui-panel">
          <div className="empty-state">
            <p>
              {connectorOffline
                ? "Connector 当前离线，无法读取会话实时状态。"
                : "当前没有进行中的会话。"}
            </p>
          </div>
        </div>
      );
    }
    return (
      <div className="card table-wrap">
        <table className="data-table session-status-table">
          <thead>
            <tr>
              <th>会话</th>
              <th>运行时</th>
              <th>状态</th>
              <th>上下文用量</th>
              <th>待处理通知</th>
            </tr>
          </thead>
          <tbody>
            {sessionRows.map((row: any) => {
              const id = String(row.sessionId || "");
              const [statusText, statusBadge] = sessionStatusInfo(row);
              const usage = contextUsageLabel(row.usage);
              const notices: any[] = Array.isArray(row.notices) ? row.notices : [];
              return (
                <tr key={id}>
                  <td>
                    <button
                      type="button"
                      className="session-id-copy mono"
                      title={id}
                      onClick={() => copySessionId(id)}
                    >
                      {id.length > 14 ? `${id.slice(0, 8)}…${id.slice(-4)}` : id}
                      <span className="muted small">
                        {copiedSessionId === id ? " 已复制" : " 复制"}
                      </span>
                    </button>
                    {row.title ? <div className="muted small session-row-title">{row.title}</div> : null}
                  </td>
                  <td>
                    <span className="badge accent">{sessionRuntimeLabel(row)}</span>
                  </td>
                  <td>
                    <span className={`badge ${statusBadge}`}>{statusText}</span>
                  </td>
                  <td className="num">
                    <span className={`badge ${contextUsageBadge(usage.pct)}`}>{usage.text}</span>
                  </td>
                  <td>
                    {notices.length ? (
                      <>
                        <span className="badge warn">{notices.length} 条待处理</span>
                        <ul className="session-notice-list">
                          {notices.slice(0, 3).map((notice: any, index: number) => (
                            <li key={notice.noticeId || index} title={noticeTitle(notice)}>
                              {noticeTitle(notice)}
                            </li>
                          ))}
                          {notices.length > 3 ? <li className="muted">… 另有 {notices.length - 3} 条</li> : null}
                        </ul>
                      </>
                    ) : (
                      <span className="muted">—</span>
                    )}
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
      </div>
    );
  };

  return (
    <>
      <PageHeader
        className="aa-page-header"
        title="运行状态"
        actions={
          <div className="controls">
            <div className="segmented" role="tablist" aria-label="状态子视图">
              {(
                [
                  ["overview", "总览"],
                  ["logs", "日志"],
                ] as const
              ).map(([id, label]) => (
                <button
                  key={id}
                  type="button"
                  role="tab"
                  className={statusTab === id ? "active" : ""}
                  aria-selected={statusTab === id}
                  onClick={() => setStatusTab(id)}
                >
                  {label}
                </button>
              ))}
            </div>
            <button className="ghost" type="button" onClick={refreshAll}>
              <Icon name="refresh" size={13.5} />
              刷新
            </button>
          </div>
        }
      />

      {statusTab === "overview" ? (
        <>
          <div className="grid two">
            {connectorCard()}
            {deviceCard()}
          </div>
          <SectionHeader
            className="aa-section-header"
            title="运行时"
            description="可配置的本机 Agent 运行时"
            actions={
              <div className="controls">
                <button className="ghost small-btn" type="button" onClick={() => loadRuntimes(false)}>
                  刷新列表
                </button>
                <button className="small-btn" type="button" onClick={() => loadRuntimes(true)}>
                  重新发现
                </button>
              </div>
            }
          />
          <div>{runtimesBody()}</div>
          <SectionHeader
            className="aa-section-header"
            title="按会话的实时状态"
            description={
              sessionStatus && sessionStatus.fetchedAt
                ? `只读 · 每 4 秒刷新 · 最后更新 ${String(sessionStatus.fetchedAt).replace("T", " ").replace("Z", " UTC")}`
                : "只读 · 每 4 秒刷新"
            }
            actions={
              <div className="controls">
                <button
                  className="ghost small-btn"
                  type="button"
                  disabled={sessionStatusLoading}
                  onClick={() => loadSessionStatus(false)}
                >
                  <Icon name="refresh" size={12} />
                  {sessionStatusLoading ? "刷新中…" : "刷新"}
                </button>
              </div>
            }
          />
          <div>{sessionStatusBody()}</div>
        </>
      ) : null}

      {statusTab === "logs" ? (
        <div className="card logs-card">
          <div className="card-head">
            <h2 className="card-title font-display">Connector 日志</h2>
            <div className="log-toolbar">
              <input
                type="search"
                placeholder="过滤日志…"
                spellCheck={false}
                autoComplete="off"
                aria-label="过滤日志"
                value={logFilter}
                onChange={(event) => setLogFilter(event.target.value)}
              />
              <button
                className="small-btn"
                type="button"
                aria-pressed={logsPaused}
                onClick={() => {
                  setLogsPaused((paused) => {
                    const next = !paused;
                    if (next) setLogsPausedSnapshot(logs);
                    else setLogsPausedSnapshot(null);
                    return next;
                  });
                }}
              >
                {logsPaused ? "继续" : "暂停"}
              </button>
              <button className="ghost small-btn" type="button" onClick={() => refreshLogs()}>
                刷新
              </button>
            </div>
          </div>
          <div className="muted small logs-meta font-mono-num">{logsMeta}</div>
          <div className="logs-grid">
            <div className="log-column">
              <h3>stdout / stderr</h3>
              <pre className={`log-box${logsPaused ? " paused" : ""}`}>
                {stdout.text || stdout.label}
              </pre>
            </div>
            <div className="log-column">
              <h3>trace</h3>
              <pre className={`log-box${logsPaused ? " paused" : ""}`}>
                {trace.text || trace.label}
              </pre>
            </div>
          </div>
        </div>
      ) : null}


    </>
  );
}
