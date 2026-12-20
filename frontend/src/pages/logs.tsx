import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { ArrowDownToLine, Download, Eraser, Pause, Play, ScrollText, Search, Settings } from 'lucide-react'

import { EmptyState, PageHeader } from '@/components/page'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import { Input } from '@/components/ui/input'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
import { api, type LogEntry, type LogLevel } from '@/lib/api'
import { LOG_EVENT, LOG_RESYNC_EVENT, useLive } from '@/lib/events'
import { cn } from '@/lib/utils'

/** Lines kept in the browser; matches the server's ring buffer. */
const MAX_LINES = 3000

type LevelFilter = 'all' | 'info' | 'warn' | 'error'

const RANK: Record<LogLevel, number> = { error: 0, warn: 1, info: 2, debug: 3, trace: 4 }
const FILTER_MAX: Record<LevelFilter, number> = { error: 0, warn: 1, info: 2, all: 4 }

const LEVEL_STYLE: Record<LogLevel, string> = {
  error: 'text-destructive',
  warn: 'text-warning',
  info: 'text-sky-600 dark:text-sky-400',
  debug: 'text-muted-foreground',
  trace: 'text-muted-foreground',
}

function merge(current: LogEntry[], incoming: LogEntry[]): LogEntry[] {
  const last = current.at(-1)?.id ?? 0
  const fresh = incoming.filter((e) => e.id > last)
  if (fresh.length === 0) return current
  const all = current.concat(fresh)
  return all.length > MAX_LINES ? all.slice(all.length - MAX_LINES) : all
}

function time(ts: number): string {
  const d = new Date(ts)
  const pad = (n: number, w = 2) => String(n).padStart(w, '0')
  return `${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}.${pad(d.getMilliseconds(), 3)}`
}

/** `rustmule_core::server_conn` → `server_conn`. */
function shortTarget(t: string): string {
  return t.split('::').at(-1) ?? t
}

export function LogsPage() {
  const settings = useQuery({ queryKey: ['settings'], queryFn: api.settings })
  const enabled = settings.data?.values.auditLog ?? false

  const [lines, setLines] = useState<LogEntry[]>([])
  const [paused, setPaused] = useState(false)
  const [pending, setPending] = useState<LogEntry[]>([])
  const [filter, setFilter] = useState<LevelFilter>('all')
  const [query, setQuery] = useState('')
  const [follow, setFollow] = useState(true)
  const [clearedAt, setClearedAt] = useState(0)
  const pausedRef = useRef(paused)
  const linesRef = useRef(lines)
  useEffect(() => {
    pausedRef.current = paused
    linesRef.current = lines
  }, [paused, lines])
  const scroller = useRef<HTMLDivElement>(null)
  const { online } = useLive()

  const backfill = useCallback(() => {
    const after = linesRef.current.at(-1)?.id ?? 0
    api
      .logs(after)
      .then((page) => setLines((cur) => merge(cur, page.entries)))
      .catch(() => {})
  }, [])

  // Initial load, and again whenever auditing comes on or the socket reconnects.
  useEffect(() => {
    if (enabled && online) backfill()
  }, [enabled, online, backfill])

  useEffect(() => {
    const onLine = (ev: Event) => {
      const entry = (ev as CustomEvent<LogEntry>).detail
      if (pausedRef.current) setPending((p) => (p.length >= MAX_LINES ? p : [...p, entry]))
      else setLines((cur) => merge(cur, [entry]))
    }
    const onResync = () => backfill()
    window.addEventListener(LOG_EVENT, onLine)
    window.addEventListener(LOG_RESYNC_EVENT, onResync)
    return () => {
      window.removeEventListener(LOG_EVENT, onLine)
      window.removeEventListener(LOG_RESYNC_EVENT, onResync)
    }
  }, [backfill])

  const resume = () => {
    setLines((cur) => merge(cur, pending))
    setPending([])
    setPaused(false)
  }

  const visible = useMemo(() => {
    const max = FILTER_MAX[filter]
    const q = query.trim().toLowerCase()
    return lines.filter(
      (e) =>
        e.id > clearedAt &&
        RANK[e.level] <= max &&
        (!q || e.message.toLowerCase().includes(q) || e.target.toLowerCase().includes(q)),
    )
  }, [lines, filter, query, clearedAt])

  const counts = useMemo(() => {
    let errors = 0
    let warns = 0
    for (const e of lines) {
      if (e.id <= clearedAt) continue
      if (e.level === 'error') errors++
      else if (e.level === 'warn') warns++
    }
    return { errors, warns }
  }, [lines, clearedAt])

  // Stick to the bottom while following.
  useEffect(() => {
    const el = scroller.current
    if (el && follow) el.scrollTop = el.scrollHeight
  }, [visible, follow])

  const onScroll = () => {
    const el = scroller.current
    if (!el) return
    const atBottom = el.scrollHeight - el.scrollTop - el.clientHeight < 24
    if (atBottom !== follow) setFollow(atBottom)
  }

  if (settings.isSuccess && !enabled) {
    return (
      <div className="space-y-6 p-4 md:p-6">
        <PageHeader title="Registro" />
        <Card>
          <EmptyState icon={ScrollText} title="La auditoría está apagada">
            <p>
              Actívala en Configuración → Auditoría para ver aquí, en vivo, las conexiones, errores y bloqueos de
              rustmule.
            </p>
            <Button className="mt-4" variant="outline" onClick={() => (window.location.hash = '/configuracion')}>
              <Settings /> Ir a Configuración
            </Button>
          </EmptyState>
        </Card>
      </div>
    )
  }

  return (
    <div className="flex h-full flex-col gap-4 p-4 md:p-6">
      <PageHeader
        title="Registro"
        description={
          <>
            Auditoría en vivo{settings.data?.values.auditVerbose ? ' con detalle de protocolo' : ''}. También se
            guarda en <code className="text-xs">audit.log</code>.
          </>
        }
        actions={
          <>
            {counts.errors ? <Badge variant="destructive">{counts.errors} {counts.errors === 1 ? 'error' : 'errores'}</Badge> : null}
            {counts.warns ? <Badge variant="warning">{counts.warns} {counts.warns === 1 ? 'aviso' : 'avisos'}</Badge> : null}
            <Button variant="outline" size="sm" asChild>
              <a href={api.logsDownloadUrl()} download>
                <Download /> Descargar
              </a>
            </Button>
          </>
        }
      />

      <div className="flex flex-wrap items-center gap-2">
        <div className="relative w-full max-w-xs">
          <Search className="text-muted-foreground absolute top-1/2 left-2.5 size-4 -translate-y-1/2" />
          <Input
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="Filtrar texto, IP, módulo…"
            className="pl-8"
            aria-label="Filtrar registro"
          />
        </div>
        <Select value={filter} onValueChange={(v) => setFilter(v as LevelFilter)}>
          <SelectTrigger className="w-44" aria-label="Nivel">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            <SelectItem value="all">Todos los niveles</SelectItem>
            <SelectItem value="info">Info y superiores</SelectItem>
            <SelectItem value="warn">Avisos y errores</SelectItem>
            <SelectItem value="error">Solo errores</SelectItem>
          </SelectContent>
        </Select>
        <div className="ml-auto flex items-center gap-2">
          {paused ? (
            <Button size="sm" onClick={resume}>
              <Play /> Reanudar{pending.length ? ` (${pending.length} nuevas)` : ''}
            </Button>
          ) : (
            <Button size="sm" variant="outline" onClick={() => setPaused(true)}>
              <Pause /> Pausar
            </Button>
          )}
          <Button
            size="sm"
            variant="ghost"
            onClick={() => setClearedAt(lines.at(-1)?.id ?? 0)}
            title="Limpia la vista; el archivo no se toca"
          >
            <Eraser /> Limpiar vista
          </Button>
        </div>
      </div>

      <Card className="relative min-h-80 flex-1 gap-0 overflow-hidden py-0">
        <div
          ref={scroller}
          onScroll={onScroll}
          className="h-full overflow-auto bg-zinc-50 p-3 font-mono text-xs leading-5 dark:bg-zinc-950"
          role="log"
          aria-live="off"
        >
          {visible.length === 0 ? (
            <div className="text-muted-foreground p-6 text-center font-sans text-sm">
              {lines.length === 0 ? 'Esperando actividad…' : 'Nada coincide con el filtro.'}
            </div>
          ) : (
            visible.map((e) => (
              <div key={e.id} className="hover:bg-muted/60 flex gap-3 rounded px-1 whitespace-pre-wrap">
                <span className="text-muted-foreground shrink-0 tabular-nums">{time(e.ts)}</span>
                <span className={cn('w-11 shrink-0 font-semibold uppercase', LEVEL_STYLE[e.level])}>
                  {e.level}
                </span>
                <span className="text-muted-foreground hidden w-28 shrink-0 truncate lg:inline" title={e.target}>
                  {shortTarget(e.target)}
                </span>
                <span className="min-w-0 break-words">{e.message}</span>
              </div>
            ))
          )}
        </div>
        {!follow && visible.length > 0 ? (
          <Button
            size="sm"
            variant="secondary"
            className="absolute right-4 bottom-4 shadow"
            onClick={() => setFollow(true)}
          >
            <ArrowDownToLine /> Ir al final
          </Button>
        ) : null}
      </Card>
    </div>
  )
}
