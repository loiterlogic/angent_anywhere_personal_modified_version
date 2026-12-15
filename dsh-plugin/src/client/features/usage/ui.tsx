import type { ReactNode } from 'react'
import css from './usage.module.css'

/** Join CSS-module classes for a component that types className as a plain string. */
export function cx(...parts: (string | false | null | undefined)[]): string {
  return parts.filter((part): part is string => typeof part === 'string' && part !== '').join(' ')
}

/** A titled block: the only container a usage view uses, so groups read as a list, not as boxes. */
export function Group({ title, aside, children }: { title: string; aside?: ReactNode | undefined; children: ReactNode }) {
  return <section className={css.group}>
    <header className={css.groupHead}>
      <h3 className={css.groupTitle}>{title}</h3>
      {aside === undefined ? null : <div className={css.groupAside}>{aside}</div>}
    </header>
    {children}
  </section>
}

/** One label/value pair inside a dialog's summary strip. */
export function Kpi({ label, value, quiet = false }: { label: string; value: string; quiet?: boolean }) {
  return <div className={quiet ? `${css.dialogKpi} ${css.quiet}` : css.dialogKpi}><span>{label}</span><b>{value}</b></div>
}
