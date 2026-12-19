import type { ReactNode } from 'react'
import { ArrowDownUp, FolderOpen, Moon, Search, Server, Sun, Wifi, WifiOff } from 'lucide-react'

import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip'
import { ConnectionControl } from '@/components/connection-control'
import { useLive } from '@/lib/events'
import { formatNumber } from '@/lib/format'
import type { Page } from '@/lib/router'
import { useTheme } from '@/lib/theme'
import { cn } from '@/lib/utils'

const NAV: { page: Page; label: string; icon: typeof Server }[] = [
  { page: 'servidores', label: 'Servidores', icon: Server },
  { page: 'buscar', label: 'Buscar', icon: Search },
  { page: 'transferencias', label: 'Transferencias', icon: ArrowDownUp },
  { page: 'compartidos', label: 'Compartidos', icon: FolderOpen },
]

export function AppShell({
  page,
  onNavigate,
  children,
}: {
  page: Page
  onNavigate: (p: Page) => void
  children: ReactNode
}) {
  const { status, online } = useLive()
  const { theme, toggle } = useTheme()

  const counts: Partial<Record<Page, number>> = {
    transferencias: status?.downloads,
    compartidos: status?.sharedFiles,
  }

  return (
    <div className="flex h-svh overflow-hidden">
      <aside className="bg-sidebar text-sidebar-foreground border-sidebar-border hidden w-56 shrink-0 flex-col border-r md:flex">
        <div className="flex h-14 items-center gap-2 px-4">
          <div className="bg-primary text-primary-foreground grid size-8 place-items-center rounded-lg font-bold">
            m
          </div>
          <div className="leading-tight">
            <div className="font-semibold">rustmule</div>
            <div className="text-muted-foreground text-xs">cliente eD2k</div>
          </div>
        </div>
        <nav className="flex flex-1 flex-col gap-1 p-2">
          {NAV.map(({ page: p, label, icon: Icon }) => (
            <button
              key={p}
              type="button"
              onClick={() => onNavigate(p)}
              className={cn(
                'hover:bg-sidebar-accent/60 flex items-center gap-3 rounded-md px-3 py-2 text-sm transition-colors',
                page === p && 'bg-sidebar-accent text-sidebar-accent-foreground font-medium',
              )}
            >
              <Icon className="size-4" />
              <span className="flex-1 text-left">{label}</span>
              {counts[p] ? (
                <span className="text-muted-foreground tabular text-xs">{counts[p]}</span>
              ) : null}
            </button>
          ))}
        </nav>
        <div className="text-muted-foreground border-sidebar-border space-y-1 border-t p-4 text-xs">
          <div className="truncate">
            Nick: <span className="text-foreground">{status?.nickname ?? '—'}</span>
          </div>
          <div>
            Puerto TCP: <span className="text-foreground tabular">{status?.tcpPort ?? '—'}</span>
          </div>
        </div>
      </aside>

      <div className="flex min-w-0 flex-1 flex-col">
        <header className="flex h-14 shrink-0 items-center gap-3 border-b px-4">
          <nav className="flex gap-1 md:hidden">
            {NAV.map(({ page: p, label, icon: Icon }) => (
              <Button
                key={p}
                size="icon-sm"
                variant={page === p ? 'secondary' : 'ghost'}
                onClick={() => onNavigate(p)}
                aria-label={label}
              >
                <Icon />
              </Button>
            ))}
          </nav>
          <ConnectionControl />
          <div className="ml-auto flex items-center gap-2">
            {status?.hashing ? (
              <Badge variant="secondary" className="hidden max-w-64 lg:inline-flex">
                <span className="truncate">
                  Hasheando {status.hashing.done + 1}/{status.hashing.total}: {status.hashing.file}
                </span>
              </Badge>
            ) : null}
            <Tooltip>
              <TooltipTrigger asChild>
                <span
                  className={cn(
                    'flex items-center gap-1 text-xs',
                    online ? 'text-muted-foreground' : 'text-destructive',
                  )}
                >
                  {online ? <Wifi className="size-4" /> : <WifiOff className="size-4" />}
                </span>
              </TooltipTrigger>
              <TooltipContent>
                {online ? 'Conectado al backend' : 'Sin conexión con el backend; reintentando…'}
              </TooltipContent>
            </Tooltip>
            <Button variant="ghost" size="icon-sm" onClick={toggle} aria-label="Cambiar tema">
              {theme === 'dark' ? <Sun /> : <Moon />}
            </Button>
          </div>
        </header>

        <main className="min-h-0 flex-1 overflow-y-auto">{children}</main>

        <footer className="text-muted-foreground flex h-8 shrink-0 items-center gap-4 border-t px-4 text-xs">
          <StatusLine />
        </footer>
      </div>
    </div>
  )
}

function StatusLine() {
  const { status } = useLive()
  const c = status?.connection
  if (!c || c.state === 'disconnected') return <span>Desconectado</span>
  if (c.state === 'connecting') return <span>Conectando a {c.serverId}…</span>
  return (
    <>
      <span>
        {c.serverName ?? c.serverId} · {formatNumber(c.users)} usuarios ·{' '}
        {formatNumber(c.files)} archivos
      </span>
      <span className="ml-auto">
        ID {c.clientId} ({c.lowId ? 'LowID' : 'HighID'})
      </span>
    </>
  )
}
