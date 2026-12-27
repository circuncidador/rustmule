import { useEffect, useRef, type ReactNode } from 'react'

import type { Selection } from '@/lib/selection'
import { cn } from '@/lib/utils'

/** A checkbox that can show the "some selected" state. */
export function Checkbox({
  checked,
  indeterminate = false,
  onChange,
  label,
  className,
}: {
  checked: boolean
  indeterminate?: boolean
  onChange: () => void
  label: string
  className?: string
}) {
  const ref = useRef<HTMLInputElement>(null)
  useEffect(() => {
    if (ref.current) ref.current.indeterminate = indeterminate
  }, [indeterminate])
  return (
    <input
      ref={ref}
      type="checkbox"
      checked={checked}
      onChange={onChange}
      aria-label={label}
      className={cn('accent-primary size-4 cursor-pointer align-middle', className)}
    />
  )
}

/** Header checkbox for a selectable table. */
export function SelectAll({ sel, label = 'Seleccionar todo' }: { sel: Selection; label?: string }) {
  return <Checkbox checked={sel.all} indeterminate={sel.some} onChange={sel.toggleAll} label={label} />
}

/** Bar with the bulk actions, shown while something is selected. */
export function BulkBar({ sel, children }: { sel: Selection; children: ReactNode }) {
  if (sel.count === 0) return null
  return (
    <div className="bg-muted/60 flex flex-wrap items-center gap-2 border-b px-4 py-2 text-sm">
      <span className="font-medium">
        {sel.count} {sel.count === 1 ? 'seleccionado' : 'seleccionados'}
      </span>
      <button type="button" onClick={sel.clear} className="text-muted-foreground hover:text-foreground text-xs underline">
        Quitar selección
      </button>
      <div className="ml-auto flex flex-wrap items-center gap-2">{children}</div>
    </div>
  )
}
