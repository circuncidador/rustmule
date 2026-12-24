import { useMutation, useQuery } from '@tanstack/react-query'
import { AlertTriangle, ArrowDownUp, Copy, MoreHorizontal, Pause, Play, Trash2 } from 'lucide-react'

import { EmptyState, PageHeader } from '@/components/page'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu'
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip'
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from '@/components/ui/table'
import { api, type DownloadInfo, type DownloadState } from '@/lib/api'
import { formatBytes, formatSpeed } from '@/lib/format'
import { copyText, toastError } from '@/lib/mutations'
import { cn } from '@/lib/utils'

const STATE_LABEL: Record<
  DownloadState,
  { label: string; variant: 'secondary' | 'outline' | 'success' | 'default' | 'destructive' }
> = {
  queued: { label: 'Esperando', variant: 'secondary' },
  downloading: { label: 'Descargando', variant: 'default' },
  paused: { label: 'Pausada', variant: 'outline' },
  complete: { label: 'Completa', variant: 'success' },
  error: { label: 'Error', variant: 'destructive' },
}

const PART_CLASS: Record<string, string> = {
  '0': 'bg-muted',
  '1': 'bg-primary/40',
  '2': 'bg-warning',
  '3': 'bg-primary',
}

/** eMule-style bar: one segment per 9.28 MB part. */
function PartsBar({ d }: { d: DownloadInfo }) {
  const parts = d.state === 'complete' ? '3' : d.parts || '0'
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <div className="flex h-2.5 w-full overflow-hidden rounded-sm" role="img" aria-label="Estado de las partes">
          {parts.split('').map((c, i) => (
            <div key={i} className={cn('h-full flex-1 border-r border-background last:border-r-0', PART_CLASS[c])} />
          ))}
        </div>
      </TooltipTrigger>
      <TooltipContent>
        {[...parts].filter((c) => c === '3').length}/{parts.length} partes verificadas (MD4)
      </TooltipContent>
    </Tooltip>
  )
}

export function TransfersPage() {
  const downloads = useQuery({ queryKey: ['downloads'], queryFn: api.downloads })
  const list = downloads.data ?? []
  const totalSize = list.reduce((s, d) => s + d.size, 0)
  const totalDone = list.reduce((s, d) => s + d.transferred, 0)
  const speed = list.reduce((s, d) => s + d.speed, 0)
  const connected = list.reduce((n, d) => n + d.activeSources, 0)

  return (
    <div className="space-y-6 p-4 md:p-6">
      <PageHeader
        title="Transferencias"
        description={
          list.length > 0
            ? `${list.length} archivos · ${formatBytes(totalDone)} de ${formatBytes(totalSize)} · ${formatSpeed(speed)} · ${connected} ${connected === 1 ? 'fuente conectada' : 'fuentes conectadas'}`
            : 'Cola de descargas.'
        }
      />

      <Card className="gap-0 py-0">
        {list.length === 0 ? (
          <EmptyState icon={ArrowDownUp} title="No hay descargas">
            Busca un archivo o pega un enlace ed2k en la página de búsqueda.
          </EmptyState>
        ) : (
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead className="pl-4">Nombre</TableHead>
                <TableHead className="text-right">Tamaño</TableHead>
                <TableHead className="w-56">Progreso</TableHead>
                <TableHead className="text-right">Velocidad</TableHead>
                <TableHead title="Conectadas / conocidas">Fuentes</TableHead>
                <TableHead>Estado</TableHead>
                <TableHead className="w-0 pr-4" />
              </TableRow>
            </TableHeader>
            <TableBody>
              {list.map((d) => (
                <DownloadRow key={d.hash} d={d} />
              ))}
            </TableBody>
          </Table>
        )}
      </Card>

      <div className="text-muted-foreground flex flex-wrap items-center gap-x-4 gap-y-1 text-xs">
        <span className="flex items-center gap-1.5">
          <span className="bg-primary inline-block size-2.5 rounded-sm" /> verificada
        </span>
        <span className="flex items-center gap-1.5">
          <span className="bg-warning inline-block size-2.5 rounded-sm" /> comprobando
        </span>
        <span className="flex items-center gap-1.5">
          <span className="bg-primary/40 inline-block size-2.5 rounded-sm" /> bajando
        </span>
        <span className="flex items-center gap-1.5">
          <span className="bg-muted inline-block size-2.5 rounded-sm border" /> pendiente
        </span>
        <span>Solo se aceptan conexiones cifradas. Cada parte se comprueba antes de darla por buena.</span>
      </div>
    </div>
  )
}

function DownloadRow({ d }: { d: DownloadInfo }) {
  const pause = useMutation({ mutationFn: () => api.pauseDownload(d.hash), onError: toastError })
  const resume = useMutation({ mutationFn: () => api.resumeDownload(d.hash), onError: toastError })
  const remove = useMutation({ mutationFn: () => api.removeDownload(d.hash), onError: toastError })
  const pct = d.size > 0 ? (d.transferred / d.size) * 100 : 0
  const st = STATE_LABEL[d.state]

  return (
    <TableRow>
      <TableCell className="max-w-[26rem] pl-4">
        <div className="truncate font-medium" title={d.name}>
          {d.fileName ?? d.name}
        </div>
        {d.error ? (
          <div className="text-destructive flex items-center gap-1 truncate text-xs" title={d.error}>
            <AlertTriangle className="size-3" /> {d.error}
          </div>
        ) : (
          <div className="text-muted-foreground font-mono text-[11px]">{d.hash}</div>
        )}
      </TableCell>
      <TableCell className="tabular text-right">{formatBytes(d.size)}</TableCell>
      <TableCell>
        <div className="flex items-center gap-2">
          <PartsBar d={d} />
          <span className="tabular text-muted-foreground w-12 text-right text-xs">
            {pct.toFixed(1)}%
          </span>
        </div>
      </TableCell>
      <TableCell className="tabular text-right">{formatSpeed(d.speed)}</TableCell>
      <TableCell>
        <Tooltip>
          <TooltipTrigger asChild>
            <div className="tabular flex items-baseline gap-1 text-sm whitespace-nowrap">
              <span className={cn('font-medium', d.activeSources > 0 ? 'text-success' : 'text-muted-foreground')}>
                {d.activeSources}
              </span>
              <span className="text-muted-foreground">/ {d.sources}</span>
              {d.queuedSources > 0 ? (
                <span className="text-muted-foreground text-xs">· {d.queuedSources} en cola</span>
              ) : null}
            </div>
          </TooltipTrigger>
          <TooltipContent>
            {d.activeSources} conectadas ahora · {d.queuedSources} te tienen en su cola · {d.sources} conocidas
          </TooltipContent>
        </Tooltip>
      </TableCell>
      <TableCell>
        <Badge variant={st.variant}>{st.label}</Badge>
      </TableCell>
      <TableCell className="pr-4">
        <div className="flex justify-end gap-1">
          {d.state === 'paused' ? (
            <Button size="icon-sm" variant="ghost" onClick={() => resume.mutate()} aria-label="Reanudar">
              <Play />
            </Button>
          ) : d.state === 'queued' || d.state === 'downloading' || d.state === 'error' ? (
            <Button size="icon-sm" variant="ghost" onClick={() => pause.mutate()} aria-label="Pausar">
              <Pause />
            </Button>
          ) : null}
          <DropdownMenu>
            <DropdownMenuTrigger asChild>
              <Button size="icon-sm" variant="ghost" aria-label="Más acciones">
                <MoreHorizontal />
              </Button>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end">
              <DropdownMenuItem onClick={() => copyText(d.link)}>
                <Copy /> Copiar enlace ed2k
              </DropdownMenuItem>
              <DropdownMenuSeparator />
              <DropdownMenuItem variant="destructive" onClick={() => remove.mutate()}>
                <Trash2 /> Cancelar descarga
              </DropdownMenuItem>
            </DropdownMenuContent>
          </DropdownMenu>
        </div>
      </TableCell>
    </TableRow>
  )
}
