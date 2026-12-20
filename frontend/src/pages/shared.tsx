import { useMemo, useState } from 'react'
import { useMutation, useQuery } from '@tanstack/react-query'
import { Copy, FolderOpen, Loader2, RefreshCw } from 'lucide-react'
import { toast } from 'sonner'

import { EmptyState, PageHeader } from '@/components/page'
import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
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
import { api } from '@/lib/api'
import { useLive } from '@/lib/events'
import { formatBytes } from '@/lib/format'
import { copyText, toastError } from '@/lib/mutations'

export function SharedPage() {
  const shared = useQuery({ queryKey: ['shared'], queryFn: api.shared })
  const { status } = useLive()
  const [filter, setFilter] = useState('')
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
        description={`${shared.data?.length ?? 0} archivos · ${formatBytes(total)} en incoming y RUSTMULE_SHARED_DIRS. No se anuncian al servidor ni se sirven hasta que lleguen las subidas.`}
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
                  <TableCell className="text-muted-foreground font-mono text-xs">{f.hash}</TableCell>
                  <TableCell className="pr-4">
                    <Button size="sm" variant="ghost" onClick={() => copyText(f.link)}>
                      <Copy /> Enlace
                    </Button>
                  </TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        )}
      </Card>
    </div>
  )
}
