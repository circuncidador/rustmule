import type { ReactNode } from 'react'
import { useQuery } from '@tanstack/react-query'
import {
  ArrowDownUp,
  ArrowDown,
  ArrowUp,
  FolderOpen,
  History,
  Menu,
  Network,
  ScrollText,
  Moon,
  Search,
  Server,
  Settings,
  ShieldAlert,
  ShieldCheck,
  ShieldQuestion,
  Sun,
  Upload,
  Wifi,
  WifiOff,
} from 'lucide-react'

import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu'
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip'
import { ConnectionControl } from '@/components/connection-control'
import { api, type KadState, type KadStatus } from '@/lib/api'
import { securityLevel, useSecurity } from '@/lib/security'
import { useLive } from '@/lib/events'
import { formatBytes, formatNumber } from '@/lib/format'
import type { Page } from '@/lib/router'
import { useTheme } from '@/lib/theme'
import { cn } from '@/lib/utils'

const NAV: { page: Page; label: string; icon: typeof Server }[] = [
  { page: 'servidores', label: 'Servidores', icon: Server },
  { page: 'kad', label: 'Kad', icon: Network },
  { page: 'buscar', label: 'Buscar', icon: Search },
  { page: 'transferencias', label: 'Transferencias', icon: ArrowDownUp },
  { page: 'historico', label: 'Histórico', icon: History },
  { page: 'subidas', label: 'Subidas', icon: Upload },
  { page: 'compartidos', label: 'Compartidos', icon: FolderOpen },
  { page: 'seguridad', label: 'Seguridad', icon: ShieldCheck },
  { page: 'registro', label: 'Registro', icon: ScrollText },
  { page: 'configuracion', label: 'Configuración', icon: Settings },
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
  const settings = useQuery({ queryKey: ['settings'], queryFn: api.settings })
  // The log window only exists while auditing is on (or while you are on it,
  // so switching auditing off does not yank the page away).
  const nav = NAV.filter((n) => n.page !== 'registro' || settings.data?.values.auditLog || page === 'registro')

  const counts: Partial<Record<Page, number>> = {
    transferencias: status?.downloads,
    compartidos: status?.sharedFiles,
  }

  return (
    <div className="flex h-svh overflow-hidden">
      <aside className="bg-sidebar text-sidebar-foreground border-sidebar-border hidden w-56 shrink-0 flex-col border-r md:flex">
        <div className="flex h-14 items-center gap-2.5 px-3">
          <img src="logo-head.png" alt="" className="size-10 shrink-0" width={40} height={40} />
          <div className="leading-tight">
            <div className="font-semibold">rustmule</div>
            <div className="text-muted-foreground text-xs">cliente eD2k</div>
          </div>
        </div>
        <nav className="flex flex-1 flex-col gap-1 p-2">
          {nav.map(({ page: p, label, icon: Icon }) => (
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
          {status?.version ? (
            <a
              href={`https://github.com/circuncidador/rustmule/releases/tag/v${status.version}`}
              target="_blank"
              rel="noreferrer"
              className="hover:text-foreground block tabular"
              title="Notas de esta versión"
            >
              rustmule v{status.version}
            </a>
          ) : null}
        </div>
      </aside>

      <div className="flex min-w-0 flex-1 flex-col">
        <header className="flex h-14 shrink-0 items-center gap-2 border-b px-2 sm:gap-3 sm:px-4">
          {/* Phones: one menu instead of the sidebar. */}
          <DropdownMenu>
            <DropdownMenuTrigger asChild>
              <Button variant="ghost" size="sm" className="shrink-0 gap-1.5 px-2 md:hidden" aria-label="Menú">
                <Menu />
                <img src="logo-head.png" alt="" className="size-6" width={24} height={24} />
                <span className="max-w-28 truncate">{NAV.find((n) => n.page === page)?.label}</span>
              </Button>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="start" className="w-56">
              {nav.map(({ page: p, label, icon: Icon }) => (
                <DropdownMenuItem
                  key={p}
                  onClick={() => onNavigate(p)}
                  className={cn(page === p && 'bg-accent font-medium')}
                >
                  <Icon /> <span className="flex-1">{label}</span>
                  {counts[p] ? <span className="text-muted-foreground tabular text-xs">{counts[p]}</span> : null}
                </DropdownMenuItem>
              ))}
              {status?.version ? (
                <div className="text-muted-foreground border-t px-2 pt-2 pb-1 text-xs">
                  Nick: {status.nickname} · v{status.version}
                </div>
              ) : null}
            </DropdownMenuContent>
          </DropdownMenu>
          <div className="min-w-0">
            <ConnectionControl />
          </div>
          <div className="ml-auto flex shrink-0 items-center gap-1 sm:gap-2">
            {status?.hashing ? (
              <Badge variant="secondary" className="hidden max-w-64 lg:inline-flex">
                <span className="truncate">
                  Hasheando {status.hashing.done + 1}/{status.hashing.total}: {status.hashing.file}
                </span>
              </Badge>
            ) : null}
            <SecurityBadge onClick={() => onNavigate('seguridad')} />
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

        <footer className="text-muted-foreground flex h-8 shrink-0 items-center gap-3 border-t px-2 text-xs sm:gap-4 sm:px-4">
          <StatusLine />
        </footer>
      </div>
    </div>
  )
}

function SecurityBadge({ onClick }: { onClick: () => void }) {
  const sec = useSecurity()
  const level = securityLevel(sec.data)
  const Icon = level === 'ok' ? ShieldCheck : level === 'bad' ? ShieldAlert : ShieldQuestion
  const text =
    level === 'ok'
      ? 'Protegido: túnel VPN activo y ofuscación obligatoria'
      : level === 'bad'
        ? 'Túnel VPN caído: todo el tráfico eD2k está bloqueado'
        : level === 'warn'
          ? 'Sin VPN obligatoria: tu IP real es visible'
          : 'Comprobando…'
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <Button
          variant="ghost"
          size="icon-sm"
          onClick={onClick}
          aria-label="Estado de seguridad"
          className={cn(
            level === 'ok' && 'text-success',
            level === 'warn' && 'text-warning',
            level === 'bad' && 'text-destructive',
          )}
        >
          <Icon />
        </Button>
      </TooltipTrigger>
      <TooltipContent>{text}</TooltipContent>
    </Tooltip>
  )
}

function StatusLine() {
  const { status } = useLive()
  const c = status?.connection
  const server =
    !c || c.state === 'disconnected' ? (
      <span>Desconectado</span>
    ) : c.state === 'connecting' ? (
      <span>Conectando a {c.serverId}…</span>
    ) : (
      <span className="truncate">
        {c.serverName ?? c.serverId} · {formatNumber(c.users)} usuarios · {formatNumber(c.files)} archivos
      </span>
    )
  return (
    <>
      {server}
      <span className="ml-auto flex shrink-0 items-center gap-3 sm:gap-4">
        <span className="hidden sm:inline">
          <KadLine kad={status?.kad} />
        </span>
        <Speeds down={status?.downloadSpeed ?? 0} up={status?.uploadSpeed ?? 0} />
        {c?.state === 'connected' ? (
          <span className="hidden lg:inline">
            {c.obfuscated ? 'Cifrado · ' : 'Sin cifrar · '}ID {c.clientId} ({c.lowId ? 'LowID' : 'HighID'})
          </span>
        ) : null}
      </span>
    </>
  )
}

const KAD_LABEL: Record<KadState, string> = {
  disabled: 'desactivado',
  noNodes: 'sin nodos',
  connecting: 'conectando',
  connected: 'conectado',
}

function KadLine({ kad }: { kad?: KadStatus }) {
  if (!kad) return null
  return (
    <span
      className={cn('flex items-center gap-1', kad.state === 'connected' && 'text-foreground')}
      title={`${kad.responsive} nodos activos de ${kad.contacts} conocidos`}
    >
      <Network className="size-3.5" /> Kad: {KAD_LABEL[kad.state]}
      {kad.state === 'connected' ? ` · ${formatNumber(kad.responsive)}` : ''}
    </span>
  )
}

function rate(bps: number): string {
  return bps > 0 ? `${formatBytes(bps)}/s` : '0 B/s'
}

function Speeds({ down, up }: { down: number; up: number }) {
  return (
    <span className="tabular flex items-center gap-3" aria-label="Velocidad de descarga y subida">
      <span className={cn('flex items-center gap-1', down > 0 && 'text-foreground')} title="Descarga total">
        <ArrowDown className="size-3.5" /> {rate(down)}
      </span>
      <span className={cn('flex items-center gap-1', up > 0 && 'text-foreground')} title="Subida total">
        <ArrowUp className="size-3.5" /> {rate(up)}
      </span>
    </span>
  )
}
