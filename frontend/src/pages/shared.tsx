import { useMemo, useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Copy, FolderOpen, Loader2, RefreshCw, Trash2 } from 'lucide-react'
import { toast } from 'sonner'

import { CommentButton, CommentsDialog, type CommentTarget } from '@/components/comments'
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
import { Progress } from '@/components/ui/progress'
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from '@/components/ui/table'
import { api, type SharedFileInfo } from '@/lib/api'
import { useSort } from '@/lib/sort'
import { useLive } from '@/lib/events'
import { formatBytes } from '@/lib/format'
import { copyText, toastError } from '@/lib/mutations'

const byHash = (f: SharedFileInfo) => f.hash

export function SharedPage() {
  const shared = useQuery({ queryKey: ['shared'], queryFn: api.shared })
  const { status } = useLive()
  const [filter, setFilter] = useState('')
  const [toDelete, setToDelete] = useState<SharedFileInfo[] | null>(null)
  const [commentsFor, setCommentsFor] = useState<CommentTarget | null>(null)
  const rescan = useMutation({
    mutationFn: api.rescanShared,
    onSuccess: () => toast.info('Reescaneando carpetas compartidas…'),
    onError: toastError,
  })

  const list = useMemo(() => {
    const f = filter.trim().toLowerCase()
    return (shared.data ?? []).filter((s) => !f || s.name.toLowerCase().includes(f))
  }, [shared.data, filter])
  const sel = useSelection(list, byHash)
  const { sorted, sort, toggle } = useSort(
    'compartidos',
    list,
    { name: (f) => f.name, size: (f) => f.size, uploaded: (f) => f.uploaded, hash: (f) => f.hash },
    { key: 'name', desc: false },
  )
  const total = (shared.data ?? []).reduce((s, f) => s + f.size, 0)
  const hashing = status?.hashing

  return (
    <div className="space-y-6 p-4 md:p-6">
      <PageHeader
        title="Compartidos"
        description={`${shared.data?.length ?? 0} ${shared.data?.length === 1 ? 'archivo' : 'archivos'} · ${formatBytes(total)} en incoming y las carpetas compartidas. Se anuncian al servidor y en Kad, y se sirven por conexiones cifradas (en «Subidas» ves quién los baja).`}
        actions={
          <>
            <Input
              value={filter}
              onChange={(e) => setFilter(e.target.value)}
              placeholder="Filtrar"
              className="h-9 w-48"
            />
            <Button variant="outline" onClick={() => rescan.mutate()} disabled={rescan.isPending || !!hashing}>
              {hashing ? <Loader2 className="animate-spin" /> : <RefreshCw />}
              Reescanear
            </Button>
          </>
        }
      />

      {hashing ? (
        <Card className="gap-2 px-4 py-3">
          <div className="flex justify-between text-sm">
            <span className="truncate">
              Calculando hash eD2k: <span className="font-medium">{hashing.file}</span>
            </span>
            <span className="tabular text-muted-foreground">
              {hashing.done}/{hashing.total}
            </span>
          </div>
          <Progress value={(hashing.done / Math.max(1, hashing.total)) * 100} />
        </Card>
      ) : null}

      <Card className="gap-0 py-0">
        {list.length === 0 ? (
          <EmptyState icon={FolderOpen} title="No compartes ningún archivo">
            Copia archivos en la carpeta <code>incoming</code> del volumen de Docker y pulsa
            Reescanear.
          </EmptyState>
        ) : (
          <>
          <BulkBar sel={sel}>
            <Button size="sm" variant="destructive" onClick={() => setToDelete(sel.items)}>
              <Trash2 /> Borrar del disco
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
                <SortableHead column="uploaded" sort={sort} onSort={toggle} align="right" className="hidden text-right sm:table-cell">Subido</SortableHead>
                <SortableHead column="hash" sort={sort} onSort={toggle} className="hidden lg:table-cell">Hash eD2k</SortableHead>
                <TableHead className="w-0 pr-4" />
              </TableRow>
            </TableHeader>
            <TableBody>
              {sorted.map((f) => (
                <TableRow key={f.hash} data-state={sel.isSelected(f.hash) ? 'selected' : undefined}>
                  <TableCell className="pl-4">
                    <Checkbox
                      checked={sel.isSelected(f.hash)}
                      onChange={() => sel.toggle(f.hash)}
                      label={`Seleccionar ${f.name}`}
                    />
                  </TableCell>
                  <TableCell className="max-w-[48vw] sm:max-w-[28rem]">
                    <div className="truncate font-medium" title={f.name}>
                      {f.name}
                    </div>
                    <div className="text-muted-foreground truncate text-xs" title={f.path}>
                      {f.path}
                    </div>
                  </TableCell>
                  <TableCell className="tabular hidden text-right sm:table-cell">{formatBytes(f.size)}</TableCell>
                  <TableCell
                    className="tabular hidden text-right sm:table-cell"
                    title={`${f.requests} ${f.requests === 1 ? 'petición' : 'peticiones'} desde que arrancó rustmule`}
                  >
                    {f.uploaded > 0 ? formatBytes(f.uploaded) : <span className="text-muted-foreground">—</span>}
                  </TableCell>
                  <TableCell className="text-muted-foreground hidden font-mono text-xs lg:table-cell">{f.hash}</TableCell>
                  <TableCell className="pr-4">
                    <div className="flex justify-end gap-1">
                      <CommentButton count={f.comments} myRating={f.myRating} onClick={() => setCommentsFor(f)} />
                      <Button size="sm" variant="ghost" onClick={() => copyText(f.link)} aria-label="Copiar enlace">
                        <Copy /> <span className="hidden sm:inline">Enlace</span>
                      </Button>
                      <Button
                        size="icon-sm"
                        variant="ghost"
                        className="text-muted-foreground hover:text-destructive"
                        onClick={() => setToDelete([f])}
                        aria-label={`Borrar ${f.name} del disco`}
                        title="Borrar del disco"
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

      <DeleteSharedDialog
        files={toDelete}
        onClose={() => setToDelete(null)}
        onDone={() => sel.clear()}
      />
      <CommentsDialog file={commentsFor} editable onClose={() => setCommentsFor(null)} />
    </div>
  )
}

function DeleteSharedDialog({
  files,
  onClose,
  onDone,
}: {
  files: SharedFileInfo[] | null
  onClose: () => void
  onDone: () => void
}) {
  const queryClient = useQueryClient()
  const remove = useMutation({
    // One after another: each deletion rescans the folders.
    mutationFn: async (list: SharedFileInfo[]) => {
      let ok = 0
      let firstError: unknown
      for (const f of list) {
        try {
          await api.deleteShared(f.hash)
          ok += 1
        } catch (e) {
          firstError ??= e
        }
      }
      return { ok, failed: list.length - ok, firstError }
    },
    onSuccess: (r) => {
      if (r.ok > 0) toast.success(r.ok === 1 ? 'Archivo borrado del disco' : `${r.ok} archivos borrados del disco`)
      if (r.failed > 0) toastError(r.firstError)
      void queryClient.invalidateQueries({ queryKey: ['shared'] })
      onDone()
      onClose()
    },
    onError: toastError,
  })
  const n = files?.length ?? 0
  return (
    <Dialog open={files !== null} onOpenChange={(open) => !open && !remove.isPending && onClose()}>
      <DialogContent>
        <DialogHeader>
          <DialogTitle>{n === 1 ? '¿Borrar del disco?' : `¿Borrar ${n} archivos del disco?`}</DialogTitle>
          <DialogDescription>
            {n === 1
              ? 'Se borrará el archivo de tu disco, no solo de la lista. No se puede deshacer.'
              : 'Se borrarán los archivos de tu disco, no solo de la lista. No se puede deshacer.'}
          </DialogDescription>
        </DialogHeader>
        {files ? (
          <div className="bg-muted/50 max-h-60 space-y-2 overflow-y-auto rounded-md border p-3 text-sm">
            {files.slice(0, 8).map((file) => (
              <div key={file.hash} className="space-y-0.5">
                <div className="font-medium break-all">{file.name}</div>
                <div className="text-muted-foreground font-mono text-xs break-all">
                  {file.path} · {formatBytes(file.size)}
                </div>
              </div>
            ))}
            {n > 8 ? <div className="text-muted-foreground text-xs">…y {n - 8} más</div> : null}
            {n > 1 ? (
              <div className="text-muted-foreground border-t pt-2 text-xs">
                Total: {formatBytes(files.reduce((s, f) => s + f.size, 0))}
              </div>
            ) : null}
          </div>
        ) : null}
        <DialogFooter>
          <Button variant="outline" onClick={onClose} disabled={remove.isPending}>
            Cancelar
          </Button>
          <Button
            variant="destructive"
            onClick={() => files && remove.mutate(files)}
            disabled={remove.isPending}
          >
            {remove.isPending ? <Loader2 className="animate-spin" /> : <Trash2 />}
            Borrar del disco
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
