import { en, zh, LOCALE_NS, type Translate } from './locales.js'
import type { Context } from '@deepseek-ai/cordis'
import { createHostApi, type HostRpc } from './api/host.js'
import { ConnectionEntry } from './features/onboarding/entry.js'
import { reportSelection } from './selection.js'
import { registerPluginSettings, type PluginSettingsSlots } from './plugin-settings.js'
import { UsageSection } from './features/usage/section.js'
import { ComposerCost, PeakReminder, SidebarUsage, TurnCost } from './features/usage/ambient.js'

export const inject = ['slots', 'connection', 'locale']

// Structural faces keep this connection client independent of Agent and
// Session services. Verified against the rc.2 sidebar.footer.action and locale contracts.
interface SidebarServices {
  locale: {
    register(namespace: string, dictionaries: { zh: typeof zh; en: typeof en }): () => void
    bind(namespace: string): Translate
  }
  connection: { rpc: HostRpc }
  slots: PluginSettingsSlots
}

export function apply(ctx: Context): void {
  const services = ctx as Context & SidebarServices
  ctx.effect(() => services.locale.register(LOCALE_NS, { zh, en }), 'agentsAnywhereOnboarding.locale')
  const t = services.locale.bind(LOCALE_NS)
  const host = createHostApi(services.connection.rpc)
  reportSelection(ctx, services.connection.rpc)
  ctx.effect(() => registerPluginSettings(services.slots, host), 'agentsAnywhereOnboarding.plugin-settings')
  // One usage entry: settings → 用量与费用. The ambient surfaces below share it.
  ctx.effect(() => services.slots.inject('settings.section', () => services.slots.register({
    name: 'settings.section', id: 'agents-anywhere-usage', order: 32, locale: LOCALE_NS,
    label: () => t('用量与费用'), inject: () => ({ host }),
  }, UsageSection)), 'agentsAnywhereOnboarding.usage-section')
  ctx.effect(() => services.slots.inject('conversation.composer.dock', () => services.slots.register({
    name: 'conversation.composer.dock', id: 'agents-anywhere-usage-composer', order: 6, locale: LOCALE_NS, inject: () => ({ host }),
  }, ComposerCost)), 'agentsAnywhereOnboarding.usage-composer')
  ctx.effect(() => services.slots.inject('conversation.chat.turnTail', () => services.slots.register({
    name: 'conversation.chat.turnTail', id: 'agents-anywhere-usage-turn', order: 11, locale: LOCALE_NS,
    inject: () => ({ host }),
  }, TurnCost)), 'agentsAnywhereOnboarding.usage-turn')
  // The foot is a row beside the Settings trigger, so usage contributes one
  // compact readout: the first enabled widget, with the detail behind a click.
  // The reminder renders a host banner and therefore contributes no row.
  ctx.effect(() => services.slots.inject('sidebar.footer.action', () => services.slots.register({
    name: 'sidebar.footer.action', id: 'agents-anywhere-usage-footer', order: 27, locale: LOCALE_NS,
    label: () => t('今日用量'), inject: () => ({ host }),
  }, SidebarUsage)), 'agentsAnywhereOnboarding.usage-footer')
  ctx.effect(() => services.slots.inject('sidebar.footer.action', () => services.slots.register({
    name: 'sidebar.footer.action', id: 'agents-anywhere-usage-reminder', order: 30, locale: LOCALE_NS, inject: () => ({ host }),
  }, PeakReminder)), 'agentsAnywhereOnboarding.usage-reminder')
  ctx.effect(() => services.slots.inject('sidebar.footer.action', () => services.slots.register({
    name: 'sidebar.footer.action', id: 'agents-anywhere-next', order: 26,
    locale: LOCALE_NS, label: () => t('远程控制'), inject: () => ({ host }),
  }, ConnectionEntry)), 'agentsAnywhereOnboarding.sidebar')
}
