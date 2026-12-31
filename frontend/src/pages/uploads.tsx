import { useQuery } from '@tanstack/react-query'
import { Clock, PhoneCall, Upload } from 'lucide-react'

import { SortableHead } from '@/components/sortable-head'
import { EmptyState, PageHeader } from '@/components/page'
import { Badge } from '@/components/ui/badge'
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card'
import { Table, TableBody, TableCell, TableHeader, TableRow } from '@/components/ui/table'
import { api, type QueuedUpload, type UploadInfo, type UploadsView } from '@/lib/api'
import { useSort } from '@/lib/sort'
import { useLive } from '@/lib/events'
import { formatBytes, formatDuration, formatNumber, formatSpeed } from '@/lib/format'

const NONE_ACTIVE: UploadInfo[] = []
const NONE_QUEUED: QueuedUpload[] = []

export function UploadsPage() {
  // The engine pushes changes; the interval keeps times and speeds moving.
  const uploads = useQuery({ queryKey: ['uploads'], queryFn: api.uploads, refetchInterval: 2000 })
  const { status } = useLive()
  const u = uploads.data
  const active = useSort(
    'subiendo',
    u?.active ?? NONE_ACTIVE,
    {
      peer: (a) => a.peer,
      file: (a) => a.fileName,
      state: (a) => a.state,
      sent: (a) => a.sent,
      speed: (a) => a.speed,
      time: (a) => a.seconds,
    },
    null,
  )
  const queue = useSort(
    'cola-de-subida',
    u?.queue ?? NONE_QUEUED,
    {
      rank: (q) => q.rank,
      peer: (q) => q.peer,
      file: (q) => q.fileName,
      waiting: (q) => q.waiting,
      reachable: (q) => (q.reachable ? 1 : 0),
    },
    null,
  )

  return (
    <div className="space-y-6 p-4 md:p-6">
      <PageHeader
        title="Subidas"
        description="Quién se está bajando tus archivos compartidos y quién espera turno. Solo se sirve a clientes con conexión cifrada."
      />

      {u ? <Summary u={u} speed={status?.uploadSpeed ?? 0} /> : null}

      <Card className="gap-0 py-0">
        <CardHeader className="px-4 pt-4 pb-3">
          <CardTitle className="text-base">Subiendo</CardTitle>
        </CardHeader>
        {!u || u.active.length === 0 ? (
          <EmptyState icon={Upload} title="Ahora no subes nada">
            {u && !u.sharing
              ? 'Compartir está desactivado en Configuración.'
              : 'Cuando alguien pida uno de tus compartidos y haya un hueco libre, aparecerá aquí.'}
          </EmptyState>
        ) : (
          <Table>
            <TableHeader>
              <TableRow>
                <SortableHead column="peer" sort={active.sort} onSort={active.toggle} className="pl-4">Cliente</SortableHead>
                <SortableHead column="file" sort={active.sort} onSort={active.toggle}>Archivo</SortableHead>
                <SortableHead column="state" sort={active.sort} onSort={active.toggle}>Estado</SortableHead>
                <SortableHead column="sent" sort={active.sort} onSort={active.toggle} align="right" className="text-right">Enviado</SortableHead>
                <SortableHead column="speed" sort={active.sort} onSort={active.toggle} align="right" className="text-right">Velocidad</SortableHead>
                <SortableHead column="time" sort={active.sort} onSort={active.toggle} align="right" className="pr-4 text-right">Tiempo</SortableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {active.sorted.map((a) => (
                <TableRow key={a.id}>
                  <TableCell className="max-w-[12rem] truncate pl-4 font-medium" title={a.peer}>
                    {a.peer}
                  </TableCell>
                  <TableCell className="max-w-[24rem] truncate" title={a.fileName}>
                    {a.fileName}
                  </TableCell>
                  <TableCell>
                    {a.state === 'connecting' ? (
                      <Badge variant="secondary">
                        <PhoneCall /> Llamando
                      </Badge>
                    ) : (
                      <Badge>Subiendo</Badge>
                    )}
                  </TableCell>
                  <TableCell className="tabular text-right">{formatBytes(a.sent)}</TableCell>
                  <TableCell className="tabular text-right">{formatSpeed(a.speed)}</TableCell>
                  <TableCell className="tabular text-muted-foreground pr-4 text-right">
                    {formatDuration(a.seconds)}
                  </TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
        )}
      </Card>

      <Card className="gap-0 py-0">
        <CardHeader className="px-4 pt-4 pb-3">
          <CardTitle className="text-base">Cola de espera</CardTitle>
          <CardDescription>
            Por orden de llegada. Cuando se libera un hueco, rustmule llama al primero; los que tienen LowID lo
            reciben cuando vuelven a preguntar.
          </CardDescription>
        </CardHeader>
        {!u || u.queue.length === 0 ? (
          <EmptyState icon={Clock} title="Nadie esperando" />
        ) : (
          <Table>
            <TableHeader>
              <TableRow>
                <SortableHead column="rank" sort={queue.sort} onSort={queue.toggle} className="w-0 pl-4">#</SortableHead>
                <SortableHead column="peer" sort={queue.sort} onSort={queue.toggle}>Cliente</SortableHead>
                <SortableHead column="file" sort={queue.sort} onSort={queue.toggle}>Archivo</SortableHead>
                <SortableHead column="waiting" sort={queue.sort} onSort={queue.toggle} align="right" className="text-right">Esperando</SortableHead>
                <SortableHead column="reachable" sort={queue.sort} onSort={queue.toggle} className="pr-4">Aviso</SortableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {queue.sorted.map((q) => (
                <TableRow key={`${q.rank}-${q.fileHash}-${q.peer}`}>
                  <TableCell className="tabular text-muted-foreground pl-4">{q.rank}</TableCell>
                  <TableCell className="max-w-[12rem] truncate font-medium" title={q.peer}>
                    {q.peer}
                  </TableCell>
                  <TableCell className="max-w-[24rem] truncate" title={q.fileName}>
                    {q.fileName}
                  </TableCell>
                  <TableCell className="tabular text-right">{formatDuration(q.waiting)}</TableCell>
                  <TableCell className="text-muted-foreground pr-4 text-xs">
                    {q.reachable ? 'Se le llama' : 'Espera a que pregunte (LowID)'}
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

function Summary({ u, speed }: { u: UploadsView; speed: number }) {
  const items = [
    { label: 'Huecos en uso', value: `${u.active.length} de ${u.slots}` },
    { label: 'Velocidad', value: formatSpeed(speed) },
    { label: 'Límite', value: u.limitKbps === 0 ? 'Sin límite' : `${formatNumber(u.limitKbps)} KB/s` },
    { label: 'En cola', value: formatNumber(u.queue.length) },
    { label: 'Subido en esta sesión', value: formatBytes(u.totalUploaded) },
  ]
  return (
    <Card>
      <CardContent className="grid grid-cols-2 gap-4 sm:grid-cols-5">
        {items.map((i) => (
          <div key={i.label}>
            <div className="text-muted-foreground text-xs">{i.label}</div>
            <div className="tabular mt-0.5 text-lg font-semibold">{i.value}</div>
          </div>
        ))}
        {!u.sharing ? (
          <p className="text-muted-foreground col-span-full text-sm">
            Compartir está desactivado: no se anuncia nada y nadie puede bajarse tus archivos.
          </p>
        ) : null}
      </CardContent>
    </Card>
  )
}
