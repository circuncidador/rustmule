import { useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import {
  AlertTriangle,
  ArrowDownUp,
  BrushCleaning,
  Copy,
  Download,
  ExternalLink,
  FolderOpen,
  MoreHorizontal,
  Pause,
  Play,
  Trash2,
  X,
} from 'lucide-react'
import { toast } from 'sonner'

import { CommentButton, CommentsDialog, type CommentTarget } from '@/components/comments'
import { ProgramWarning } from '@/components/open-file'
import { onRowDoubleClick, useFileOpener, type FileOpener } from '@/lib/open-file'
import { BulkBar, Checkbox, SelectAll } from '@/components/selection'
import { forEach, useSelection, type Selection } from '@/lib/selection'

import { SortableHead } from '@/components/sortable-head'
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
import { useSort } from '@/lib/sort'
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

/** What has arrived of a part: downloading, waiting for its hash check, or
 *  verified. */
const FILL_CLASS: Record<string, string> = {
  '0': 'bg-primary/70',
  '1': 'bg-primary/70',
  '2': 'bg-warning',
  '3': 'bg-primary',
}

/** eMule-style bar: one segment per 9.28 MB part, each filling as its data
 *  arrives (not only once the whole part is verified). */
function PartsBar({ d }: { d: DownloadInfo }) {
  const complete = d.state === 'complete'
  const parts = complete ? '3' : d.parts || '0'
  const fill = (i: number, c: string) => {
    if (complete || c === '3') return 100
    const f = d.partFill?.[i]
    if (f !== undefined) return f
    // No per-part data (older server): the file's progress for one part.
    return c === '2' ? 100 : parts.length === 1 && d.size > 0 ? (d.transferred / d.size) * 100 : 0
  }
  const verified = [...parts].filter((c) => c === '3').length
  const checking = [...parts].filter((c) => c === '2').length
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <div className="bg-muted flex h-2.5 w-full overflow-hidden rounded-sm" role="img" aria-label="Estado de las partes">
          {parts.split('').map((c, i) => (
            <div key={i} className="border-background relative h-full flex-1 border-r last:border-r-0">
              <div
                className={cn('absolute inset-y-0 left-0 transition-[width] duration-500', FILL_CLASS[c] ?? 'bg-primary/70')}
                style={{ width: `${fill(i, c)}%` }}
              />
            </div>
          ))}
        </div>
      </TooltipTrigger>
      <TooltipContent>
        {verified}/{parts.length} partes verificadas (MD4)
        {checking > 0 ? ` · ${checking} comprobándose` : ''}
      </TooltipContent>
    </Tooltip>
  )
}

const byHash = (d: DownloadInfo) => d.hash

export function TransfersPage() {
  const queryClient = useQueryClient()
  const downloads = useQuery({ queryKey: ['downloads'], queryFn: api.downloads })
  const list = downloads.data ?? []
  const sel = useSelection(list, byHash)
  const { sorted, sort, toggle } = useSort(
    'transferencias',
    list,
    {
      name: (d) => d.name,
      size: (d) => d.size,
      progress: (d) => (d.size > 0 ? d.transferred / d.size : 0),
      speed: (d) => d.speed,
      sources: (d) => d.activeSources * 100000 + d.sources,
      state: (d) => STATE_LABEL[d.state].label,
    },
    null,
  )
  const opener = useFileOpener()
  const [commentsFor, setCommentsFor] = useState<CommentTarget | null>(null)
  const completed = list.filter((d) => d.state === 'complete').length
  const refresh = () => void queryClient.invalidateQueries({ queryKey: ['downloads'] })

  const clear = useMutation({
    mutationFn: api.clearCompleted,
    onSuccess: (r) => {
      toast.success(
        r.removed === 1
          ? '1 descarga completada quitada de la lista (el archivo sigue en incoming)'
          : `${r.removed} descargas completadas quitadas de la lista (los archivos siguen en incoming)`,
      )
      refresh()
    },
    onError: toastError,
  })
  const bulk = useMutation({
    mutationFn: async (action: 'pause' | 'resume' | 'remove') => {
      const items = sel.items.filter((d) =>
        action === 'pause'
          ? d.state === 'queued' || d.state === 'downloading' || d.state === 'error'
          : action === 'resume'
            ? d.state === 'paused'
            : true,
      )
      const fn = action === 'pause' ? api.pauseDownload : action === 'resume' ? api.resumeDownload : api.removeDownload
      return forEach(items, (d) => fn(d.hash))
    },
    onSuccess: (r) => {
      if (r.failed > 0) toastError(r.error)
      sel.clear()
      refresh()
    },
    onError: toastError,
  })
  const selectedComplete = sel.items.filter((d) => d.state === 'complete').length
  const selectedActive = sel.count - selectedComplete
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
        actions={
          <Button variant="outline" onClick={() => clear.mutate()} disabled={completed === 0 || clear.isPending}>
            <BrushCleaning /> Limpiar completadas{completed > 0 ? ` (${completed})` : ''}
          </Button>
        }
      />

      <Card className="gap-0 py-0">
        {list.length === 0 ? (
          <EmptyState icon={ArrowDownUp} title="No hay descargas">
            Busca un archivo o pega un enlace ed2k en la página de búsqueda.
          </EmptyState>
        ) : (
          <>
          <BulkBar sel={sel}>
            <Button size="sm" variant="outline" onClick={() => bulk.mutate('pause')} disabled={bulk.isPending}>
              <Pause /> Pausar
            </Button>
            <Button size="sm" variant="outline" onClick={() => bulk.mutate('resume')} disabled={bulk.isPending}>
              <Play /> Reanudar
            </Button>
            <Button size="sm" variant="destructive" onClick={() => bulk.mutate('remove')} disabled={bulk.isPending}>
              {selectedActive > 0 ? <Trash2 /> : <X />}
              {selectedActive > 0 && selectedComplete > 0
                ? 'Cancelar y quitar'
                : selectedActive > 0
                  ? 'Cancelar descargas'
                  : 'Quitar de la lista'}
            </Button>
          </BulkBar>
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead className="w-0 pl-4">
                  <SelectAll sel={sel} />
                </TableHead>
                <SortableHead column="name" sort={sort} onSort={toggle}>Nombre</SortableHead>
                <SortableHead column="size" sort={sort} onSort={toggle} align="right" className="hidden text-right sm:table-cell">Tamaño</SortableHead>
                <SortableHead column="progress" sort={sort} onSort={toggle} className="hidden w-56 sm:table-cell">Progreso</SortableHead>
                <SortableHead column="speed" sort={sort} onSort={toggle} align="right" className="hidden text-right md:table-cell">Velocidad</SortableHead>
                <SortableHead column="sources" sort={sort} onSort={toggle} className="hidden md:table-cell">Fuentes</SortableHead>
                <SortableHead column="state" sort={sort} onSort={toggle} className="hidden sm:table-cell">Estado</SortableHead>
                <TableHead className="w-0 pr-4" />
              </TableRow>
            </TableHeader>
            <TableBody>
              {sorted.map((d) => (
                <DownloadRow key={d.hash} d={d} sel={sel} opener={opener} onComments={() => setCommentsFor(d)} />
              ))}
            </TableBody>
          </Table>
          </>
        )}
      </Card>
      <CommentsDialog file={commentsFor} editable onClose={() => setCommentsFor(null)} />
      <ProgramWarning opener={opener} />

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

function DownloadRow({
  d,
  sel,
  opener,
  onComments,
}: {
  d: DownloadInfo
  sel: Selection
  opener: FileOpener
  onComments: () => void
}) {
  const pause = useMutation({ mutationFn: () => api.pauseDownload(d.hash), onError: toastError })
  const resume = useMutation({ mutationFn: () => api.resumeDownload(d.hash), onError: toastError })
  const remove = useMutation({ mutationFn: () => api.removeDownload(d.hash), onError: toastError })
  const pct = d.size > 0 ? (d.transferred / d.size) * 100 : 0
  const st = STATE_LABEL[d.state]
  const file = d.state === 'complete' && d.fileName ? { hash: d.hash, name: d.fileName } : null
  const openLabel = opener.target === 'here' ? 'Abrir' : 'Descargar a este dispositivo'

  return (
    <TableRow
      data-state={sel.isSelected(d.hash) ? 'selected' : undefined}
      className={file ? 'cursor-pointer' : undefined}
      title={file ? `Doble clic: ${openLabel.toLowerCase()}` : undefined}
      onDoubleClick={file ? onRowDoubleClick(() => opener.open(file)) : undefined}
    >
      <TableCell className="pl-4">
        <Checkbox checked={sel.isSelected(d.hash)} onChange={() => sel.toggle(d.hash)} label={`Seleccionar ${d.name}`} />
      </TableCell>
      <TableCell className="max-w-[52vw] sm:max-w-[26rem]">
        <div className="truncate font-medium" title={d.name}>
          {d.fileName ?? d.name}
        </div>
        {d.error ? (
          <div className="text-destructive flex items-center gap-1 truncate text-xs" title={d.error}>
            <AlertTriangle className="size-3" /> {d.error}
          </div>
        ) : (
          <div className="text-muted-foreground hidden font-mono text-[11px] sm:block">{d.hash}</div>
        )}
        {/* Phones: progress and state under the name. */}
        <div className="mt-1 space-y-1 sm:hidden">
          <PartsBar d={d} />
          <div className="text-muted-foreground flex flex-wrap items-center gap-x-2 text-xs">
            <Badge variant={st.variant}>{st.label}</Badge>
            <span className="tabular">
              {pct.toFixed(1)}% de {formatBytes(d.size)}
            </span>
            {d.speed > 0 ? <span className="tabular">{formatSpeed(d.speed)}</span> : null}
            <span className="tabular">
              {d.activeSources}/{d.sources} fuentes
            </span>
          </div>
        </div>
      </TableCell>
      <TableCell className="tabular hidden text-right sm:table-cell">{formatBytes(d.size)}</TableCell>
      <TableCell className="hidden sm:table-cell">
        <div className="flex items-center gap-2">
          <PartsBar d={d} />
          <span className="tabular text-muted-foreground w-12 text-right text-xs">
            {pct.toFixed(1)}%
          </span>
        </div>
      </TableCell>
      <TableCell className="tabular hidden text-right md:table-cell">{formatSpeed(d.speed)}</TableCell>
      <TableCell className="hidden md:table-cell">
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
      <TableCell className="hidden sm:table-cell">
        <Badge variant={st.variant}>{st.label}</Badge>
      </TableCell>
      <TableCell className="pr-2 sm:pr-4">
        <div className="flex justify-end gap-0.5 sm:gap-1">
          {file ? (
            <Button size="icon-sm" variant="ghost" onClick={() => opener.open(file)} aria-label={openLabel} title={openLabel}>
              {opener.target === 'here' ? <ExternalLink /> : <Download />}
            </Button>
          ) : null}
          <CommentButton count={d.comments} myRating={d.myRating} onClick={onComments} />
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
              {file ? (
                <DropdownMenuItem onClick={() => opener.open(file)}>
                  {opener.target === 'here' ? <ExternalLink /> : <Download />} {openLabel}
                </DropdownMenuItem>
              ) : null}
              {file && opener.canReveal ? (
                <DropdownMenuItem onClick={() => void opener.reveal(file)}>
                  <FolderOpen /> Mostrar en la carpeta
                </DropdownMenuItem>
              ) : null}
              <DropdownMenuItem onClick={() => copyText(d.link)}>
                <Copy /> Copiar enlace ed2k
              </DropdownMenuItem>
              <DropdownMenuSeparator />
              <DropdownMenuItem variant="destructive" onClick={() => remove.mutate()}>
                {d.state === 'complete' ? (
                  <>
                    <X /> Quitar de la lista
                  </>
                ) : (
                  <>
                    <Trash2 /> Cancelar descarga
                  </>
                )}
              </DropdownMenuItem>
            </DropdownMenuContent>
          </DropdownMenu>
        </div>
      </TableCell>
    </TableRow>
  )
}
