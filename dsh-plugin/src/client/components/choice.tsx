import { useState } from 'react'
import { Button, Menu } from '@deepseek-ai/dsh-client-ui-primitives'
import { ChevronDown } from 'lucide-react'

/** The host's dropdown, used everywhere a setting picks one value from a list. */
export function Choice({ label, value, options, disabled, onChange }: {
  label: string
  value: string
  options: { id: string; label: string }[]
  disabled: boolean
  onChange: (id: string) => void
}) {
  const [open, setOpen] = useState(false)
  return <Menu open={open && !disabled} items={options} selectedId={value} align="end"
    onClose={() => { setOpen(false) }} onSelect={id => { onChange(id); setOpen(false) }}
    anchor={<Button variant="outline" aria-label={label} aria-haspopup="menu" aria-expanded={open && !disabled}
      disabled={disabled} onClick={() => { setOpen(value => !value) }}>
      {options.find(option => option.id === value)?.label ?? value}<ChevronDown size={14} />
    </Button>} />
}
