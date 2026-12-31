import { ArrowDown, ArrowUpDown } from 'lucide-react'

import { TableHead } from '@/components/ui/table'
import type { SortState } from '@/lib/sort'
import { cn } from '@/lib/utils'

/** A column header that sorts the table when clicked. */
export function SortableHead<K extends string>({
  column,
  sort,
  onSort,
  className,
  align = 'left',
  children,
}: {
  column: K
  sort: SortState<K> | null
  onSort: (column: K) => void
  className?: string
  align?: 'left' | 'right'
  children: React.ReactNode
}) {
  const active = sort?.key === column
  return (
    <TableHead
      className={className}
      aria-sort={active ? (sort?.desc ? 'descending' : 'ascending') : 'none'}
    >
      <button
        type="button"
        className={cn(
          'hover:text-foreground group inline-flex items-center gap-1 whitespace-nowrap',
          align === 'right' && 'w-full flex-row-reverse',
          active && 'text-foreground',
        )}
        onClick={() => onSort(column)}
        title="Ordenar por esta columna"
      >
        {children}
        {active ? (
          <ArrowDown className={cn('size-3 transition-transform', !sort?.desc && 'rotate-180')} />
        ) : (
          <ArrowUpDown className="size-3 opacity-0 transition-opacity group-hover:opacity-50" />
        )}
      </button>
    </TableHead>
  )
}
