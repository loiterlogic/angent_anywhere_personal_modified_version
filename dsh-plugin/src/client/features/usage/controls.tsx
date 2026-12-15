import { useId } from 'react'
import type { KeyboardEvent, ReactNode } from 'react'
import { SegmentedTabs, type SegmentedTab } from '@deepseek-ai/dsh-client-ui-primitives'
import { Choice } from '../../components/choice.js'
import { cx } from './ui.js'
import css from './usage.module.css'

/**
 * The section's tab bar. SegmentedTabs draws the equal-width tabs with arrow-key
 * selection; the panels stay here so each one keeps its own scroll position.
 */
export function UsageTabs<Value extends string>({ items, value, onChange, label }: {
  items: readonly { value: Value, label: string }[]
  value: Value
  onChange: (value: Value) => void
  label: string
}): ReactNode {
  const id = useId()
  return <SegmentedTabs<Value> className={cx(css.tabs)} label={label} value={value} onChange={onChange} size="sm"
    items={items.map(item => ({ value: item.value, label: item.label, id: `${id}-${item.value}`, panelId: `${id}-panel` })) as [SegmentedTab<Value>, ...SegmentedTab<Value>[]]} />
}

/** One row of a settings list: a label, an optional one-line explanation, and one control. */
export function SettingRow({ label, desc, control, onKeyDown }: {
  label: string
  desc?: string
  control: ReactNode
  onKeyDown?: (event: KeyboardEvent<HTMLDivElement>) => void
}) {
  const id = useId()
  return <div className={css.switchRow} onKeyDown={onKeyDown}>
    <span>
      <span className={css.switchText} id={id}>{label}</span>
      {desc === undefined ? null : <span className={css.switchDesc}>{desc}</span>}
    </span>
    {control}
  </div>
}

export { Choice }
