import { loadTestLocale, localeEntry } from './test-locale.ts'
import { LOCALE_NS, type Translate } from '../src/client/locales.ts'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { createRequire, registerHooks } from 'node:module'
import { fileURLToPath } from 'node:url'
import { runInNewContext } from 'node:vm'
import { JSDOM } from 'jsdom'
import { transform } from 'lightningcss'
import { act, createElement, type ComponentType, type ReactElement } from 'react'
import { Context } from '@deepseek-ai/cordis'
import type { DesktopDetection, OnboardingHostApi, OnboardingSnapshot } from '../src/contracts/index.ts'
import { DEFAULT_CONNECTOR_SETTINGS } from '../src/contracts/connector.ts'
import type { MobileLoginSnapshot } from '../src/contracts/mobile.ts'
import { USAGE_REPORT, USAGE_SETTINGS } from './usage-fixture.ts'
import type { UsageDisplay, UsagePrice, UsageSettings } from '../src/contracts/usage.ts'

/** Exercise the published factory and real primitives without a browser or DSH process. */
export async function checkClient(source: string, packageId: string): Promise<void> {
  const dom = new JSDOM('<!doctype html><html><head></head><body><main id="root"></main></body></html>', { url: 'http://localhost' })
  const { document } = dom.window
  const globals = { window: dom.window, document, navigator: dom.window.navigator,
    Element: dom.window.Element, Node: dom.window.Node, HTMLElement: dom.window.HTMLElement,
    HTMLButtonElement: dom.window.HTMLButtonElement, HTMLIFrameElement: dom.window.HTMLIFrameElement,
    MutationObserver: dom.window.MutationObserver, IS_REACT_ACT_ENVIRONMENT: true }
  const previous = Object.fromEntries(Object.keys(globals).map(key => [key, Object.getOwnPropertyDescriptor(globalThis, key)]))
  for (const [key, value] of Object.entries(globals)) Object.defineProperty(globalThis, key, { configurable: true, value })

  // npm primitives contain CSS imports. Supply their real CSS Modules maps for
  // Node; the browser receives the official module from DSH's platform registry.
  const hooks = registerHooks({
    load(url, context, nextLoad) {
      if (!url.endsWith('.css')) return nextLoad(url, context)
      const filename = fileURLToPath(url)
      const result = transform({ filename, code: readFileSync(filename), cssModules: filename.endsWith('.module.css') })
      const classes = Object.fromEntries(Object.entries(result.exports ?? {}).map(([key, value]) => [key, value.name]))
      return { format: 'module', source: `export default ${JSON.stringify(classes)};`, shortCircuit: true }
    },
  })
  const ctx = new Context()
  let unmount: (() => void) | undefined
  try {
    const { createRoot } = await import('react-dom/client')
    const require = createRequire(import.meta.url)
    type Client = { apply: (ctx: unknown) => void; inject: string[] }
    const registrations: { id: string; factory: (require: NodeRequire) => Client }[] = []
    const openedUrls: { url: string; target: string; features: string }[] = []
    runInNewContext(source, {
      window: {
        __ModuleLoader__: { load: (registration: typeof registrations[number]) => registrations.push(registration) },
        open: (url: string, target: string, features: string) => {
          openedUrls.push({ url, target, features })
          // Electron opens external HTTP(S) URLs and returns no renderer window.
          return null
        },
      },
      document, setTimeout, clearTimeout, setInterval, clearInterval, crypto, Error, URL,
      HTMLElement: dom.window.HTMLElement, MutationObserver: dom.window.MutationObserver,
    }, { timeout: 1_000 })
    assert.equal(registrations.length, 1)
    const registration = registrations[0]!
    assert.equal(registration.id, packageId)
    const client = registration.factory(require)
    assert.deepEqual(Array.from(client.inject), ['slots', 'connection', 'locale'])

    const ownedStyles = () => Array.from(document.querySelectorAll('style')).filter(style => style.dataset.plugin === packageId)
    const styleCount = ownedStyles().length
    assert.ok(styleCount > 0, 'Client factory must install its scoped stylesheets')
    assert.ok(ownedStyles().some(style => style.textContent?.includes('--dsw-alias-label-primary')))
    const font = readFileSync(new URL('../src/client/assets/caveat-latin.woff2', import.meta.url))
    assert.ok(ownedStyles().some(style => style.textContent?.includes(`data:font/woff2;base64,${font.toString('base64')}`)),
      'The wordmark font must be embedded in the published factory without a static asset server')
    registration.factory(require)
    assert.equal(ownedStyles().length, styleCount, 'Re-evaluating the factory must not duplicate styles')
    // DSH 0.2.3 keeps these tags when it replaces the factory (HMR or a plugin update); the new factory rewrites them.
    const kept = ownedStyles()
    const texts = kept.map(style => style.textContent)
    for (const style of kept) style.textContent = '/* stale */'
    registration.factory(require)
    assert.ok(ownedStyles().length === kept.length && ownedStyles().every((style, index) => style === kept[index]),
      'A replaced factory must reuse its existing style tags')
    assert.deepEqual(ownedStyles().map(style => style.textContent), texts, 'A replaced factory must rewrite stale stylesheet text in place')
    const foreignStyle = document.createElement('style')
    foreignStyle.dataset.plugin = 'another-plugin'
    document.head.appendChild(foreignStyle)
    for (const style of ownedStyles()) style.remove()
    registration.factory(require)
    assert.equal(ownedStyles().length, styleCount, 'Factory must restore its stylesheets after DSH HMR cleanup')
    assert.ok(foreignStyle.isConnected)

    let snapshot: OnboardingSnapshot = {
      desktop: { status: 'absent', message: '未找到 Desktop 安装记录。' },
      settings: { apiBaseUrl: 'http://127.0.0.1:8000' },
      webAppUrl: 'http://127.0.0.1:5174/#/',
      stage: 'idle', message: '登录后连接这台电脑。', account: null,
      connectorId: null, connectorRunning: false, flowId: null,
      deviceRecovery: null,
      connector: { settings: { ...DEFAULT_CONNECTOR_SETTINGS }, resolvedUvPath: null,
        binaryPath: '/example/bin/aa-connector', binaryVersion: '2.6.0',
        dataPath: '/example/connector', logsPath: '/example/logs', canOpenFolders: true, deviceName: '本机', lastError: null },
    }
    let mobile: MobileLoginSnapshot = { id: 'qr-test', status: 'pending_scan', qrImage: 'data:image/png;base64,cXI=',
      expiresAt: new Date(Date.now() + 120_000).toISOString(), deviceName: null }
    const calls: { endpoint: string; payload: unknown }[] = []
    let failNextBegin = false
    let failInspect = false
    let inspectGate: Promise<void> | null = null
    let failLogout = false
    let failRecovery = false
    let failLogs = false
    let failOpenDesktop = false
    const reconfigurationUrl = 'http://127.0.0.1:5174/#/onboarding?source=dsh-plugin&connectorId=conn_reconfigured&flowId=4c7b8c71-134e-4495-a3ee-b704962414f9'
    // Every slot this plugin contributes to; anything else means a stray registration.
    const SLOTS = ['sidebar.footer.action', 'plugins.bundle.config', 'plugins.detail.actions', 'settings.section',
      'conversation.composer.dock', 'conversation.chat.turnTail']
    type EntryProps = { host: OnboardingHostApi; wide: boolean }
    let usageReport = USAGE_REPORT
    let usageSettings: UsageSettings = USAGE_SETTINGS as unknown as UsageSettings
    const usageSession = {
      display: USAGE_SETTINGS.display,
      totals: USAGE_REPORT.totals,
      cacheHitRate: USAGE_REPORT.cacheHitRate,
      turns: [{ ...USAGE_REPORT.totals, turnId: '1' }],
    }
    let priceVersions = 0
    let entry: { Component: ComponentType<EntryProps>; props: { host: OnboardingHostApi } } | undefined
    let entryCount = 0
    const pluginEntries = new Map<string, (owner: Record<string, unknown>) => ReactElement>()
    const ambientEntries = new Map<string, string>()
    const ambientComponents = new Map<string, (owner: Record<string, unknown>) => ReactElement>()
    ctx.provide('connection', { rpc: { call: async (channel: string, endpoint: string, payload: unknown) => {
        assert.equal(channel, '/api')
        calls.push({ endpoint, payload })
        if (endpoint.endsWith('/readStartupDiagnostics')) return { ok: true, value: [] }
        // Usage fixtures are the real wire shapes captured from the Server, so
        // the panel's formatting assertions run against what it actually gets.
        if (endpoint.endsWith('/usageReport')) return { ok: true, value: usageReport }
        if (endpoint.endsWith('/usageSettings')) return { ok: true, value: usageSettings }
        if (endpoint.endsWith('/usageSession')) return { ok: true, value: usageSession }
        if (endpoint.endsWith('/usageSaveDisplay')) {
          const { display } = (payload as { args: { display: UsageDisplay } }).args
          usageSettings = { ...usageSettings, display }
          return { ok: true, value: display }
        }
        if (endpoint.endsWith('/usageSavePrice')) {
          // Saving adds a version, so a reload shows the stored price rather than the draft.
          const { price } = (payload as { args: { price: UsagePrice } }).args
          const version = { id: `price-${String(++priceVersions)}`, effectiveAt: new Date().toISOString(), rates: price.rates, peak: price.peak }
          usageSettings = { ...usageSettings, prices: usageSettings.prices.map(entry =>
            entry.model === price.model ? { ...entry, versions: [version, ...entry.versions] } : entry) }
          return { ok: true, value: version }
        }
        if (endpoint.endsWith('/readBridgeLogs')) return failLogs ? { ok: false, error: { message: 'read failed' } } : {
          ok: true, value: { updatedAt: new Date().toISOString(), entries: [{ id: 'fixture-read-failure', outcome: 'failed', time: new Date().toISOString(),
            level: 'error', event: 'session.visibility_read.failed', details: '{"sessionId":"native-test","errorCode":"PERSISTENCE_ERROR"}' }] },
        }
        if (endpoint.endsWith('/readRuntimeLogs')) return failLogs ? { ok: false, error: { message: 'read failed' } } : {
          ok: true, value: {
            available: true,
            updatedAt: new Date().toISOString(),
            firstSeq: 1,
            lastSeq: 1,
            total: 1,
            hasMoreBefore: false,
            hasMoreAfter: false,
            logsPath: '/example/logs',
            items: [{
              seq: 1,
              time: new Date().toISOString(),
              source: 'bridge',
              level: 'error',
              name: 'dsh-bridge',
              message: 'session.visibility_read.failed',
              details: '{\n  "sessionId": "native-test",\n  "errorCode": "PERSISTENCE_ERROR"\n}',
              exception: null,
              method: 'session.visibility_read',
              outcome: 'failure',
            }],
          },
        }
        if (endpoint.endsWith('/inspect')) {
          const inspected = snapshot
          if (inspectGate) await inspectGate
          return failInspect ? { ok: false, error: { message: '读取状态失败。' } } : { ok: true, value: inspected }
        }
        if (endpoint.endsWith('/openDesktop')) {
          if (failOpenDesktop) return { ok: false, error: { message: '无法打开 Agents Anywhere 桌面端：spawn failed' } }
          return { ok: true, value: { flowId: 'abcdefghijklmnopqrstuvwx',
            url: 'agents-anywhere-desktop://onboarding?source=dsh-plugin&flowId=abcdefghijklmnopqrstuvwx' } }
        }
        if (endpoint.endsWith('/begin')) {
          if (failNextBegin) { failNextBegin = false; return { ok: false, error: { message: '无法连接服务器，请检查地址和网络后重试。' } } }
          snapshot = { ...snapshot, stage: 'authorizing' }
          return { ok: true, value: { url: 'https://example.com/onboarding' } }
        }
        if (endpoint.endsWith('/cancel')) snapshot = { ...snapshot, stage: 'idle' }
        if (endpoint.endsWith('/createMobileLogin')) return { ok: true, value: mobile }
        if (endpoint.endsWith('/inspectMobileLogin')) return { ok: true, value: mobile }
        if (endpoint.endsWith('/confirmMobileLogin')) {
          const args = (payload as { args: { approved: boolean } }).args
          mobile = { ...mobile, status: args.approved ? 'approved' : 'rejected', qrImage: null }
          return { ok: true, value: mobile }
        }
        if (endpoint.endsWith('/saveConnectorSettings')) {
          snapshot = { ...snapshot, connector: { ...snapshot.connector,
            settings: (payload as { args: { settings: OnboardingSnapshot['connector']['settings'] } }).args.settings } }
        }
        if (endpoint.endsWith('/controlConnector')) {
          snapshot = { ...snapshot, connectorRunning: (payload as { args: { action: string } }).args.action !== 'stop' }
        }
        if (endpoint.endsWith('/reloadConnector')) snapshot = { ...snapshot, connectorRunning: true }
        if (endpoint.endsWith('/recoverDevice')) {
          if (failRecovery) return { ok: false, error: { message: '设备创建失败，请重试。' } }
          const action = (payload as { args: { action: string } }).args.action
          snapshot = { ...snapshot, deviceRecovery: null, stage: 'ready', connectorRunning: true,
            connectorId: action === 'recreate' ? 'conn_reconfigured' : snapshot.connectorId }
          return { ok: true, value: action === 'recreate' ? { url: reconfigurationUrl } : null }
        }
        if (endpoint.endsWith('/logout')) {
          if (failLogout) return { ok: false, error: { message: '退出失败，请重试。' } }
          snapshot = { ...snapshot, account: null, stage: 'idle', connectorRunning: false, connectorId: null, flowId: null }
        }
        return { ok: true, value: snapshot }
      } } })
    const locale = loadTestLocale(ctx, require)
    ctx.provide('locale', locale)
    ctx.provide('slots', {
        inject(name: string, register: () => () => void) {
          assert.ok(SLOTS.includes(name), `Unexpected slot: ${name}`)
          return register()
        },
        register(options: { name: string; id?: string; key?: string; label?: () => string; locale: string; inject: () => { host: OnboardingHostApi } }, Component: ComponentType<EntryProps & { t: Translate }>) {
          assert.equal(options.locale, LOCALE_NS)
          const Localized = localeEntry(locale, Component)
          if (options.name === 'sidebar.footer.action') {
            // The foot holds the connection trigger, the usage readout and the
            // reminder. Only the trigger is exercised in place; the other two
            // are rendered on their own once the usage section has been checked.
            if (options.id !== 'agents-anywhere-next') {
              const key = `${options.name}:${options.id ?? options.name}`
              ambientEntries.set(key, options.id ?? options.name)
              ambientComponents.set(options.id ?? options.name, owner => createElement(Localized, { ...options.inject(), wide: true, ...owner }))
              return () => { ambientEntries.delete(key); ambientComponents.delete(options.id ?? options.name) }
            }
            assert.equal(options.id, 'agents-anywhere-next')
            assert.equal(options.label?.(), '远程控制')
            entry = { Component: Localized, props: options.inject() }
            entryCount++
            return () => { entryCount-- }
          }
          if (options.name === 'settings.section') {
            assert.equal(options.id, 'agents-anywhere-usage')
            assert.equal(options.label?.(), '用量与费用')
            pluginEntries.set(options.name, owner => createElement(Localized, { ...options.inject(), wide: true, ...owner } as EntryProps))
            return () => { pluginEntries.delete(options.name) }
          }
          if (options.name === 'plugins.detail.actions') {
            pluginEntries.set(options.name, owner => createElement(Localized, { ...options.inject(), wide: true, ...owner }))
            return () => { pluginEntries.delete(options.name) }
          }
          if (options.name !== 'plugins.bundle.config') {
            // Ambient session surfaces: they render nothing until a session and
            // the display switch are both present, so the harness renders them
            // on their own rather than inside the connection panel's tests.
            const key = `${options.name}:${options.id ?? options.name}`
            ambientEntries.set(key, options.id ?? options.name)
            ambientComponents.set(options.id ?? options.name, owner => createElement(Localized, { ...options.inject(), ...owner } as EntryProps))
            return () => { ambientEntries.delete(key); ambientComponents.delete(options.id ?? options.name) }
          }
          assert.equal(options.key, packageId)
          pluginEntries.set(options.name, owner => createElement(Localized, { ...options.inject(), wide: true, ...owner }))
          return () => { pluginEntries.delete(options.name) }
        },
    })
    await ctx.plugin(client).await()
    assert.equal(entryCount, 1)
    assert.ok(entry)
    const { Component, props } = entry
    const container = document.querySelector('main')!
    const root = createRoot(container)
    unmount = () => root.unmount()
    await act(async () => { root.render(createElement(Component, { ...props, wide: true })) })
    const button = (text: string, scope: ParentNode = dialog() ?? document) => {
      const element = Array.from(scope.querySelectorAll('button')).find(item => item.textContent === text || item.getAttribute('aria-label') === text)
      assert.ok(element, `Missing button: ${text}`)
      return element
    }
    const switchLanguage = async (language: string) => act(async () => { locale.setLocale(language) })
    const dialog = () => document.querySelector<HTMLElement>('[role="dialog"]')
    const trigger = button('远程控制')
    assert.equal(trigger.textContent, '远程控制')
    assert.ok(trigger.querySelector('svg.lucide-smartphone'))
    assert.equal(dialog(), null)
    assert.equal(calls.length, 0, 'A closed connection panel must not poll the Host')
    await switchLanguage('en')
    assert.equal(trigger.textContent, 'Remote Control')
    assert.equal(trigger.getAttribute('aria-label'), 'Remote Control')
    assert.equal(calls.length, 0, 'Changing language must not contact the Host')
    await switchLanguage('zh')
    const listeners = new Set<() => void>()
    let current: string | null = 'native-selected'
    const selectionCalls = () => calls.filter(call => call.endpoint.endsWith('/selection')).map(call =>
      (call.payload as { args: { input: { clientId: string; revision: number; current: string | null } } }).args.input)
    ctx.provide('sessions', { list: {
      getSnapshot: () => ({ current }),
      subscribe(callback: () => void) { listeners.add(callback); return () => { listeners.delete(callback) } },
    } })
    await new Promise(resolve => setTimeout(resolve, 0))
    assert.equal(listeners.size, 1, 'The optional official sessions service must activate its scoped subscription')
    assert.equal(selectionCalls()[0]?.current, current)
    assert.equal(calls.filter(call => !call.endpoint.endsWith('/selection')).length, 0, 'Selection reporting must not require opening the connection panel')
    current = 'another-session'
    for (const listener of listeners) listener()
    assert.equal(selectionCalls().at(-1)?.current, current)
    assert.equal(selectionCalls().at(-1)?.revision, 2)
    assert.equal(selectionCalls()[0]?.clientId, selectionCalls().at(-1)?.clientId)

    // Other plugins may keep hidden or non-modal dialogs mounted on body.
    // Exercise the published panel with those nodes before and after its portal.
    for (const [name, markup] of [
      ['non-modal popover', '<div role="dialog" aria-modal="false"><button>Foreign</button></div>'],
      ['hidden dialog', '<div role="dialog" hidden><button>Foreign</button></div>'],
      ['hidden ancestor', '<div hidden><div role="dialog"><button>Foreign</button></div></div>'],
      ['inert dialog', '<div role="dialog" inert><button>Foreign</button></div>'],
      ['inert ancestor', '<div inert><div role="dialog"><button>Foreign</button></div></div>'],
      ['display none', '<div role="dialog" style="display:none"><button>Foreign</button></div>'],
      ['display none ancestor', '<div style="display:none"><div role="dialog"><button>Foreign</button></div></div>'],
      ['visibility hidden', '<div role="dialog" style="visibility:hidden"><button>Foreign</button></div>'],
    ]) {
      for (const dismissal of ['close button', 'Escape', 'backdrop']) {
        const foreign = document.createElement('div')
        foreign.innerHTML = markup!
        await act(async () => { document.body.append(foreign); trigger.click() })
        const panel = document.querySelector<HTMLElement>('[role="dialog"][aria-label="Agents Anywhere"]')!
        assert.ok(panel)
        const closeButton = panel.querySelector<HTMLButtonElement>('[aria-label="关闭远程控制"]')!
        assert.equal(document.activeElement, closeButton, `${name}: opening focuses the panel`)
        await act(async () => { document.body.append(foreign) })
        assert.equal(panel.hasAttribute('inert'), false, `${name}: a later unrelated dialog must not cover the panel`)
        const lastButton = Array.from(panel.querySelectorAll('button')).at(-1)!
        await act(async () => {
          lastButton.focus()
          lastButton.dispatchEvent(new dom.window.KeyboardEvent('keydown', { key: 'Tab', bubbles: true, cancelable: true }))
        })
        assert.equal(document.activeElement, closeButton, `${name}: Tab stays within the panel`)
        await act(async () => {
          if (dismissal === 'close button') closeButton.click()
          else if (dismissal === 'Escape') document.dispatchEvent(new dom.window.KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }))
          else panel.parentElement!.querySelector<HTMLElement>('[aria-hidden="true"]')!.click()
        })
        assert.equal(panel.isConnected, false, `${name}: ${dismissal} closes the panel`)
        assert.equal(container.hasAttribute('inert'), false)
        assert.equal(document.activeElement, trigger)
        await act(async () => { foreign.remove() })
      }
    }

    // A mounted modal can become active/idle without adding or removing its portal.
    await act(async () => { trigger.click() })
    const stackedPanel = dialog()!
    const stackedClose = button('关闭远程控制')
    const foreignModal = document.createElement('div')
    foreignModal.innerHTML = '<div role="dialog" aria-modal="true" hidden><button>Foreign</button></div>'
    const foreignDialog = foreignModal.firstElementChild as HTMLElement
    await act(async () => { document.body.append(foreignModal) })
    assert.equal(stackedPanel.hasAttribute('inert'), false)
    await act(async () => { foreignDialog.hidden = false })
    assert.equal(stackedPanel.hasAttribute('inert'), true, 'Showing a nested modal covers the panel')
    await act(async () => { stackedClose.click() })
    assert.equal(stackedPanel.isConnected, true, 'A visible modal without registration still blocks parent dismissal')
    await act(async () => { foreignDialog.setAttribute('aria-modal', 'false') })
    assert.equal(stackedPanel.hasAttribute('inert'), false, 'Changing to a non-modal popover restores the panel')
    assert.equal(document.activeElement, stackedClose)
    await act(async () => { foreignDialog.setAttribute('aria-modal', 'true') })
    assert.equal(stackedPanel.hasAttribute('inert'), true)
    await act(async () => { foreignDialog.style.display = 'none' })
    assert.equal(stackedPanel.hasAttribute('inert'), false, 'CSS hiding a mounted modal restores the panel')
    await act(async () => { stackedClose.click(); foreignModal.remove() })
    assert.equal(stackedPanel.isConnected, false)

    await act(async () => { trigger.click() })
    assert.ok(dialog())
    assert.equal(dialog()!.getAttribute('aria-label'), 'Agents Anywhere')
    assert.equal(container.contains(dialog()), false, 'Official Modal must portal outside the sidebar')
    assert.equal(container.hasAttribute('inert'), true)
    assert.equal(trigger.getAttribute('aria-expanded'), 'true')
    assert.equal(document.activeElement, button('关闭远程控制'))
    assert.match(dialog()!.textContent!, /在所有设备间访问你的 Agent、会话和工作空间。/)
    await switchLanguage('en')
    assert.equal(document.activeElement, button('Close Remote Control'))
    await switchLanguage('zh')
    assert.equal(dialog()!.querySelector('input'), null, 'Server fields stay hidden until requested')
    assert.equal(button('登录 Agents Anywhere Cloud').disabled, false)
    await act(async () => { button('登录 Agents Anywhere Cloud').click() })
    assert.deepEqual(JSON.parse(JSON.stringify(calls.find(call => call.endpoint.endsWith('/begin'))?.payload)), { args: { input: { target: 'cloud' } } })
    assert.deepEqual(openedUrls, [{ url: 'https://example.com/onboarding', target: '_blank', features: 'noopener,noreferrer' }])
    assert.equal(dialog()!.querySelector('a')?.href, 'https://example.com/onboarding')
    assert.equal(dialog()!.querySelector('[data-state]')?.getAttribute('data-state'), 'ongoing')
    await act(async () => { document.dispatchEvent(new dom.window.KeyboardEvent('keydown', { key: 'Escape', bubbles: true })) })
    assert.equal(dialog(), null)
    assert.equal(container.hasAttribute('inert'), false)
    assert.equal(document.activeElement, trigger)
    assert.equal(calls.filter(call => /\/(cancel|logout)$/.test(call.endpoint)).length, 0, 'Closing the dialog must preserve the Host connection flow')
    await act(async () => { trigger.click() })
    assert.equal(document.querySelectorAll('[role="dialog"]').length, 1)
    await act(async () => { button('取消本次连接').click() })
    assert.ok(calls.some(call => call.endpoint === 'agentsAnywhereOnboarding/cancel'))
    assert.equal(dialog()!.querySelector('a'), null)

    await act(async () => { button('连接到你自己的 Agents Anywhere 服务实例').click() })
    const inputs = Array.from(dialog()!.querySelectorAll('input'))
    assert.equal(inputs.length, 1, 'Self-hosted login accepts only the backend address')
    const input = inputs[0]!
    assert.equal(input.labels?.[0]?.textContent, '连接到你自己的 Agents Anywhere 服务实例')
    assert.equal(input.placeholder, '输入服务器地址，例如 https://your-server.com')
    assert.equal(input.inputMode, 'url')
    assert.equal(document.activeElement, input)
    assert.equal(button('连接服务器').disabled, true)
    assert.ok(dialog()!.querySelector('svg.lucide-server'))
    const enterServer = async (value: string) => act(async () => {
      Object.getOwnPropertyDescriptor(dom.window.HTMLInputElement.prototype, 'value')!.set!.call(input, value)
      input.dispatchEvent(new dom.window.Event('input', { bubbles: true }))
    })
    await enterServer('http://127.0.0.1:8000')
    assert.equal(button('连接服务器').disabled, false)
    await act(async () => {
      dialog()!.querySelector('form')!.dispatchEvent(new dom.window.Event('submit', { bubbles: true, cancelable: true }))
    })
    assert.deepEqual(JSON.parse(JSON.stringify(calls.filter(call => call.endpoint.endsWith('/begin')).at(-1)?.payload)), {
      args: { input: { target: 'server', serverUrl: 'http://127.0.0.1:8000' } },
    })
    assert.equal(calls.some(call => call.endpoint.endsWith('/configure')), false, 'Connecting must initiate login, not just save a form')
    assert.match(dialog()!.textContent!, /已打开登录页面，完成登录后将自动返回。/)
    await act(async () => { button('取消本次连接').click() })

    failNextBegin = true
    await act(async () => { button('连接服务器').click() })
    assert.equal(input.getAttribute('aria-invalid'), 'true')
    assert.match(document.getElementById(input.getAttribute('aria-describedby')!)!.textContent!, /无法连接服务器/)
    const failedDialog = dialog()
    await switchLanguage('en')
    assert.equal(dialog(), failedDialog)
    assert.equal(dialog()!.querySelector('input'), input)
    assert.equal(input.value, 'http://127.0.0.1:8000')
    assert.equal(input.placeholder, 'Enter a server address, e.g. https://your-server.com')
    assert.match(document.getElementById(input.getAttribute('aria-describedby')!)!.textContent!, /Unable to connect to the server/)
    assert.ok(button('Connect to server'))
    await switchLanguage('zh')
    await enterServer('https://another.example')
    assert.equal(input.getAttribute('aria-invalid'), 'false')
    await act(async () => { button('登录 Agents Anywhere Cloud').click() })
    assert.deepEqual(JSON.parse(JSON.stringify(calls.filter(call => call.endpoint.endsWith('/begin')).at(-1)?.payload)), { args: { input: { target: 'cloud' } } })
    await act(async () => { button('取消本次连接').click() })

    await act(async () => {
      button('去 GitHub 点 Star').focus()
      button('去 GitHub 点 Star').dispatchEvent(new dom.window.KeyboardEvent('keydown', { key: 'Tab', bubbles: true, cancelable: true }))
    })
    assert.equal(document.activeElement, button('关闭远程控制'))
    await act(async () => { button('关闭远程控制').click() })
    assert.equal(dialog(), null)
    await act(async () => { root.render(createElement(Component, { ...props, wide: false })) })
    assert.equal(trigger.textContent, '', 'Collapsed sidebar must keep only the icon and accessible name')
    assert.ok(trigger.querySelector('svg.lucide-smartphone'))
    await act(async () => { trigger.click() })
    await act(async () => { (dialog()!.parentElement!.firstElementChild as HTMLElement).click() })
    assert.equal(dialog(), null, 'Mask click must close the dialog')
    assert.equal(container.hasAttribute('inert'), false)
    await act(async () => { trigger.click() })

    const avatar = 'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jL1sAAAAASUVORK5CYII='
    snapshot = {
      ...snapshot, stage: 'ready', connectorRunning: true, connectorId: 'conn_test',
      account: { userId: 'user-test', displayName: 'BensonWang', email: 'benson@example.test', avatar },
    }
    await act(async () => { await new Promise(resolve => setTimeout(resolve, 1_600)) })
    assert.equal(dialog()!.getAttribute('aria-label'), 'Agents Anywhere', 'Login completion replaces the form without reopening the panel')
    const wordmark = dom.window.getComputedStyle(dialog()!.querySelector('h2')!)
    assert.match(wordmark.fontFamily, /AA Caveat/)
    assert.equal(wordmark.fontSize, '20px')
    assert.equal(wordmark.fontWeight, '500')
    assert.equal(dialog()!.querySelector('input'), null)
    assert.match(dialog()!.textContent!, /BensonWang/)
    assert.match(dialog()!.textContent!, /benson@example.test/)
    assert.match(dialog()!.textContent!, /Connector运行中/)
    assert.equal(dialog()!.querySelector('[data-state]')?.getAttribute('data-state'), 'done')
    assert.doesNotMatch(dialog()!.textContent!, /连接手机|继续设置|连接服务器|浏览器没有打开|登录 Agents Anywhere Cloud|OR/)
    assert.deepEqual(Array.from(dialog()!.querySelectorAll('button')).map(element => element.textContent).filter(Boolean), ['登录和连接', '设置', '运行日志', '打开 Web', '手机连接', '退出登录', '下载 Agents Anywhere 桌面端', '加入内测交流群', '去 GitHub 点 Star'])
    for (const [label, url] of [
      ['下载 Agents Anywhere 桌面端', 'https://www.agents-anywhere.com'],
      ['加入内测交流群', 'https://github.com/anywhere-labs/Agents-Anywhere#%E4%BA%A4%E6%B5%81%E4%B8%8E%E5%8F%8D%E9%A6%88'],
      ['去 GitHub 点 Star', 'https://github.com/anywhere-labs/Agents-Anywhere'],
    ]) {
      await act(async () => { button(label!).click() })
      assert.deepEqual(openedUrls.at(-1), { url, target: '_blank', features: 'noopener,noreferrer' })
    }
    const avatarImage = dialog()!.querySelector('img')!
    assert.equal(avatarImage.getAttribute('src'), avatar)
    await act(async () => { avatarImage.dispatchEvent(new dom.window.Event('error')) })
    assert.equal(dialog()!.querySelector('img'), null, 'Broken avatars fall back to the official user icon')
    assert.ok(dialog()!.querySelector('[aria-label="账号信息"] svg'))

    const beginsBeforeOpeningWeb = calls.filter(call => call.endpoint.endsWith('/begin')).length
    await act(async () => { button('打开 Web').click() })
    assert.equal(openedUrls.at(-1)?.url, snapshot.webAppUrl)
    assert.equal(calls.filter(call => call.endpoint.endsWith('/begin')).length, beginsBeforeOpeningWeb, 'Opening Web must not restart OAuth or pairing')

    await act(async () => { button('手机连接').click() })
    assert.equal(dialog()!.querySelector('img[alt="手机连接二维码"]')?.getAttribute('src'), mobile.qrImage)
    assert.ok(calls.some(call => call.endpoint.endsWith('/createMobileLogin')))
    const qrImage = dialog()!.querySelector('img[alt="手机连接二维码"]')
    const qrRequests = calls.filter(call => call.endpoint.endsWith('/createMobileLogin')).length
    await switchLanguage('en')
    assert.equal(dialog()!.querySelector('img[alt="Mobile connection QR code"]'), qrImage)
    assert.ok(button('Hide QR code'))
    assert.equal(calls.filter(call => call.endpoint.endsWith('/createMobileLogin')).length, qrRequests)
    await switchLanguage('zh')
    assert.doesNotMatch(dialog()!.textContent!, /安装地址|下载手机端|App Store|Google Play/)
    mobile = { ...mobile, status: 'pending_web_confirm', deviceName: 'Test Phone', qrImage: null }
    await act(async () => { await new Promise(resolve => setTimeout(resolve, 1_700)) })
    assert.match(dialog()!.textContent!, /Test Phone请求连接此账号/)
    assert.equal(dialog()!.querySelector('img[alt="手机连接二维码"]'), null)
    await act(async () => { button('确认连接').click() })
    assert.deepEqual(JSON.parse(JSON.stringify(calls.filter(call => call.endpoint.endsWith('/confirmMobileLogin')).at(-1)?.payload)), {
      args: { id: 'qr-test', approved: true },
    })
    mobile = { ...mobile, status: 'consumed' }
    await act(async () => { await new Promise(resolve => setTimeout(resolve, 1_700)) })
    assert.match(dialog()!.textContent!, /手机已连接/)
    await act(async () => { button('收起二维码').click() })

    await act(async () => { button('设置').click() })
    assert.equal(button('设置').getAttribute('aria-selected'), 'true')
    assert.equal(dialog()!.querySelector('[role="tabpanel"]')?.getAttribute('aria-labelledby'), button('设置').id)
    assert.match(dialog()!.textContent!, /Connector IDconn_test/)
    assert.doesNotMatch(dialog()!.textContent!, /随插件启动|高级参数|心跳间隔|重连间隔|连接时同步已有会话|重置本机连接|数据：|日志：/)
    assert.ok(!dialog()!.textContent!.includes(snapshot.connector.dataPath))
    assert.ok(!dialog()!.textContent!.includes(snapshot.connector.logsPath))
    assert.equal(button('恢复出厂设置').parentElement, button('打开数据目录').parentElement)
    assert.equal(button('恢复出厂设置').parentElement, button('打开日志目录').parentElement)
    assert.equal(button('保存并重启').disabled, true)
    await act(async () => { button('同步间隔').click() })
    const interval = Array.from(dialog()!.querySelectorAll('[role="menuitem"]')).find(item => item.textContent?.includes('60 秒')) as HTMLElement | undefined
    assert.ok(interval)
    await switchLanguage('en')
    assert.equal(button('Settings').getAttribute('aria-selected'), 'true')
    assert.ok(button('Save and restart').disabled)
    await switchLanguage('zh')
    await act(async () => { interval.click() })
    await act(async () => { button('保存并重启').click() })
    const savedSettings = (calls.find(call => call.endpoint.endsWith('/saveConnectorSettings'))?.payload as { args: { settings: { syncIntervalSeconds: number } } }).args.settings
    assert.equal(savedSettings.syncIntervalSeconds, 60)
    assert.match(dialog()!.textContent!, /设置已保存/)
    await act(async () => { button('停止 Connector').click() })
    assert.deepEqual(JSON.parse(JSON.stringify(calls.filter(call => call.endpoint.endsWith('/controlConnector')).at(-1)?.payload)), { args: { action: 'stop' } })
    assert.ok(button('启动 Connector'))
    await act(async () => { button('启动 Connector').click() })
    assert.ok(button('重启 Connector'))
    await act(async () => { button('重新加载 Connector').click() })
    assert.equal(calls.filter(call => call.endpoint.endsWith('/reloadConnector')).length, 1, 'Reload mirrors the bundled Connector again')
    await switchLanguage('en')
    assert.equal(button('Reload Connector').textContent, 'Reload Connector')
    await switchLanguage('zh')
    await act(async () => { button('打开日志目录').click() })
    assert.deepEqual(JSON.parse(JSON.stringify(calls.filter(call => call.endpoint.endsWith('/openConnectorFolder')).at(-1)?.payload)), { args: { folder: 'logs' } })
    await act(async () => { button('恢复出厂设置').focus(); button('恢复出厂设置').click() })
    assert.equal(document.querySelectorAll('[role="dialog"]').length, 2)
    assert.equal(dialog()!.hasAttribute('inert'), true, 'The parent dialog must be inert while confirming a reset')
    assert.equal(calls.some(call => call.endpoint.endsWith('/resetConnector')), false, 'Opening confirmation must never reset the device')
    const confirmation = document.querySelectorAll('[role="dialog"]')[1]!
    await act(async () => {
      button('关闭远程控制').click()
      dialog()!.parentElement!.querySelector<HTMLElement>('[aria-hidden="true"]')!.click()
    })
    assert.equal(confirmation.isConnected, true, 'Parent close button and backdrop preserve a real stacked confirmation')
    assert.ok(dialog()!.hasAttribute('inert'))
    await switchLanguage('en')
    assert.equal(document.querySelectorAll('[role="dialog"]')[1], confirmation)
    assert.match(confirmation.textContent!, /I understand the effects of a factory reset/)
    assert.match(confirmation.textContent!, /Confirm factory reset/)
    await switchLanguage('zh')
    await act(async () => { document.dispatchEvent(new dom.window.KeyboardEvent('keydown', { key: 'Escape', bubbles: true })) })
    assert.equal(document.querySelectorAll('[role="dialog"]').length, 1, 'Escape closes only the reset confirmation')
    assert.equal(dialog()!.hasAttribute('inert'), false)
    assert.equal(document.activeElement, button('恢复出厂设置'))
    await act(async () => {
      button('设置').dispatchEvent(new dom.window.KeyboardEvent('keydown', { key: 'ArrowLeft', bubbles: true, cancelable: true }))
    })
    assert.equal(button('登录和连接').getAttribute('aria-selected'), 'true')
    assert.equal(document.activeElement, button('登录和连接'))

    // An older Host lacks webAppUrl while the linked Client has already hot-reloaded.
    const { webAppUrl: _webAppUrl, ...legacySnapshot } = snapshot
    snapshot = legacySnapshot as OnboardingSnapshot
    await act(async () => { button('关闭远程控制').click() })
    await act(async () => { trigger.click() })
    assert.equal(button('打开 Web').disabled, false)
    await act(async () => { button('打开 Web').click() })
    assert.equal(openedUrls.at(-1)?.url, 'http://127.0.0.1:5174/#/')
    snapshot = { ...snapshot, webAppUrl: _webAppUrl }

    const reopen = async () => {
      await act(async () => { button('关闭远程控制').click() })
      await act(async () => { trigger.click() })
    }
    for (const [status, label, action, message] of [
      ['deleted', '重新配置', 'recreate', '本机设备已被删除，请重新配置以恢复连接。'],
      ['disconnected', '重新连接', 'reconnect', '本机设备已断开连接，是否重新连接？'],
      ['unavailable', '重新检查', 'check', '暂时无法确认设备状态，请检查网络后重试。'],
    ] as const) {
      snapshot = { ...snapshot, stage: 'error', connectorRunning: false, deviceRecovery: { connectorId: 'conn_test', status, message } }
      await reopen()
      assert.ok(button(label).closest('[role="status"]'), 'Recovery action belongs inside the Connector status area')
      assert.ok(dialog()!.textContent!.includes(message))
      assert.equal(document.querySelectorAll('[role="dialog"]').length, 1)
      const openedBeforeRecovery = openedUrls.length
      await act(async () => { button(label).click(); button(label).click() })
      assert.equal(openedUrls.length, openedBeforeRecovery + (action === 'recreate' ? 1 : 0))
      if (action === 'recreate') {
        assert.equal(openedUrls.at(-1)?.url, reconfigurationUrl)
        assert.equal(dialog()!.querySelector<HTMLAnchorElement>('a[href*="onboarding?"]')?.href, reconfigurationUrl)
        assert.match(dialog()!.textContent!, /点击继续配置/)
        assert.doesNotMatch(dialog()!.textContent!, /重新创建/)
      }
      assert.deepEqual(JSON.parse(JSON.stringify(calls.filter(call => call.endpoint.endsWith('/recoverDevice')).at(-1)?.payload)), { args: { action } })
      assert.match(dialog()!.textContent!, /Connector运行中/)
      assert.equal(button('退出登录').disabled, false)
    }
    snapshot = { ...snapshot, stage: 'error', connectorRunning: false, deviceRecovery: {
      connectorId: 'conn_test', status: 'deleted', message: '本机设备已被删除，请重新配置以恢复连接。',
    } }
    failRecovery = true
    await reopen()
    const openedBeforeFailure = openedUrls.length
    await act(async () => { button('重新配置').click() })
    assert.equal(openedUrls.length, openedBeforeFailure)
    assert.match(dialog()!.textContent!, /设备创建失败/)
    assert.equal(button('重新配置').disabled, false)
    failRecovery = false
    snapshot = { ...snapshot, stage: 'ready', deviceRecovery: null, connectorRunning: false }
    await reopen()
    assert.match(dialog()!.textContent!, /Connector未运行/)
    assert.equal(dialog()!.querySelector('[data-state]')?.getAttribute('data-state'), 'warning')
    snapshot = { ...snapshot, stage: 'starting', message: '正在准备运行环境…' }
    await reopen()
    assert.match(dialog()!.textContent!, /Connector正在启动/)
    snapshot = { ...snapshot, stage: 'error', message: 'Connector 意外退出。' }
    await reopen()
    assert.match(dialog()!.textContent!, /Connector运行异常/)
    assert.equal(dialog()!.querySelector('[data-state]')?.getAttribute('data-state'), 'error')
    failInspect = true
    await reopen()
    assert.match(dialog()!.textContent!, /读取状态失败/)
    assert.doesNotMatch(dialog()!.textContent!, /BensonWang|打开 Web|退出登录|登录 Agents Anywhere Cloud/)
    assert.ok(button('重新检查'))
    // Diagnostics must stay accessible when installation/ownership inspection fails.
    await act(async () => { button('运行日志').click() })
    assert.match(dialog()!.textContent!, /session.visibility_read.failed/)
    assert.match(dialog()!.textContent!, /native-test/)
    assert.equal(dialog()!.querySelector('[role="tabpanel"]')?.getAttribute('aria-labelledby'), button('运行日志').id)
    assert.doesNotMatch(dialog()!.textContent!, /BensonWang|benson@example/)
    await act(async () => { button('暂停刷新').click() })
    const pausedReads = calls.filter(call => call.endpoint.endsWith('/readRuntimeLogs')).length
    await act(async () => { await new Promise(resolve => setTimeout(resolve, 2100)) })
    assert.equal(calls.filter(call => call.endpoint.endsWith('/readRuntimeLogs')).length, pausedReads)
    failLogs = true
    await act(async () => { button('刷新').click() })
    assert.match(dialog()!.textContent!, /运行日志读取失败/)
    assert.match(dialog()!.textContent!, /native-test/, 'Failed refresh keeps the last successful logs')
    failLogs = false
    await act(async () => { button('刷新').click(); button('继续刷新').click() })
    const resumedReads = calls.filter(call => call.endpoint.endsWith('/readRuntimeLogs')).length
    await act(async () => { await new Promise(resolve => setTimeout(resolve, 2100)) })
    assert.ok(calls.filter(call => call.endpoint.endsWith('/readRuntimeLogs')).length > resumedReads)
    failInspect = false
    await reopen()

    const signedInSnapshot = snapshot
    const installed: DesktopDetection = { status: 'installed', executablePath: '/example/Electron', launchArgs: [], packaged: false, message: 'installed' }
    const actionsBeforeDesktop = calls.filter(call => /\/(begin|logout|cancel)$/.test(call.endpoint)).length
    for (const account of [signedInSnapshot.account, null]) {
      snapshot = { ...signedInSnapshot, account, desktop: installed }
      const readsBefore = calls.filter(call => call.endpoint.endsWith('/inspect')).length
      await reopen()
      assert.ok(calls.filter(call => call.endpoint.endsWith('/inspect')).length > readsBefore, 'Every opening must perform a fresh detection')
      assert.equal(dialog()!.getAttribute('aria-label'), '远程控制')
      assert.match(dialog()!.textContent!, /Agents Anywhere 桌面端正在运行。请在桌面端完成连接设置。/)
      assert.equal(dialog()!.querySelector('input, img, form, a'), null)
      assert.doesNotMatch(dialog()!.textContent!, /BensonWang|账号信息|Connector|打开 Web|退出登录|登录 Agents Anywhere Cloud/)
      assert.equal(dialog()!.querySelectorAll('button').length, 8, 'Desktop handoff keeps the open action and bridge diagnostics')
    }
    const openBefore = calls.filter(call => call.endpoint.endsWith('/openDesktop')).length
    await act(async () => { button('打开 Agents Anywhere').click() })
    assert.equal(calls.filter(call => call.endpoint.endsWith('/openDesktop')).length, openBefore + 1)
    failOpenDesktop = true
    await act(async () => { button('打开 Agents Anywhere').click() })
    assert.match(dialog()!.textContent!, /无法打开 Agents Anywhere 桌面端/)
    failOpenDesktop = false
    assert.equal(calls.filter(call => /\/(begin|logout|cancel)$/.test(call.endpoint)).length, actionsBeforeDesktop)

    snapshot = signedInSnapshot
    await reopen()
    assert.match(dialog()!.textContent!, /BensonWang/)
    let releaseInspection!: () => void
    inspectGate = new Promise(resolve => { releaseInspection = resolve })
    snapshot = { ...signedInSnapshot, desktop: installed }
    await reopen()
    assert.match(dialog()!.textContent!, /正在检查连接方式/)
    assert.doesNotMatch(dialog()!.textContent!, /BensonWang|登录 Agents Anywhere Cloud|已安装桌面端/)
    await act(async () => { releaseInspection() })
    inspectGate = null
    assert.match(dialog()!.textContent!, /Agents Anywhere 桌面端正在运行/)

    // A response from an earlier, closed opening must not overwrite the current mode.
    inspectGate = new Promise(resolve => { releaseInspection = resolve })
    snapshot = signedInSnapshot
    await reopen()
    assert.match(dialog()!.textContent!, /正在检查连接方式/)
    inspectGate = null
    snapshot = { ...signedInSnapshot, desktop: installed }
    await reopen()
    await act(async () => { releaseInspection() })
    assert.match(dialog()!.textContent!, /Agents Anywhere 桌面端正在运行/)
    assert.doesNotMatch(dialog()!.textContent!, /BensonWang/)

    snapshot = { ...signedInSnapshot, desktop: { status: 'error', message: '安装记录无法读取。' } }
    await reopen()
    assert.match(dialog()!.textContent!, /安装记录无法读取/)
    assert.doesNotMatch(dialog()!.textContent!, /BensonWang|打开 Web|退出登录/)
    snapshot = signedInSnapshot
    await act(async () => { button('重新检查').click() })
    assert.equal(dialog()!.getAttribute('aria-label'), 'Agents Anywhere')

    const logoutCalls = () => calls.filter(call => call.endpoint.endsWith('/logout')).length
    const logoutBefore = logoutCalls()
    await act(async () => { button('退出登录').click() })
    const logoutDialog = () => document.querySelector<HTMLElement>('[role="dialog"][aria-label="退出登录"]')
    assert.match(logoutDialog()!.textContent!, /本机连接将停止/)
    assert.equal(logoutCalls(), logoutBefore, 'Opening confirmation must preserve the connection')
    await act(async () => { button('取消', logoutDialog()!).click() })
    assert.equal(logoutDialog(), null)
    assert.equal(logoutCalls(), logoutBefore, 'Cancelling must preserve the connection')
    await act(async () => { button('退出登录').click() })
    await act(async () => { button('关闭退出登录确认', logoutDialog()!).click() })
    assert.equal(logoutDialog(), null)
    assert.equal(logoutCalls(), logoutBefore)
    failLogout = true
    await act(async () => { button('退出登录').click() })
    await act(async () => { button('确认退出', logoutDialog()!).click() })
    assert.equal(dialog()!.getAttribute('aria-label'), 'Agents Anywhere')
    assert.match(logoutDialog()!.querySelector('[role="alert"]')!.textContent!, /退出失败/)
    assert.equal(logoutCalls(), logoutBefore + 1)
    failLogout = false
    await act(async () => { button('确认退出', logoutDialog()!).click() })
    assert.equal(logoutDialog(), null)
    assert.equal(logoutCalls(), logoutBefore + 2)
    assert.equal(dialog()!.getAttribute('aria-label'), 'Agents Anywhere')
    assert.equal(button('登录 Agents Anywhere Cloud').disabled, false)
    assert.doesNotMatch(dialog()!.textContent!, /BensonWang|benson@example.test|退出登录/)

    // The manager owns the page shell and bundle switch. AA contributes only
    // its real settings body and the panel action in the manager's header.
    assert.equal(pluginEntries.size, 3, 'The usage settings section registers alongside the bundle entries')
    const renderActions = pluginEntries.get('plugins.detail.actions')!
    await act(async () => { root.render(renderActions({ subject: { kind: 'item', id: 'other' } })) })
    assert.equal(container.textContent, '')
    assert.equal(dialog(), null)
    await act(async () => { root.render(renderActions({ subject: { kind: 'bundle', pkg: { name: packageId, enabled: false } } })) })
    assert.equal(container.textContent, '')
    await act(async () => { root.render(renderActions({ subject: { kind: 'bundle', pkg: { name: packageId, enabled: true } } })) })
    const panelButton = button('打开面板')
    await switchLanguage('en')
    assert.equal(panelButton.textContent, 'Open panel')
    await switchLanguage('zh')
    await act(async () => { panelButton.click() })
    assert.ok(dialog())
    await act(async () => { button('关闭远程控制').click() })
    assert.equal(document.activeElement, panelButton)
    await act(async () => { root.render(pluginEntries.get('plugins.bundle.config')!({ view: 'page' })) })
    assert.ok(container.querySelector('form'), 'Bundle details must contain the real Connector settings form')
    assert.match(container.textContent!, /Connector 二进制/)
    assert.match(container.textContent!, /同步设置/)
    const settingsForm = container.querySelector('form')
    await switchLanguage('en')
    assert.equal(container.querySelector('form'), settingsForm)
    assert.match(container.textContent!, /Sync settings/)
    await switchLanguage('zh')
    assert.equal(container.querySelector('h1, h2'), null, 'The official detail supplies the title and layout')
    await act(async () => { button('前往登录').click() })
    assert.ok(dialog(), 'Settings can open the same connection panel for pairing')

    // The usage section renders real wire shapes: amounts formatted once, four
    // tabs with keyboard selection, and the removable filter line only when
    // something is filtered.
    const renderUsage = async () => {
      const render = pluginEntries.get('settings.section')!
      await act(async () => { root.render(render({})) })
      return container
    }
    await renderUsage()
    const usageText = () => container.textContent ?? ''
    const tab = (name: string) => Array.from(container.querySelectorAll('[role="tab"]'))
      .find(element => element.textContent === name)
    const field = (label: string) => {
      const element = container.querySelector<HTMLInputElement>(`input[aria-label="${label}"]`)
      assert.ok(element, `Missing field: ${label}`)
      return element
    }
    const setValue = async (input: HTMLInputElement, value: string) => {
      await act(async () => {
        Object.getOwnPropertyDescriptor(dom.window.HTMLInputElement.prototype, 'value')!.set!.call(input, value)
        input.dispatchEvent(new dom.window.Event('input', { bubbles: true }))
      })
    }
    const usageCalls = (endpoint: string) => calls.filter(call => call.endpoint.endsWith(endpoint))
    // The client factory runs in its own context, so its arrays carry a foreign
    // prototype that deep equality rejects; compare plain data instead.
    const plain = (value: unknown) => JSON.parse(JSON.stringify(value)) as unknown
    const lastFilters = () => (usageCalls('/usageReport').at(-1)!.payload as { args: { filters: Record<string, unknown> } }).args.filters
    assert.match(usageText(), /用量与费用|概览/, 'The section exposes its tabs')
    assert.ok(tab('概览') && tab('用量') && tab('定价') && tab('显示'), 'All four tabs exist')
    assert.equal(tab('概览')!.getAttribute('aria-selected'), 'true')
    assert.match(usageText(), /3,048,722,461/, 'The hero shows the period token total')
    assert.match(usageText(), /¥3,677\.19/, 'The amount follows the tokens')
    assert.match(usageText(), /20,311/, 'The hero shows the call count')
    assert.match(usageText(), /96\.9%/, 'The hero shows the cache hit rate')
    assert.match(usageText(), /deepseek-v4\.1-flash/, 'The ranking lists the costliest model')
    assert.match(usageText(), /其他 · 3/, 'Rankings fold the tail into one row')
    assert.equal(container.querySelector('[aria-label^="移除筛选"]'), null,
      'No filter line is rendered when nothing is filtered')
    await act(async () => {
      ;(tab('概览') as HTMLElement).focus()
      tab('概览')!.dispatchEvent(new dom.window.KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true }))
    })
    assert.equal(tab('用量')!.getAttribute('aria-selected'), 'true', 'Arrow keys move between tabs')

    const headers = Array.from(container.querySelectorAll('thead th')).map(cell => cell.textContent)
    assert.deepEqual(headers, ['日期', 'Token', '调用', '花费'], 'The day table leads with tokens')
    assert.match(usageText(), /热力图/, 'The heatmap card leads with its own title')
    assert.match(usageText(), /7 天 · 工作日 × 小时/, 'A 7-day report shows the weekday × hour grid')
    assert.match(usageText(), /Token 最多的会话/)
    assert.match(usageText(), /agentanywhere/, 'A session leads with its project name, not its id')
    assert.match(usageText(), /合计/, 'The day table totals the period')

    // Each period draws a different heatmap: 30 days become day × time bands and
    // 90 days a calendar of one cell per day; today has none at all.
    const pickPeriod = async (label: string) => {
      await act(async () => {
        const option = Array.from(container.querySelectorAll('[role="tab"], button'))
          .find(element => element.textContent === label) as HTMLElement | undefined
        assert.ok(option, `Missing period: ${label}`)
        option.click()
      })
    }
    await pickPeriod('近 30 天')
    assert.match(usageText(), /30 天 · 每日 × 时段/, '30 days switch to the day × band grid')
    assert.match(usageText(), /仅计有小时粒度的记录/, 'The band grid says which records it counts')
    assert.match(usageText(), /全天/, 'Usage without an hour gets its own row')
    await pickPeriod('近 90 天')
    assert.match(usageText(), /90 天 · 每日/, '90 days switch to the daily calendar')
    await pickPeriod('今天')
    assert.doesNotMatch(usageText(), /热力图/, 'Today has no heatmap')
    assert.equal(container.querySelectorAll('[data-hour]').length, 24, 'Today draws one bar per hour')
    assert.match(usageText(), /另有 .* 未分时/, 'Today says how much usage has no hour')
    await pickPeriod('近 7 天')

    await act(async () => { (tab('定价') as HTMLElement).click() })
    assert.match(usageText(), /28 个模型 · 已定价 26/, 'Pricing leads with how many models are priced')
    assert.match(usageText(), /异常 2/, 'Zero-rate models are surfaced as anomalies')
    // The editor keeps every peak window the Server stored, and a draft survives
    // collapsing the editor.
    const modelRow = () => Array.from(container.querySelectorAll('button[title]'))
      .find(element => element.getAttribute('title') === 'deepseek-v4.1-flash')
    assert.ok(modelRow(), 'A priced model row exists')
    await act(async () => { (modelRow() as HTMLElement).click() })
    await setValue(field('deepseek-v4.1-flash 输入'), '1.5')
    assert.match(usageText(), /未保存/, 'An edited model is marked unsaved')
    await act(async () => { button('收起').click() })
    await act(async () => { (modelRow() as HTMLElement).click() })
    assert.equal(field('deepseek-v4.1-flash 输入').value, '1.5', 'A draft survives collapsing the editor')
    await act(async () => { button('保存').click() })
    const saved = (usageCalls('/usageSavePrice').at(-1)!.payload as { args: { price: UsagePrice } }).args.price
    assert.equal(saved.rates.input, '1.5')
    assert.deepEqual(plain(saved.peak?.windows), [
      { weekdays: [0, 1, 2, 3, 4], startMinute: 540, endMinute: 720 },
      { weekdays: [0, 1, 2, 3, 4], startMinute: 840, endMinute: 1080 },
    ], 'Saving a price keeps every peak window')
    assert.match(usageText(), /已保存/, 'Saving reports when the new version took effect')

    await act(async () => { (tab('显示') as HTMLElement).click() })
    assert.match(usageText(), /侧栏底部/, 'The display tab previews the sidebar foot')
    const switches = Array.from(container.querySelectorAll('[role="switch"]'))
    assert.ok(switches.length >= 5, 'Display switches expose their state')
    assert.ok(switches.every(element => element.getAttribute('aria-checked') !== null))
    const preview = () => container.querySelector('[aria-label="侧栏预览"]')!
    assert.match(preview().textContent ?? '', /3\.05B/, 'The preview shows the real readout')
    await act(async () => { button('显示今日 Token').click() })
    assert.equal(button('显示今日 Token').getAttribute('aria-checked'), 'false')
    assert.match(preview().textContent ?? '', /deepseek-v4\.1-flash/, 'The preview follows the switch at once')
    await act(async () => { button('显示今日 Token').click() })
    assert.equal(button('显示今日 Token').getAttribute('aria-checked'), 'true')
    assert.match(preview().textContent ?? '', /3\.05B/, 'The preview returns to today\'s tokens')

    await act(async () => { (tab('概览') as HTMLElement).click() })
    // A ranking row is a filter: selecting it adds the removable tag line, keeps
    // the row pressed, and leaves the ranking itself whole.
    const rankRow = () => Array.from(container.querySelectorAll('button[aria-pressed]'))
      .find(element => element.getAttribute('title')?.startsWith('deepseek-v4.1-flash ·'))
    assert.ok(rankRow(), 'A ranking row is selectable')
    await act(async () => { (rankRow() as HTMLElement).click() })
    assert.equal(rankRow()?.getAttribute('aria-pressed'), 'true', 'The selected row stays pressed')
    assert.ok(container.querySelector('[aria-label="移除筛选 deepseek-v4.1-flash"]'),
      'Selecting a ranking key reveals a removable filter tag')
    assert.match(usageText(), /清除全部/, 'The filter line offers a clear-all action')
    assert.match(usageText(), /gemini-4-neon-high/, 'The ranking keeps its other rows while one is selected')

    // Choosing a custom period reads a complete range; a reversed range is
    // reported in place and never sent.
    await act(async () => { button('清除全部').click() })
    await act(async () => { (tab('自定义') as HTMLElement).click() })
    assert.deepEqual(plain(lastFilters()), { period: 'custom', fromDate: '2026-12-04', toDate: '2026-12-10' })
    const reports = usageCalls('/usageReport').length
    await setValue(field('开始日期'), '2026-12-20')
    assert.match(usageText(), /开始日期不能晚于结束日期/, 'A reversed range is reported in place')
    assert.equal(usageCalls('/usageReport').length, reports, 'An invalid range is never sent')
    await setValue(field('开始日期'), '2026-12-01')
    assert.deepEqual(plain(lastFilters()), { period: 'custom', fromDate: '2026-12-01', toDate: '2026-12-10' })
    await act(async () => { (tab('今天') as HTMLElement).click() })
    assert.deepEqual(plain(lastFilters()), { period: 'today' }, 'A named period never carries dates')

    // The ambient surfaces share one read per fact: the foot readout opens
    // today's detail, the composer strip opens the session, and a completed
    // turn shows its own cost.
    const ambient = (id: string, owner: Record<string, unknown>) => ambientComponents.get(id)!(owner)
    await act(async () => { root.render(ambient('agents-anywhere-usage-footer', { wide: true })) })
    const readout = container.querySelector<HTMLElement>('button[aria-haspopup="dialog"]')!
    assert.match(readout.textContent ?? '', /3\.05B/, 'The foot readout shows today\'s tokens')
    await act(async () => { readout.click() })
    assert.equal(dialog()?.getAttribute('aria-label'), '今日用量')
    assert.match(dialog()?.textContent ?? '', /20,311/)
    // Today's table folds its tail like the rankings do: a model beyond the
    // fifth is reachable rather than silently dropped from today's spend.
    assert.match(dialog()?.textContent ?? '', /其他 · \d+/, 'The dialog folds the model tail into one row')
    const otherRow = Array.from(dialog()!.querySelectorAll<HTMLElement>('button[aria-expanded]'))
      .find(element => element.textContent?.startsWith('其他'))!
    await act(async () => { otherRow.click() })
    assert.equal(otherRow.getAttribute('aria-expanded'), 'true')
    assert.match(dialog()?.textContent ?? '', /gemini-4-neon-xhigh/, 'Expanding the tail lists the remaining models')
    await act(async () => { button('关闭').click() })
    assert.equal(dialog(), null)

    await act(async () => { root.render(ambient('agents-anywhere-usage-composer', { sessionId: 'native-test' })) })
    const strip = container.querySelector<HTMLElement>('button[aria-haspopup="dialog"]')!
    assert.match(strip.textContent ?? '', /token/, 'The composer strip shows the session tokens')
    assert.match(strip.textContent ?? '', /96\.9%/, 'The composer strip shows the cache hit rate')
    await act(async () => { strip.click() })
    assert.equal(dialog()?.getAttribute('aria-label'), '本会话用量')
    assert.deepEqual(Array.from(dialog()!.querySelectorAll('thead th')).map(cell => cell.textContent),
      ['轮次', 'Token', '输入', '缓存', '输出', '花费'])
    await act(async () => { button('关闭').click() })

    await act(async () => { root.render(ambient('agents-anywhere-usage-turn', { sessionId: 'native-test', turn: { turn: 1 } })) })
    assert.match(container.textContent ?? '', /¥3,677\.19/, 'A completed turn shows its own cost')
    await act(async () => { root.render(ambient('agents-anywhere-usage-reminder', { wide: true })) })
    assert.equal(container.textContent, '', 'A reminder with no upcoming switch renders nothing')

    await act(async () => { unmount!(); unmount = undefined })
    await ctx.fiber.dispose()
    assert.equal(listeners.size, 0, 'Client unload must unsubscribe from selection changes')
    assert.equal(selectionCalls().at(-1)?.current, null, 'Client unload must release its selected-session presence')
    assert.equal(entryCount, 0, 'Client unload must remove its sidebar entry')
    assert.equal(pluginEntries.size, 0, 'Client unload must remove its detail contributions')
    assert.equal(ambientEntries.size, 0, 'Client unload must remove its ambient session surfaces')
    assert.equal(ambientComponents.size, 0, 'Client unload must remove its ambient session components')
    assert.equal(dialog(), null, 'Client unload must remove an open dialog')
    assert.equal(container.hasAttribute('inert'), false, 'Client unload must restore the application root')
  } finally {
    if (unmount) await act(async () => unmount!())
    await ctx.fiber.dispose()
    hooks.deregister()
    dom.window.close()
    for (const key of Object.keys(globals)) {
      const descriptor = previous[key]
      if (descriptor) Object.defineProperty(globalThis, key, descriptor)
      else Reflect.deleteProperty(globalThis, key)
    }
  }
}
