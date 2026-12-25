import { useCallback, useEffect, useState } from "react";
import { errorText, invokeCmd } from "@/api";
import { useApp, type ThemePreference } from "@/AppContext";
import { PageHeader } from "@/components/ui/page-header";
import { SettingsLayout } from "@/components/ui/settings-layout";
import { Icon, fmtTime } from "@/lib/appFormat";

type SettingsTab = "account" | "device" | "connector" | "app";

const SETTINGS_TABS: { id: SettingsTab; title: string; icon: string }[] = [
  { id: "account", title: "账号", icon: "key" },
  { id: "device", title: "设备", icon: "settings" },
  { id: "connector", title: "Connector", icon: "refresh" },
  { id: "app", title: "应用", icon: "bar" },
];

export default function SettingsPage({ active }: { active: boolean }) {
  const app = useApp();
  const { snapshot, refreshState, toast, themePreference, setThemePreference, resetSession } = app;
  const [settingsTab, setSettingsTab] = useState<SettingsTab>("account");
  const [messages, setMessages] = useState<Record<string, { text: string; kind: string } | undefined>>({});
  const [busy, setBusy] = useState<Record<string, boolean>>({});
  const [migrateInput, setMigrateInput] = useState("");
  const [syncInput, setSyncInput] = useState("30");
  const [proxyInput, setProxyInput] = useState("");

  const setMessage = (key: string, text: string, kind: string) => {
    setMessages((prev) => ({ ...prev, [key]: text ? { text, kind } : undefined }));
  };

  useEffect(() => {
    if (!snapshot) return;
    setSyncInput(String(snapshot.connectorSettings?.syncIntervalSeconds ?? 30));
    setProxyInput(String(snapshot.connectorSettings?.connectorProxy ?? ""));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [snapshot?.connectorSettings?.syncIntervalSeconds, snapshot?.connectorSettings?.connectorProxy]);

  useEffect(() => {
    if (active) setMessages({});
  }, [active]);

  const runStartLogin = useCallback(async () => {
    if (busy.login) return;
    setBusy((b) => ({ ...b, login: true }));
    setMessage("login", "正在检查服务器并打开浏览器…", "info");
    try {
      await invokeCmd("start_login");
      setMessage("login", "请在浏览器中完成授权，完成后会自动连接。", "info");
      await refreshState();
    } catch (err) {
      setMessage("login", errorText(err), "err");
      toast(errorText(err), "err");
    } finally {
      setBusy((b) => ({ ...b, login: false }));
    }
  }, [busy.login, refreshState, toast]);

  const cancelLogin = async () => {
    try {
      await invokeCmd("cancel_login");
    } catch (err) {
      toast(errorText(err), "err");
    }
    await refreshState();
  };

  const logout = async () => {
    if (busy.logout) return;
    setBusy((b) => ({ ...b, logout: true }));
    try {
      await invokeCmd("logout");
      resetSession();
      await refreshState();
      toast("已退出登录", "ok");
    } catch (err) {
      toast(errorText(err), "err");
    } finally {
      setBusy((b) => ({ ...b, logout: false }));
    }
  };

  const migrateServer = async () => {
    const value = migrateInput.trim();
    if (!value) {
      setMessage("migrate", "请输入新的服务器地址。", "err");
      return;
    }
    if (
      !window.confirm(
        `将服务器迁移到 ${value}？\n\n会退出登录，并清空本机的账号、设备绑定与 Connector 配置，完成后需要重新登录。`,
      )
    ) {
      return;
    }
    setBusy((b) => ({ ...b, migrate: true }));
    setMessage("migrate", "正在检查服务器并迁移…", "info");
    try {
      await invokeCmd("migrate_server", { apiBaseUrl: value });
      setMigrateInput("");
      resetSession();
      setMessage("migrate", "服务器已迁移，请重新登录。", "ok");
      await refreshState();
    } catch (err) {
      setMessage("migrate", errorText(err), "err");
      toast(errorText(err), "err");
    } finally {
      setBusy((b) => ({ ...b, migrate: false }));
    }
  };

  const recoverDevice = async (action: "check" | "reconnect" | "recreate") => {
    if (busy.recover) return;
    setBusy((b) => ({ ...b, recover: true }));
    const labels: Record<string, string> = {
      check: "正在检查设备状态…",
      reconnect: "正在恢复设备连接…",
      recreate: "正在重建并注册设备…",
    };
    setMessage("recover", labels[action], "info");
    try {
      const res = await invokeCmd("recover_device", { action });
      if (action === "check" && res?.result) {
        const status = res.result.status;
        const kind = status === "connected" ? "ok" : status === "unavailable" ? "warn" : "err";
        setMessage("recover", res.result.message || status, kind);
      } else {
        setMessage("recover", res?.message || "操作完成。", "ok");
        resetSession();
        await refreshState();
      }
    } catch (err) {
      setMessage("recover", errorText(err), "err");
    } finally {
      setBusy((b) => ({ ...b, recover: false }));
    }
  };

  const saveConnectorSettings = async () => {
    const syncRaw = syncInput.trim();
    const sync = Number(syncRaw);
    if (!syncRaw || !Number.isInteger(sync) || sync < 1 || sync > 3600) {
      setMessage("connectorSettings", "同步间隔必须是 1–3600 之间的整数。", "err");
      return;
    }
    const proxy = proxyInput.trim();
    setBusy((b) => ({ ...b, connectorSettings: true }));
    try {
      await invokeCmd("save_connector_settings", {
        connectorProxy: proxy,
        syncIntervalSeconds: sync,
      });
      setMessage("connectorSettings", "Connector 设置已保存。", "ok");
      await refreshState();
    } catch (err) {
      setMessage("connectorSettings", errorText(err), "err");
    } finally {
      setBusy((b) => ({ ...b, connectorSettings: false }));
    }
  };

  const toggleAutostart = async (enabled: boolean) => {
    try {
      await invokeCmd("set_autostart", { enabled });
      await refreshState();
      toast(enabled ? "已开启开机自启" : "已关闭开机自启", "ok");
    } catch (err) {
      toast(errorText(err), "err");
      await refreshState();
    }
  };

  const quitApp = async () => {
    try {
      await invokeCmd("quit_app");
    } catch (err) {
      toast(errorText(err), "err");
    }
  };

  const account = snapshot?.account;
  const login = snapshot?.login || { status: "idle", message: "" };
  const needLogin = !account || account.expired;
  const loginActive = ["authorizing", "pairing", "starting"].indexOf(login.status) >= 0;
  const statusTexts: Record<string, string> = {
    authorizing: "等待浏览器完成授权…",
    pairing: "正在绑定本机设备…",
    starting: "正在启动 Connector…",
    ready: login.message || "登录完成。",
    error: login.message || "登录失败。",
    idle: login.message || "",
  };
  let loginText = statusTexts[login.status] != null ? statusTexts[login.status] : login.message || "";
  if (login.status === "idle" && account && !account.expired) loginText = "";
  if (messages.login) loginText = messages.login.text;
  const loginKind =
    messages.login?.kind || (login.status === "error" ? "err" : login.status === "ready" ? "ok" : "info");

  const binding = snapshot?.binding;
  const c = snapshot?.connector || {};
  const infoVersion = snapshot?.version || "3.1.0";
  const root = snapshot?.root || "";

  const renderPanel = () => {
    if (settingsTab === "account") {
      return (
        <div className="card settings-card">
          <h2>账号</h2>
          <div className="account-box">
            {account ? (
              <>
                <div className="avatar">
                  {String(account.displayName || account.userId || "?").slice(0, 1).toUpperCase()}
                </div>
                <div>
                  <div className="account-name">
                    {account.displayName || account.userId}
                    {account.expired ? <span className="badge warn">登录已过期</span> : null}
                  </div>
                  <div className="account-meta">
                    {account.email || "未提供邮箱"} · {account.userId}
                  </div>
                  <div className="account-meta">服务器：{account.apiBaseUrl}</div>
                  <div className="account-meta">令牌有效期至：{fmtTime(account.expiresAt)}</div>
                </div>
              </>
            ) : (
              <p className="muted small">尚未登录账号。点击“浏览器登录”在新页面完成授权。</p>
            )}
          </div>
          <div className="row-actions">
            {needLogin ? (
              <button
                className="primary"
                type="button"
                disabled={!!busy.login}
                onClick={runStartLogin}
              >
                {account && account.expired ? "重新登录" : "浏览器登录"}
              </button>
            ) : null}
            {loginActive ? (
              <button className="ghost" type="button" onClick={cancelLogin}>
                取消登录
              </button>
            ) : null}
            {account ? (
              <button
                className="danger"
                type="button"
                disabled={!!busy.logout}
                onClick={logout}
              >
                退出登录
              </button>
            ) : null}
          </div>
          {loginText ? <p className={`message ${loginKind}`}>{loginText}</p> : null}
        </div>
      );
    }
    if (settingsTab === "device") {
      return (
        <>
        <div className="card settings-card" style={{ marginBottom: 16 }}>
          <h2>重新绑定设备</h2>
          <div className="kv">
            {binding ? (
              <>
                <span className="k">Connector ID</span>
                <span className="v mono">{binding.connectorId || "—"}</span>
                <span className="k">设备名称</span>
                <span className="v">{binding.name || "—"}</span>
                <span className="k">绑定状态</span>
                <span className="v">
                  {binding.bound ? "已绑定" : "待完成"}
                  {binding.replacesConnectorId
                    ? `（待替换 ${binding.replacesConnectorId}）`
                    : ""}
                </span>
                <span className="k">安装标识</span>
                <span className="v mono">{binding.installationId || "—"}</span>
              </>
            ) : (
              <>
                <span className="k">设备</span>
                <span className="v">尚未绑定设备，登录后会自动注册。</span>
              </>
            )}
          </div>
          <div className="row-actions">
            <button type="button" disabled={!!busy.recover} onClick={() => recoverDevice("check")}>
              检查设备
            </button>
            <button
              type="button"
              disabled={!!busy.recover}
              onClick={() => recoverDevice("reconnect")}
            >
              重新连接
            </button>
            <button
              type="button"
              disabled={!!busy.recover}
              onClick={() => recoverDevice("recreate")}
            >
              重建并注册设备
            </button>
          </div>
          {messages.recover ? (
            <p className={`message ${messages.recover.kind}`}>{messages.recover.text}</p>
          ) : null}
        </div>
        <div className="card settings-card">
          <h2>服务迁移</h2>
          <p className="muted small">
            仅换机、重装或迁移服务器时使用：写入新地址并清空当前账号、设备绑定与 Connector 配置，随后重新登录。
          </p>
          <div className="inline-form" style={{ marginTop: 14 }}>
            <input
              type="text"
              placeholder="https://new-server.example"
              spellCheck={false}
              autoComplete="off"
              aria-label="新服务器地址"
              value={migrateInput}
              onChange={(event) => setMigrateInput(event.target.value)}
              onKeyDown={(event) => {
                if (event.key === "Enter") void migrateServer();
              }}
            />
            <button type="button" disabled={!!busy.migrate} onClick={() => void migrateServer()}>
              迁移服务器
            </button>
          </div>
          {messages.migrate ? (
            <p className={`message ${messages.migrate.kind}`}>{messages.migrate.text}</p>
          ) : null}
        </div>
        </>
      );
    }
    if (settingsTab === "connector") {
      return (
        <div className="card settings-card">
          <h2>Connector 设置</h2>
          <label className="field">
            <span>同步间隔（秒，1–3600）</span>
            <input
              type="number"
              min={1}
              max={3600}
              step={1}
              value={syncInput}
              onChange={(event) => setSyncInput(event.target.value)}
            />
          </label>
          <label className="field">
            <span>代理地址（可选，如 http://127.0.0.1:7890；留空或 direct 表示直连）</span>
            <input
              type="text"
              placeholder="http://127.0.0.1:7890"
              spellCheck={false}
              autoComplete="off"
              value={proxyInput}
              onChange={(event) => setProxyInput(event.target.value)}
            />
          </label>
          <div className="row-actions">
            <button
              className="primary"
              type="button"
              disabled={!!busy.connectorSettings}
              onClick={saveConnectorSettings}
            >
              保存设置
            </button>
          </div>
          {messages.connectorSettings ? (
            <p className={`message ${messages.connectorSettings.kind}`}>
              {messages.connectorSettings.text}
            </p>
          ) : null}
        </div>
      );
    }
    return (
      <>
        <div className="card settings-card" style={{ marginBottom: 16 }}>
          <h2>开机自启</h2>
          <label className="switch">
            <input
              type="checkbox"
              checked={!!snapshot?.autostart}
              onChange={(event) => toggleAutostart(!!event.target.checked)}
            />
            <span>登录系统后静默启动到托盘并自动启动 Connector</span>
          </label>
        </div>

        <div className="card settings-card" style={{ marginBottom: 16 }}>
          <h2>外观</h2>
          <div className="theme-options" role="group" aria-label="外观模式">
            {(
              [
                ["system", "跟随系统"],
                ["light", "浅色"],
                ["dark", "深色"],
              ] as [ThemePreference, string][]
            ).map(([pref, title]) => (
              <button
                key={pref}
                className="theme-option"
                type="button"
                aria-pressed={themePreference === pref}
                onClick={() => setThemePreference(pref, true)}
              >
                <span className="theme-option-title">{title}</span>
              </button>
            ))}
          </div>
        </div>

        <div className="card settings-card">
          <h2>应用</h2>
          <div className="kv">
            <span className="k">版本</span>
            <span className="v">{infoVersion}</span>
            <span className="k">数据目录</span>
            <span className="v mono">{root}</span>
            <span className="k">Connector 二进制</span>
            <span className="v mono">
              {c.binaryPath || `${root}/connector-bin/${infoVersion}/aa-connector`}
            </span>
            <span className="k">Connector 配置</span>
            <span className="v mono">{c.configPath || "—"}</span>
            <span className="k">日志目录</span>
            <span className="v mono">{c.logsDir || (root ? `${root}/logs` : "—")}</span>
          </div>
          <div className="row-actions">
            <button className="danger" type="button" onClick={quitApp}>
              退出应用
            </button>
          </div>
        </div>
      </>
    );
  };

  return (
    <>
      <PageHeader className="aa-page-header" title="系统设置" />
      <SettingsLayout
        className="aa-settings-layout"
        nav={SETTINGS_TABS.map((tab) => ({
          title: tab.title,
          href: `#${tab.id}`,
          icon: <Icon name={tab.icon} size={15} />,
        }))}
        activeHref={`#${settingsTab}`}
        onNavigate={(href) => {
          const id = href.replace(/^#/, "") as SettingsTab;
          if (SETTINGS_TABS.some((tab) => tab.id === id)) setSettingsTab(id);
        }}
      >
        {renderPanel()}
      </SettingsLayout>
    </>
  );
}
