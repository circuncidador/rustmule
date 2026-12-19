import { useMutation, useQuery } from '@tanstack/react-query'
import { ArrowDownUp, Copy, MoreHorizontal, Pause, Play, Trash2 } from 'lucide-react'

import { EmptyState, PageHeader, SourcesBar } from '@/components/page'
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
import { Progress } from '@/components/ui/progress'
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

const STATE_LABEL: Record<DownloadState, { label: string; variant: 'secondary' | 'outline' | 'success' }> = {
  queued: { label: 'En cola', variant: 'secondary' },
  paused: { label: 'Pausada', variant: 'outline' },
  complete: { label: 'Completa', variant: 'success' },
}

export function TransfersPage() {
  const downloads = useQuery({ queryKey: ['downloads'], queryFn: api.downloads })
  const list = downloads.data ?? []
  const totalSize = list.reduce((s, d) => s + d.size, 0)
  const totalDone = list.reduce((s, d) => s + d.transferred, 0)
  const speed = list.reduce((s, d) => s + d.speed, 0)

  return (
    <div className="space-y-6 p-4 md:p-6">
      <PageHeader
        title="Transferencias"
        description={
          list.length > 0
            ? `${list.length} archivos · ${formatBytes(totalDone)} de ${formatBytes(totalSize)} · ${formatSpeed(speed)}`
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
                <TableHead className="w-48">Progreso</TableHead>
                <TableHead className="text-right">Velocidad</TableHead>
                <TableHead>Fuentes</TableHead>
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

      <p className="text-muted-foreground text-xs">
        Fase 1: rustmule ya pide fuentes al servidor y mantiene la cola. La transferencia de
        partes entre clientes llega en la siguiente fase del backend.
      </p>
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
          {d.name}
        </div>
        <div className="text-muted-foreground font-mono text-[11px]">{d.hash}</div>
      </TableCell>
      <TableCell className="tabular text-right">{formatBytes(d.size)}</TableCell>
      <TableCell>
        <div className="flex items-center gap-2">
          <Progress value={pct} className="h-1.5" />
          <span className="tabular text-muted-foreground w-12 text-right text-xs">
            {pct.toFixed(1)}%
          </span>
        </div>
      </TableCell>
      <TableCell className="tabular text-right">{formatSpeed(d.speed)}</TableCell>
      <TableCell>
        <SourcesBar sources={d.sources} />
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
          ) : d.state === 'queued' ? (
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
