/** View preferences that survive reopening the settings panel. */

/** Read a stored preference, falling back when storage is unavailable or the value is unknown. */
export function readPref<T extends string>(key: string, allowed: readonly T[], fallback: T): T {
  try {
    const value = window.localStorage.getItem(key)
    return allowed.includes(value as T) ? value as T : fallback
  } catch { return fallback }
}

export function writePref(key: string, value: string): void {
  try { window.localStorage.setItem(key, value) } catch { /* Private mode or a sandboxed frame. */ }
}
