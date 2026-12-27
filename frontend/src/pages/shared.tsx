import { useMemo, useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Copy, FolderOpen, Loader2, RefreshCw, Trash2 } from 'lucide-react'
import { toast } from 'sonner'

import { EmptyState, PageHeader } from '@/components/page'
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
import { useLive } from '@/lib/events'
import { formatBytes } from '@/lib/format'
import { copyText, toastError } from '@/lib/mutations'

export function SharedPage() {
  const shared = useQuery({ queryKey: ['shared'], queryFn: api.shared })
  const { status } = useLive()
  const [filter, setFilter] = useState('')
  const [toDelete, setToDelete] = useState<SharedFileInfo | null>(null)
  const rescan = useMutation({
    mutationFn: api.rescanShared,
    onSuccess: () => toast.info('Reescaneando carpetas compartidas…'),
    onError: toastError,
  })

  const list = useMemo(() => {
    const f = filter.trim().toLowerCase()
    return (shared.data ?? []).filter((s) => !f || s.name.toLowerCase().includes(f))
  }, [shared.data, filter])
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
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead className="pl-4">Nombre</TableHead>
                <TableHead className="text-right">Tamaño</TableHead>
                <TableHead className="text-right">Subido</TableHead>
                <TableHead>Hash eD2k</TableHead>
                <TableHead className="w-0 pr-4" />
              </TableRow>
            </TableHeader>
            <TableBody>
              {list.map((f) => (
                <TableRow key={f.hash}>
                  <TableCell className="max-w-[28rem] pl-4">
                    <div className="truncate font-medium" title={f.name}>
                      {f.name}
                    </div>
                    <div className="text-muted-foreground truncate text-xs" title={f.path}>
                      {f.path}
                    </div>
                  </TableCell>
                  <TableCell className="tabular text-right">{formatBytes(f.size)}</TableCell>
                  <TableCell
                    className="tabular text-right"
                    title={`${f.requests} ${f.requests === 1 ? 'petición' : 'peticiones'} desde que arrancó rustmule`}
                  >
                    {f.uploaded > 0 ? formatBytes(f.uploaded) : <span className="text-muted-foreground">—</span>}
                  </TableCell>
                  <TableCell className="text-muted-foreground font-mono text-xs">{f.hash}</TableCell>
                  <TableCell className="pr-4">
                    <div className="flex justify-end gap-1">
                      <Button size="sm" variant="ghost" onClick={() => copyText(f.link)}>
                        <Copy /> Enlace
                      </Button>
                      <Button
                        size="icon-sm"
                        variant="ghost"
                        className="text-muted-foreground hover:text-destructive"
                        onClick={() => setToDelete(f)}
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
        )}
      </Card>

      <DeleteSharedDialog file={toDelete} onClose={() => setToDelete(null)} />
    </div>
  )
}

function DeleteSharedDialog({ file, onClose }: { file: SharedFileInfo | null; onClose: () => void }) {
  const queryClient = useQueryClient()
  const remove = useMutation({
    mutationFn: (hash: string) => api.deleteShared(hash),
    onSuccess: () => {
      toast.success('Archivo borrado del disco')
      void queryClient.invalidateQueries({ queryKey: ['shared'] })
      onClose()
    },
    onError: toastError,
  })
  return (
    <Dialog open={file !== null} onOpenChange={(open) => !open && !remove.isPending && onClose()}>
      <DialogContent>
        <DialogHeader>
          <DialogTitle>¿Borrar del disco?</DialogTitle>
          <DialogDescription>
            Se borrará el archivo de tu disco, no solo de la lista. No se puede deshacer.
          </DialogDescription>
        </DialogHeader>
        {file ? (
          <div className="bg-muted/50 space-y-1 rounded-md border p-3 text-sm">
            <div className="font-medium break-all">{file.name}</div>
            <div className="text-muted-foreground font-mono text-xs break-all">{file.path}</div>
            <div className="text-muted-foreground text-xs">{formatBytes(file.size)}</div>
          </div>
        ) : null}
        <DialogFooter>
          <Button variant="outline" onClick={onClose} disabled={remove.isPending}>
            Cancelar
          </Button>
          <Button
            variant="destructive"
            onClick={() => file && remove.mutate(file.hash)}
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
