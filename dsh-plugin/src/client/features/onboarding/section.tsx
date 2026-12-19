import { translateMessage, type Translate } from '../../locales.js'
import { useId, useState } from 'react'
import { Button, Input, StateDot, type StateDotState } from '@deepseek-ai/dsh-client-ui-primitives'
import { Server } from 'lucide-react'
import clsx from 'clsx'
import type { OnboardingHostApi } from '../../../contracts/index.js'
import type { OnboardingState } from './state.js'
import css from './section.module.css'

export function OnboardingSection({ t, host, state: panel }: { t: Translate; host: OnboardingHostApi; state: OnboardingState }) {
  const { snapshot, busy, run, refresh, clearError } = panel
  const error = panel.error ?? panel.readError
  const [link, setLink] = useState<string | null>(null)
  const [serverUrl, setServerUrl] = useState(snapshot?.settings.apiBaseUrl ?? '')
  const formId = useId()
  const errorId = useId()
  const connecting = snapshot?.stage === 'authorizing' || snapshot?.stage === 'starting' || snapshot?.stage === 'pairing'
  const failed = Boolean(error || snapshot?.stage === 'error')
  const state: StateDotState = failed ? 'error' : !snapshot || busy || connecting ? 'ongoing' : snapshot.stage === 'ready' ? 'done' : 'warning'
  const statusMessage = error
    ?? (snapshot?.account && snapshot.stage === 'ready' ? t('已登录为 {name}', { name: snapshot.account.displayName })
      : snapshot?.stage === 'authorizing' ? t('已打开登录页面，完成登录后将自动返回。')
        : connecting || snapshot?.stage === 'error' ? snapshot?.message : null)

  const begin = () => {
    const url = serverUrl.trim()
    if (!url || busy) return
    void run(async () => {
      setLink(null)
      const result = await host.begin({ serverUrl: url })
      setLink(result.url)
      window.open(result.url, '_blank', 'noopener,noreferrer')
    })
  }

  return <section className={css.section} aria-busy={busy}>
    <form id={formId} className={css.form} onSubmit={(event) => { event.preventDefault(); begin() }}>
      <div className={css.fields}>
        <label className={css.field} htmlFor={`${formId}-url`}>{t('连接到你自己的 Agents Anywhere 服务实例')}</label>
        <Input
          id={`${formId}-url`}
          className={clsx(css.input)}
          icon={<Server size={16} aria-hidden="true" />}
          type="text"
          inputMode="url"
          autoComplete="url"
          autoCapitalize="none"
          autoCorrect="off"
          spellCheck={false}
          required
          disabled={busy}
          value={serverUrl}
          onChange={(event) => { setServerUrl(event.target.value); clearError() }}
          placeholder={t('输入服务器地址，例如 https://your-server.com')}
          aria-invalid={Boolean(error)}
          aria-describedby={error ? errorId : undefined}
        />
        <Button
          variant="primary"
          className={css.loginButton}
          type="submit"
          icon={busy ? <StateDot state="ongoing" /> : null}
          disabled={busy || !serverUrl.trim()}
        >{busy ? t('正在连接…') : t('连接服务器')}</Button>
      </div>
    </form>
    {statusMessage ? <p id={errorId} className={clsx(css.status, failed && css.error)} role={failed ? 'alert' : 'status'}>
      <StateDot state={state} className={css.stateDot} />
      <span>{translateMessage(t, statusMessage)}</span>
    </p> : null}
    {link ? <p className={css.hint}><a className={css.link} href={link} target="_blank" rel="noreferrer">{t('浏览器没有打开？点击继续')}</a></p> : null}
    {connecting ? <Button variant="ghost" className={css.secondaryButton} disabled={busy} onClick={() => void run(async () => { await host.cancel(); setLink(null) })}>{t('取消本次连接')}</Button> : null}
    {failed ? <Button variant="outline" className={css.secondaryButton} disabled={busy} onClick={() => void run(refresh)}>{t('重新检查')}</Button> : null}
  </section>
}
