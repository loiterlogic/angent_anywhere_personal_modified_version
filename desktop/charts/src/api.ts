declare global {
  interface Window {
    __TAURI__?: any;
  }
}

export function invokeCmd<T = any>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  const tauri = window.__TAURI__;
  if (tauri?.core && typeof tauri.core.invoke === "function") {
    return tauri.core.invoke(cmd, args || {});
  }
  if (tauri && typeof tauri.invoke === "function") {
    return tauri.invoke(cmd, args || {});
  }
  return Promise.reject(new Error("Tauri IPC 不可用"));
}

export function errorText(error: unknown): string {
  if (error && typeof error === "object" && "message" in error) {
    const message = (error as { message?: unknown }).message;
    if (message != null) return String(message);
  }
  return String(error);
}
