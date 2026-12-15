import { execFile, spawn } from 'node:child_process'
import { mkdir } from 'node:fs/promises'
import { promisify } from 'node:util'

/** Host-side locale detection also works before a Client connects or in headless mode. */
export async function systemLanguages(): Promise<string[]> {
  const languages = [Intl.DateTimeFormat().resolvedOptions().locale]
  const locale = process.env['LC_ALL'] || process.env['LC_MESSAGES'] || process.env['LANG']
  if (locale) languages.push(locale)
  languages.push(...(process.env['LANGUAGE'] ?? '').split(':').filter(Boolean))
  if (process.platform === 'darwin') {
    try {
      // Node can inherit an English shell locale even when macOS prefers Chinese.
      const { stdout } = await promisify(execFile)('/usr/bin/defaults', ['read', '-g', 'AppleLanguages'], {
        encoding: 'utf8', timeout: 1500, windowsHide: true,
      })
      languages.push(...(stdout.match(/[a-z]{2,3}(?:[-_][a-z0-9]+)*/gi) ?? []))
    } catch { /* Use Intl and POSIX locales when system preferences are unavailable. */ }
  }
  return languages
}

export function canOpenFolders(): boolean {
  return process.platform === 'darwin' || process.platform === 'win32' || Boolean(process.env['DISPLAY'] || process.env['WAYLAND_DISPLAY'])
}

/** Called only for a Host-owned directory selected by the user, never a client-supplied path. */
export async function openFolder(path: string): Promise<void> {
  if (!canOpenFolders()) throw new Error('当前环境不支持打开本机目录。')
  await mkdir(path, { recursive: true, mode: 0o700 })
  const command = process.platform === 'darwin' ? 'open' : process.platform === 'win32' ? 'explorer.exe' : 'xdg-open'
  try {
    // explorer.exe hands the request to the running shell and exits with code 1 even on
    // success, so on Windows only a failure to launch it counts as a failure.
    if (process.platform === 'win32') await launchDetached(command, [path])
    else await promisify(execFile)(command, [path], { timeout: 5_000, windowsHide: true })
  } catch { throw new Error('无法打开目录，请检查本机文件管理器是否可用。') }
}

/** Starts a process without waiting for it: resolves once it launched, ignoring its exit code. */
export function launchDetached(command: string, args: string[]): Promise<void> {
  return new Promise((resolve, reject) => {
    const child = spawn(command, args, { detached: true, stdio: 'ignore', windowsHide: true })
    child.once('error', reject)
    child.once('spawn', () => { child.unref(); resolve() })
  })
}
