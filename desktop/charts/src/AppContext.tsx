import { createContext, useContext } from "react";

export type TabId = "usage" | "codex" | "gateway" | "pricing" | "status" | "settings";
export type ThemePreference = "system" | "light" | "dark";
export type ToastKind = "info" | "ok" | "err";

export interface AppContextValue {
  snapshot: any;
  refreshState: () => Promise<any>;
  switchTab: (tab: TabId) => void;
  toast: (message: string, kind?: ToastKind) => void;
  sessionKey: number;
  resetSession: () => void;
  themePreference: ThemePreference;
  resolvedTheme: "light" | "dark";
  setThemePreference: (pref: ThemePreference, notify?: boolean) => void;
}

export const AppContext = createContext<AppContextValue | null>(null);

export function useApp(): AppContextValue {
  const value = useContext(AppContext);
  if (!value) throw new Error("AppContext missing");
  return value;
}
