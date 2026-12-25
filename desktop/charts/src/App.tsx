import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { errorText, invokeCmd } from "@/api";
import {
  AppContext,
  type TabId,
  type ThemePreference,
  type ToastKind,
} from "@/AppContext";
import { Icon } from "@/lib/appFormat";
import CodexPage from "@/pages/CodexPage";
import GatewayPage from "@/pages/GatewayPage";
import PricingPage from "@/pages/PricingPage";
import SettingsPage from "@/pages/SettingsPage";
import StatusPage from "@/pages/StatusPage";
import UsagePage from "@/pages/UsagePage";

const THEME_STORAGE_KEY = "aa-desktop-theme";
const THEME_PREFERENCES: ThemePreference[] = ["system", "light", "dark"];
const PAGE_LABELS: Record<TabId, string> = {
  usage: "用量统计",
  codex: "Codex 账号",
  gateway: "模型网关",
  pricing: "模型定价",
  status: "运行状态",
  settings: "系统设置",
};

const NAV_GROUPS: { label: string; items: { id: TabId; label: string; icon: string }[] }[] = [
  {
    label: "分析",
    items: [
      { id: "usage", label: "用量统计", icon: "bar" },
      { id: "codex", label: "Codex 账号", icon: "key" },
      { id: "gateway", label: "模型网关", icon: "activity" },
    ],
  },
  {
    label: "配置",
    items: [
      { id: "pricing", label: "模型定价", icon: "dollar" },
      { id: "status", label: "运行状态", icon: "activity" },
      { id: "settings", label: "系统设置", icon: "settings" },
    ],
  },
];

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

function readThemePreference(): ThemePreference {
  try {
    const raw = localStorage.getItem(THEME_STORAGE_KEY);
    return THEME_PREFERENCES.indexOf(raw as ThemePreference) >= 0
      ? (raw as ThemePreference)
      : "system";
  } catch {
    return "system";
  }
}

const themeMedia =
  typeof window !== "undefined" && window.matchMedia
    ? window.matchMedia("(prefers-color-scheme: dark)")
    : null;

function resolveTheme(pref: ThemePreference): "light" | "dark" {
  if (pref === "light" || pref === "dark") return pref;
  return themeMedia && themeMedia.matches ? "dark" : "light";
}

export default function App() {
  const [tab, setTab] = useState<TabId>("usage");
  const [snapshot, setSnapshot] = useState<any>(null);
  const [sessionKey, setSessionKey] = useState(0);
  const [toastState, setToastState] = useState<{ message: string; kind: ToastKind } | null>(null);
  const toastTimerRef = useRef<number | null>(null);
  const [themePreference, setThemePreferenceState] = useState<ThemePreference>(readThemePreference);
  const [systemDarkTick, setSystemDarkTick] = useState(0);
  const [commandOpen, setCommandOpen] = useState(false);
  const [commandQuery, setCommandQuery] = useState("");
  const [commandIndex, setCommandIndex] = useState(0);
  const commandPrevFocusRef = useRef<HTMLElement | null>(null);
  const commandInputRef = useRef<HTMLInputElement>(null);
  const loginBusyRef = useRef(false);
  const snapshotRef = useRef<any>(null);
  snapshotRef.current = snapshot;

  const resolvedTheme = useMemo<"light" | "dark">(() => {
    void systemDarkTick;
    return resolveTheme(themePreference);
  }, [themePreference, systemDarkTick]);

  useEffect(() => {
    document.documentElement.setAttribute("data-theme", resolvedTheme);
  }, [resolvedTheme]);

  useEffect(() => {
    if (!themeMedia) return undefined;
    const onChange = () => {
      if (themePreference === "system") setSystemDarkTick((n) => n + 1);
    };
    if (typeof themeMedia.addEventListener === "function") {
      themeMedia.addEventListener("change", onChange);
      return () => themeMedia.removeEventListener("change", onChange);
    }
    if (typeof themeMedia.addListener === "function") {
      themeMedia.addListener(onChange);
      return () => themeMedia.removeListener(onChange);
    }
    return undefined;
  }, [themePreference]);

  const toast = useCallback((message: string, kind: ToastKind = "info") => {
    setToastState({ message, kind });
    if (toastTimerRef.current != null) window.clearTimeout(toastTimerRef.current);
    toastTimerRef.current = window.setTimeout(() => setToastState(null), 3200);
  }, []);

  const setThemePreference = useCallback(
    (pref: ThemePreference, notify = false) => {
      const next = THEME_PREFERENCES.indexOf(pref) >= 0 ? pref : "system";
      setThemePreferenceState(next);
      try {
        localStorage.setItem(THEME_STORAGE_KEY, next);
      } catch {
        /* ignore */
      }
      if (notify) {
        if (next === "system") toast("外观已设为跟随系统", "info");
        else if (next === "dark") toast("已切换至深色模式", "info");
        else toast("已切换至浅色模式", "info");
      }
    },
    [toast]
  );

  const refreshState = useCallback(async () => {
    const snap = await invokeCmd("get_app_state");
    const prev = snapshotRef.current;
    const prevStatus = prev && prev.login ? prev.login.status : null;
    const nextStatus = snap && snap.login ? snap.login.status : "idle";
    snapshotRef.current = snap;
    setSnapshot(snap);
    if (prev && prevStatus && prevStatus !== "ready" && nextStatus === "ready") {
      toast(snap.login.message || "登录完成", "ok");
      setSessionKey((n) => n + 1);
    }
    return snap;
  }, [toast]);

  const resetSession = useCallback(() => {
    setSessionKey((n) => n + 1);
  }, []);

  const switchTab = useCallback((next: TabId) => {
    setTab(next);
  }, []);

  const startLoginGlobal = useCallback(async () => {
    if (loginBusyRef.current) return;
    loginBusyRef.current = true;
    try {
      await invokeCmd("start_login");
      await refreshState();
    } catch (err) {
      toast(errorText(err), "err");
    } finally {
      loginBusyRef.current = false;
    }
  }, [refreshState, toast]);

  useEffect(() => {
    const onClick = (event: MouseEvent) => {
      const target = event.target as Element | null;
      if (!target || typeof target.closest !== "function") return;
      if (target.closest('[data-action="login"]')) {
        void startLoginGlobal();
      }
    };
    document.addEventListener("click", onClick);
    return () => document.removeEventListener("click", onClick);
  }, [startLoginGlobal]);

  useEffect(() => {
    let cancelled = false;
    (async () => {
      try {
        await refreshState();
      } catch {
        if (!cancelled) {
          /* pages render their own error states */
        }
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [refreshState]);

  useEffect(() => {
    const timer = window.setInterval(() => {
      if (document.visibilityState !== "visible") return;
      if (tab === "settings") {
        void refreshState().catch(() => {});
      }
    }, 2000);
    return () => window.clearInterval(timer);
  }, [refreshState, tab]);

  const commandItems = useMemo(() => {
    const keys: TabId[] = ["usage", "codex", "gateway", "pricing", "status", "settings"];
    const icons = ["bar", "key", "activity", "dollar", "activity", "settings"];
    const pages = keys.map((id, index) => ({
      id: `page-${id}`,
      label: PAGE_LABELS[id],
      hint: `跳转 · ${index + 1}`,
      icon: icons[index],
      run: () => switchTab(id),
    }));
    return pages.concat([
      {
        id: "theme-toggle",
        label: resolvedTheme === "dark" ? "切换为浅色模式" : "切换为深色模式",
        hint: "外观",
        icon: resolvedTheme === "dark" ? "sun" : "moon",
        run: () => {
          setThemePreference(resolvedTheme === "dark" ? "light" : "dark", true);
        },
      },
    ]);
  }, [resolvedTheme, setThemePreference, switchTab]);

  const filteredCommands = useMemo(() => {
    const query = String(commandQuery || "").trim().toLowerCase();
    if (!query) return commandItems;
    return commandItems.filter((item) => `${item.label} ${item.hint}`.toLowerCase().indexOf(query) >= 0);
  }, [commandItems, commandQuery]);

  const closeCommandPalette = useCallback(() => {
    setCommandOpen(false);
    const prev = commandPrevFocusRef.current;
    commandPrevFocusRef.current = null;
    if (prev && typeof prev.focus === "function") {
      try {
        prev.focus();
      } catch {
        /* ignore */
      }
    }
  }, []);

  const openCommandPalette = useCallback(() => {
    if (commandOpen) return;
    setCommandOpen(true);
    setCommandQuery("");
    setCommandIndex(0);
    commandPrevFocusRef.current = document.activeElement as HTMLElement | null;
  }, [commandOpen]);

  useEffect(() => {
    if (!commandOpen) return;
    const input = commandInputRef.current;
    if (input) {
      input.value = "";
      input.focus();
    }
  }, [commandOpen]);

  const runCommandById = useCallback(
    (id: string) => {
      const item = commandItems.find((entry) => entry.id === id);
      if (!item) return;
      closeCommandPalette();
      item.run();
    },
    [closeCommandPalette, commandItems]
  );

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      const mod = event.ctrlKey || event.metaKey;
      if (mod && event.key && event.key.toLowerCase() === "k") {
        event.preventDefault();
        if (commandOpen) closeCommandPalette();
        else openCommandPalette();
        return;
      }
      if (commandOpen) {
        if (event.key === "Escape") {
          event.preventDefault();
          closeCommandPalette();
        } else if (event.key === "ArrowDown") {
          event.preventDefault();
          setCommandIndex((index) => {
            const count = filteredCommands.length;
            return count ? (index + 1) % count : 0;
          });
        } else if (event.key === "ArrowUp") {
          event.preventDefault();
          setCommandIndex((index) => {
            const count = filteredCommands.length;
            return count ? (index - 1 + count) % count : 0;
          });
        } else if (event.key === "Enter") {
          if (filteredCommands.length) {
            event.preventDefault();
            const item = filteredCommands[Math.max(0, Math.min(filteredCommands.length - 1, commandIndex))];
            if (item) runCommandById(item.id);
          }
        }
        return;
      }
      const active = document.activeElement;
      const tag = active && active.tagName ? String(active.tagName).toUpperCase() : "";
      if (["INPUT", "TEXTAREA", "SELECT"].indexOf(tag) >= 0 || (active && (active as HTMLElement).isContentEditable)) {
        return;
      }
      if (event.ctrlKey || event.metaKey || event.altKey) return;
      const shortcuts: Record<string, TabId> = {
        "1": "usage",
        "2": "codex",
        "3": "pricing",
        "4": "status",
        "5": "settings",
      };
      if (shortcuts[event.key]) {
        event.preventDefault();
        switchTab(shortcuts[event.key]);
      }
    };
    document.addEventListener("keydown", onKeyDown);
    return () => document.removeEventListener("keydown", onKeyDown);
  }, [
    closeCommandPalette,
    commandIndex,
    commandOpen,
    filteredCommands,
    openCommandPalette,
    runCommandById,
    switchTab,
  ]);

  const contextValue = useMemo(
    () => ({
      snapshot,
      refreshState,
      switchTab,
      toast,
      sessionKey,
      resetSession,
      themePreference,
      resolvedTheme,
      setThemePreference,
    }),
    [
      snapshot,
      refreshState,
      switchTab,
      toast,
      sessionKey,
      resetSession,
      themePreference,
      resolvedTheme,
      setThemePreference,
    ]
  );

  const account = snapshot?.account;
  const displayName = account ? account.displayName || account.userId : "未登录";
  const connector = snapshot?.connector || {};
  const connectorInfo = CONNECTOR_STATE_LABELS[connector.state] || [connector.state || "未知", "muted"];
  const connectorOnline = connector.state === "running";

  return (
    <AppContext.Provider value={contextValue}>
      <div className="app">
        <aside className="sidebar">
          <div className="brand">
            <span className="brand-mark" aria-hidden="true">
              <img src="charts/logo-mark.png" alt="" width={28} height={28} draggable={false} />
            </span>
            <div className="brand-text">
              <div className="brand-name font-display">Agentary</div>
            </div>
          </div>

          <nav className="nav" aria-label="主导航">
            {NAV_GROUPS.map((group) => (
              <div className="nav-group" key={group.label}>
                <div className="nav-group-label">{group.label}</div>
                {group.items.map((item) => {
                  const isActive = tab === item.id;
                  return (
                    <button
                      key={item.id}
                      className={`nav-btn${isActive ? " active" : ""}`}
                      type="button"
                      aria-current={isActive ? "page" : undefined}
                      onClick={() => switchTab(item.id)}
                    >
                      <span className="nav-main">
                        <Icon name={item.icon} size={16} />
                        <span>{item.label}</span>
                      </span>
                    </button>
                  );
                })}
              </div>
            ))}
          </nav>

          <div className="sidebar-spacer" />

          <button
            className="identity"
            type="button"
            aria-label="查看连接状态与账号"
            onClick={() => switchTab(account ? "status" : "settings")}
          >
            <span className="identity-avatar">
              {account ? String(displayName || "?").slice(0, 1).toUpperCase() : "未"}
            </span>
            <span className="identity-info">
              <span className="side-account">{displayName}</span>
              <span className="identity-status">
                <span className={`connector-dot ${connectorOnline ? "online" : "offline"}`} title={connectorInfo[0]}>
                  {connectorOnline ? "在线" : "已停止"}
                </span>
              </span>
            </span>
          </button>
        </aside>

        <main className="content">
          <section className={`tab${tab === "usage" ? " active" : ""}`}>
            <div className="page-inner page-enter">
              <UsagePage active={tab === "usage"} />
            </div>
          </section>
          <section className={`tab${tab === "gateway" ? " active" : ""}`}>
            <div className="page-inner page-enter">
              <GatewayPage active={tab === "gateway"} />
            </div>
          </section>
          <section className={`tab${tab === "codex" ? " active" : ""}`}>
            <div className="page-inner page-enter">
              <CodexPage active={tab === "codex"} />
            </div>
          </section>
          <section className={`tab${tab === "pricing" ? " active" : ""}`}>
            <div className="page-inner page-enter">
              <PricingPage active={tab === "pricing"} />
            </div>
          </section>
          <section className={`tab${tab === "status" ? " active" : ""}`}>
            <div className="page-inner page-enter">
              <StatusPage active={tab === "status"} />
            </div>
          </section>
          <section className={`tab${tab === "settings" ? " active" : ""}`}>
            <div className="page-inner page-enter">
              <SettingsPage active={tab === "settings"} />
            </div>
          </section>
        </main>
      </div>

      {commandOpen ? (
        <div
          className="command-overlay"
          onClick={(event) => {
            if (event.target === event.currentTarget) closeCommandPalette();
          }}
        >
          <div className="command-panel" role="dialog" aria-modal="true" aria-label="快捷命令">
            <div className="command-search">
              <Icon name="search" size={15} />
              <input
                ref={commandInputRef}
                type="text"
                placeholder="跳转到页面、切换主题…"
                spellCheck={false}
                autoComplete="off"
                aria-label="搜索快捷命令"
                onChange={(event) => {
                  setCommandQuery(event.target.value);
                  setCommandIndex(0);
                }}
              />
              <kbd>Esc</kbd>
            </div>
            <div className="command-list" role="listbox" aria-label="快捷命令">
              {filteredCommands.map((item, index) => (
                <button
                  key={item.id}
                  type="button"
                  className={`command-item${index === commandIndex ? " active" : ""}`}
                  role="option"
                  aria-selected={index === commandIndex}
                  onMouseEnter={() => setCommandIndex(index)}
                  onClick={() => runCommandById(item.id)}
                >
                  <span className="command-main">
                    <Icon name={item.icon} size={15} />
                    <span>{item.label}</span>
                  </span>
                  <span className="command-key">{item.hint}</span>
                </button>
              ))}
            </div>
            {!filteredCommands.length ? <div className="command-empty">没有匹配的命令</div> : null}
          </div>
        </div>
      ) : null}

      {toastState ? (
        <div className={`toast ${toastState.kind}`} role="status" aria-live="polite">
          <span className="toast-bar" aria-hidden="true" />
          <span>{toastState.message}</span>
        </div>
      ) : null}
    </AppContext.Provider>
  );
}
