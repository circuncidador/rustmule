import { useMemo, useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Copy, Download, ExternalLink, FolderOpen, History, Trash2 } from 'lucide-react'
import { toast } from 'sonner'

import { CommentButton, CommentsDialog, RatingBadge, type CommentTarget } from '@/components/comments'
import { ProgramWarning } from '@/components/open-file'
import { onRowDoubleClick, useFileOpener } from '@/lib/open-file'
import { SortableHead } from '@/components/sortable-head'
import { EmptyState, PageHeader } from '@/components/page'
import { BulkBar, Checkbox, SelectAll } from '@/components/selection'
import { useSelection } from '@/lib/selection'
import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import { Input } from '@/components/ui/input'
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table'
import { api, type HistoryEntry } from '@/lib/api'
import { useSort } from '@/lib/sort'
import { formatBytes, formatTime } from '@/lib/format'
import { copyText, toastError } from '@/lib/mutations'

const byHash = (h: HistoryEntry) => h.hash

export function HistoryPage() {
  const queryClient = useQueryClient()
  const history = useQuery({ queryKey: ['history'], queryFn: api.history })
  const [filter, setFilter] = useState('')
  const [confirmClear, setConfirmClear] = useState(false)
  const [commentsFor, setCommentsFor] = useState<CommentTarget | null>(null)

  const list = useMemo(() => {
    const f = filter.trim().toLowerCase()
    return (history.data ?? []).filter((h) => !f || h.name.toLowerCase().includes(f))
  }, [history.data, filter])
  const sel = useSelection(list, byHash)
  const { sorted, sort, toggle } = useSort(
    'historico',
    list,
    { name: (h) => h.name, size: (h) => h.size, completed: (h) => h.completedAt, rating: (h) => h.myRating || null },
    null,
  )
  const opener = useFileOpener()
  const openLabel = opener.target === 'here' ? 'Abrir' : 'Descargar a este dispositivo'
  const total = (history.data ?? []).reduce((s, h) => s + h.size, 0)

  const done = (r: { removed: number }) => {
    toast.success(r.removed === 1 ? '1 entrada quitada del histórico' : `${r.removed} entradas quitadas del histórico`)
    sel.clear()
    void queryClient.invalidateQueries({ queryKey: ['history'] })
  }
  const remove = useMutation({ mutationFn: (hashes: string[]) => api.removeHistory(hashes), onSuccess: done, onError: toastError })
  const clear = useMutation({
    mutationFn: api.clearHistory,
    onSuccess: (r) => {
      setConfirmClear(false)
      done(r)
    },
    onError: toastError,
  })

  return (
    <div className="space-y-6 p-4 md:p-6">
      <PageHeader
        title="Histórico"
        description={`${history.data?.length ?? 0} ${history.data?.length === 1 ? 'descarga terminada' : 'descargas terminadas'} · ${formatBytes(total)}. Quitarlas de aquí no borra los archivos.`}
        actions={
          <>
            <Input value={filter} onChange={(e) => setFilter(e.target.value)} placeholder="Filtrar" className="h-9 w-48" />
            <Button variant="outline" onClick={() => setConfirmClear(true)} disabled={!history.data?.length}>
              <Trash2 /> Vaciar histórico
            </Button>
          </>
        }
      />

      <Card className="gap-0 py-0">
        {list.length === 0 ? (
          <EmptyState icon={History} title={filter ? 'Nada coincide con el filtro' : 'Aún no has terminado ninguna descarga'}>
            Cada descarga que termine aparecerá aquí, aunque la quites de Transferencias.
          </EmptyState>
        ) : (
          <>
            <BulkBar sel={sel}>
              <Button
                size="sm"
                variant="destructive"
                onClick={() => remove.mutate(sel.items.map((h) => h.hash))}
                disabled={remove.isPending}
              >
                <Trash2 /> Quitar del histórico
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
                  <SortableHead column="completed" sort={sort} onSort={toggle} className="hidden sm:table-cell">Terminada</SortableHead>
                  <SortableHead column="rating" sort={sort} onSort={toggle} className="hidden md:table-cell">Tu valoración</SortableHead>
                  <TableHead className="w-0 pr-4" />
                </TableRow>
              </TableHeader>
              <TableBody>
                {sorted.map((h) => (
                  <TableRow
                    key={h.hash}
                    data-state={sel.isSelected(h.hash) ? 'selected' : undefined}
                    className="cursor-pointer"
                    title={`Doble clic: ${openLabel.toLowerCase()}`}
                    onDoubleClick={onRowDoubleClick(() => opener.open(h))}
                  >
                    <TableCell className="pl-4">
                      <Checkbox
                        checked={sel.isSelected(h.hash)}
                        onChange={() => sel.toggle(h.hash)}
                        label={`Seleccionar ${h.name}`}
                      />
                    </TableCell>
                    <TableCell className="max-w-[48vw] sm:max-w-[28rem]">
                      <div className="truncate font-medium" title={h.name}>
                        {h.name}
                      </div>
                      <div className="text-muted-foreground hidden font-mono text-[11px] sm:block">{h.hash}</div>
                      <div className="text-muted-foreground tabular text-xs sm:hidden">
                        {formatBytes(h.size)} · {formatTime(h.completedAt)}
                      </div>
                    </TableCell>
                    <TableCell className="tabular hidden text-right sm:table-cell">{formatBytes(h.size)}</TableCell>
                    <TableCell className="tabular text-muted-foreground hidden text-sm whitespace-nowrap sm:table-cell">
                      {formatTime(h.completedAt)}
                    </TableCell>
                    <TableCell className="hidden md:table-cell">
                      {h.myRating ? <RatingBadge rating={h.myRating} /> : <span className="text-muted-foreground">—</span>}
                    </TableCell>
                    <TableCell className="pr-4">
                      <div className="flex justify-end gap-1">
                        <Button
                          size="icon-sm"
                          variant="ghost"
                          onClick={() => opener.open(h)}
                          aria-label={openLabel}
                          title={openLabel}
                        >
                          {opener.target === 'here' ? <ExternalLink /> : <Download />}
                        </Button>
                        {opener.canReveal ? (
                          <Button
                            size="icon-sm"
                            variant="ghost"
                            className="hidden sm:inline-flex"
                            onClick={() => void opener.reveal(h)}
                            aria-label="Mostrar en la carpeta"
                            title="Mostrar en la carpeta"
                          >
                            <FolderOpen />
                          </Button>
                        ) : null}
                        <CommentButton count={h.comments} myRating={h.myRating} onClick={() => setCommentsFor(h)} />
                        <Button size="icon-sm" variant="ghost" onClick={() => copyText(h.link)} aria-label="Copiar enlace ed2k">
                          <Copy />
                        </Button>
                        <Button
                          size="icon-sm"
                          variant="ghost"
                          className="text-muted-foreground hover:text-destructive"
                          onClick={() => remove.mutate([h.hash])}
                          aria-label={`Quitar ${h.name} del histórico`}
                          title="Quitar del histórico"
                        >
                          <Trash2 />
                        </Button>
                      </div>
                    </TableCell>
                  </TableRow>
                ))}
              </TableBody>
            </Table>
          </>
        )}
      </Card>

      <CommentsDialog file={commentsFor} editable onClose={() => setCommentsFor(null)} />
      <ProgramWarning opener={opener} />

      <Dialog open={confirmClear} onOpenChange={setConfirmClear}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>¿Vaciar el histórico?</DialogTitle>
            <DialogDescription>
              Se quitan las {history.data?.length ?? 0} entradas. Los archivos descargados no se tocan.
            </DialogDescription>
          </DialogHeader>
          <DialogFooter>
            <Button variant="outline" onClick={() => setConfirmClear(false)}>
              Cancelar
            </Button>
            <Button variant="destructive" onClick={() => clear.mutate()} disabled={clear.isPending}>
              Vaciar
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </div>
  )
}
