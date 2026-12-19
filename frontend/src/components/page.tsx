import type { ReactNode } from 'react'
import type { LucideIcon } from 'lucide-react'

import { cn } from '@/lib/utils'

export function PageHeader({
  title,
  description,
  actions,
}: {
  title: string
  description?: ReactNode
  actions?: ReactNode
}) {
  return (
    <div className="flex flex-wrap items-end justify-between gap-3">
      <div>
        <h1 className="text-xl font-semibold tracking-tight">{title}</h1>
        {description ? <p className="text-muted-foreground mt-1 text-sm">{description}</p> : null}
      </div>
      {actions ? <div className="flex flex-wrap items-center gap-2">{actions}</div> : null}
    </div>
  )
}

export function EmptyState({
  icon: Icon,
  title,
  children,
  className,
}: {
  icon: LucideIcon
  title: string
  children?: ReactNode
  className?: string
}) {
  return (
    <div
      className={cn(
        'text-muted-foreground flex flex-col items-center justify-center gap-2 px-6 py-14 text-center',
        className,
      )}
    >
      <Icon className="size-8 opacity-40" />
      <div className="text-foreground font-medium">{title}</div>
      {children ? <div className="max-w-md text-sm">{children}</div> : null}
    </div>
  )
}

export function SourcesBar({ sources, complete }: { sources: number; complete?: number }) {
  // Log scale: 1 source is a sliver, 100+ fills the bar.
  const pct = Math.min(100, (Math.log10(sources + 1) / 2) * 100)
  const tone =
    sources >= 20 ? 'bg-success' : sources >= 5 ? 'bg-primary' : sources > 0 ? 'bg-warning' : 'bg-muted'
  return (
    <div className="flex items-center gap-2">
      <div className="bg-muted h-1.5 w-16 overflow-hidden rounded-full">
        <div className={cn('h-full rounded-full', tone)} style={{ width: `${pct}%` }} />
      </div>
      <span className="tabular w-14 text-xs">
        {sources}
        {complete ? <span className="text-muted-foreground"> ({complete})</span> : null}
      </span>
    </div>
  )
}
