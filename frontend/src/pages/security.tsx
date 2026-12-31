import { useMemo, type ReactNode } from 'react'
import { useMutation } from '@tanstack/react-query'
import {
  Ban,
  EyeOff,
  Fingerprint,
  FolderLock,
  Lock,
  Network,
  Router,
  ShieldAlert,
  ShieldCheck,
  Waypoints,
} from 'lucide-react'
import { toast } from 'sonner'

import { SortableHead } from '@/components/sortable-head'
import { EmptyState, PageHeader } from '@/components/page'
import { BulkBar, Checkbox, SelectAll } from '@/components/selection'
import { forEach, useSelection } from '@/lib/selection'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card'
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from '@/components/ui/table'
import { api, type BanInfo } from '@/lib/api'
import { useSort } from '@/lib/sort'
import { useLive } from '@/lib/events'
import { formatNumber } from '@/lib/format'
import { toastError } from '@/lib/mutations'
import { useSecurity } from '@/lib/security'
import { cn } from '@/lib/utils'

const byIp = (b: BanInfo) => b.ip

export function SecurityPage() {
  const sec = useSecurity()
  const { status } = useLive()
  const unban = useMutation({
    mutationFn: (ip: string) => api.unban(ip),
    onSuccess: () => {
      toast.success('Baneo retirado')
      void sec.refetch()
    },
    onError: toastError,
  })
  const s = sec.data
  const conn = status?.connection
  const bans = useMemo(() => sec.data?.bans ?? [], [sec.data])
  const sel = useSelection(bans, byIp)
  const { sorted: sortedBans, sort, toggle } = useSort(
    'baneos',
    bans,
    { ip: (b) => b.ip.split('.').map((n) => n.padStart(3, '0')).join('.'), reason: (b) => b.reason, until: (b) => b.until },
    { key: 'until', desc: true },
  )
  const unbanMany = useMutation({
    mutationFn: (ips: string[]) => forEach(ips, (ip) => api.unban(ip)),
    onSuccess: (r) => {
      if (r.ok > 0) toast.success(r.ok === 1 ? 'Baneo retirado' : `${r.ok} baneos retirados`)
      if (r.failed > 0) toastError(r.error)
      sel.clear()
      void sec.refetch()
    },
    onError: toastError,
  })

  return (
    <div className="space-y-6 p-4 md:p-6">
      <PageHeader
        title="Seguridad y privacidad"
        description="Qué protege rustmule ahora mismo y qué ha bloqueado desde que arrancó."
      />

      {!s ? null : (
        <>
          <div className="grid gap-4 md:grid-cols-2 xl:grid-cols-3">
            <StatusCard
              icon={Waypoints}
              title="Túnel VPN"
              ok={s.tunnel ? s.tunnel.up : null}
              value={
                s.tunnel
                  ? s.tunnel.up
                    ? `${s.tunnel.interface} activo`
                    : `${s.tunnel.interface} caído: tráfico bloqueado`
                  : 'No exigido'
              }
            >
              {s.tunnel
                ? 'Sin el túnel, rustmule no abre ninguna conexión eD2k. Además, gluetun corta la red si la VPN cae.'
                : 'Tu IP real es visible para servidores y clientes. Usa el docker-compose con gluetun para ocultarla.'}
            </StatusCard>

            <StatusCard
              icon={Lock}
              title="Ofuscación"
              ok={s.obfuscation === 'required'}
              value={s.obfuscation === 'required' ? 'Obligatoria' : 'Preferida'}
            >
              Todo el tráfico con servidores y clientes va cifrado (RC4 de eMule) frente a tu proveedor.
              {conn?.state === 'connected' ? (
                <span className="mt-1 block">
                  Servidor actual: {conn.obfuscated ? 'cifrado' : 'sin cifrar'}.
                </span>
              ) : null}
              {s.counters.skippedPlainSources > 0 ? (
                <span className="mt-1 block">
                  {formatNumber(s.counters.skippedPlainSources)} fuentes descartadas por no poder cifrar.
                </span>
              ) : null}
            </StatusCard>

            <StatusCard
              icon={Network}
              title="Puerto de pares"
              ok={s.forwardedPort != null ? s.forwardedPort === s.tcpPort : null}
              value={String(s.tcpPort)}
            >
              {s.forwardedPort != null
                ? `Asignado por la VPN (${s.forwardedPort}). rustmule lo sigue automáticamente.`
                : 'No hay puerto asignado por la VPN; se usa el configurado.'}
            </StatusCard>

            <StatusCard
              icon={Router}
              title="UPnP"
              ok={s.upnp.state === 'open' ? true : s.upnp.state === 'failed' ? false : null}
              value={
                s.upnp.state === 'open'
                  ? 'Puertos abiertos'
                  : s.upnp.state === 'searching'
                    ? 'Buscando el router'
                    : s.upnp.state === 'failed'
                      ? 'No se pudo'
                      : 'Desactivado'
              }
            >
              {s.upnp.state === 'open'
                ? `El router (${s.upnp.router}) reenvía a este equipo el TCP ${s.upnp.tcpPort}${
                    s.upnp.udpPort ? ` y el UDP ${s.upnp.udpPort}` : ''
                  }${s.upnp.externalIp ? `. Tu IP pública: ${s.upnp.externalIp}` : ''}. Se cierran al salir.`
                : s.upnp.state === 'failed'
                  ? s.upnp.error
                  : s.upnp.state === 'searching'
                    ? 'Preguntando al router por UPnP…'
                    : 'rustmule no toca el router. Puedes activarlo en Configuración (sin VPN).'}
            </StatusCard>

            <StatusCard
              icon={Fingerprint}
              title="Identidad"
              ok={s.rotateUserHash}
              value={s.rotateUserHash ? 'Nueva en cada arranque' : 'Fija'}
            >
              {s.rotateUserHash
                ? 'Tu user hash cambia en cada arranque: los clientes no pueden enlazar una sesión con la anterior.'
                : 'El mismo user hash en todas las sesiones permite seguir tu actividad aunque cambie la IP.'}
            </StatusCard>

            <StatusCard
              icon={EyeOff}
              title="Compartidos"
              ok
              value={s.shareFiles ? 'Se comparten' : 'No se comparten'}
            >
              {s.shareFiles
                ? 'Se anuncian tus archivos completos y se sirven solo por conexiones cifradas. Nadie puede ver tu lista completa y lo que estás bajando no se comparte.'
                : 'No se anuncia ni se sirve nada. Nadie puede ver tu lista de ficheros.'}
            </StatusCard>

            <StatusCard icon={FolderLock} title="Confinamiento en disco" ok value="Activo">
              Las descargas solo pueden escribir en <code className="break-all">{s.incomingDir}</code> y en temp. Los
              nombres que llegan de la red se sanean y nunca se usan como ruta.
            </StatusCard>
          </div>

          <Card>
            <CardHeader>
              <CardTitle className="flex items-center gap-2">
                <ShieldAlert className="size-4" /> Bloqueos desde el arranque
              </CardTitle>
              <CardDescription>
                Filtro IP: {formatNumber(s.ipfilterRanges)} rangos
                {s.ipfilterRanges === 0 ? ' (coloca un ipfilter.dat en data/config para activarlo)' : ''}.
              </CardDescription>
            </CardHeader>
            <CardContent className="grid grid-cols-2 gap-3 sm:grid-cols-4">
              <Counter label="Direcciones no públicas" value={s.counters.rejectedNotPublic} />
              <Counter label="Filtro IP" value={s.counters.rejectedFiltered} />
              <Counter label="Baneados" value={s.counters.rejectedBanned} />
              <Counter label="Conexiones sin cifrar" value={s.counters.rejectedPlain} />
              <Counter label="Límite por IP" value={s.counters.rejectedLimit} />
              <Counter label="Cifrado fallido" value={s.counters.handshakeFailures} />
              <Counter label="Violaciones de protocolo" value={s.counters.protocolViolations} />
              <Counter label="Partes corruptas" value={s.counters.corruptParts} alert />
            </CardContent>
          </Card>

          <Card className="gap-0 py-0">
            <div className="flex items-center gap-2 border-b px-4 py-3 font-semibold">
              <Ban className="size-4" /> Baneos activos
            </div>
            {s.bans.length === 0 ? (
              <EmptyState icon={ShieldCheck} title="Ningún baneo activo" className="py-10">
                Se banea a quien envía datos corruptos o rompe el protocolo varias veces.
              </EmptyState>
            ) : (
              <>
              <BulkBar sel={sel}>
                <Button
                  size="sm"
                  variant="outline"
                  onClick={() => unbanMany.mutate(sel.items.map((b) => b.ip))}
                  disabled={unbanMany.isPending}
                >
                  Retirar baneos
                </Button>
              </BulkBar>
              <Table>
                <TableHeader>
                  <TableRow>
                    <TableHead className="w-0 pl-4">
                      <SelectAll sel={sel} />
                    </TableHead>
                    <SortableHead column="ip" sort={sort} onSort={toggle}>IP</SortableHead>
                    <SortableHead column="reason" sort={sort} onSort={toggle}>Motivo</SortableHead>
                    <SortableHead column="until" sort={sort} onSort={toggle}>Hasta</SortableHead>
                    <TableHead className="w-0 pr-4" />
                  </TableRow>
                </TableHeader>
                <TableBody>
                  {sortedBans.map((b) => (
                    <TableRow key={b.ip} data-state={sel.isSelected(b.ip) ? 'selected' : undefined}>
                      <TableCell className="pl-4">
                        <Checkbox
                          checked={sel.isSelected(b.ip)}
                          onChange={() => sel.toggle(b.ip)}
                          label={`Seleccionar ${b.ip}`}
                        />
                      </TableCell>
                      <TableCell className="font-mono text-xs">{b.ip}</TableCell>
                      <TableCell>{b.reason}</TableCell>
                      <TableCell className="text-muted-foreground text-xs">
                        {new Date(b.until * 1000).toLocaleString('es-ES')}
                      </TableCell>
                      <TableCell className="pr-4">
                        <Button size="sm" variant="ghost" onClick={() => unban.mutate(b.ip)}>
                          Retirar
                        </Button>
                      </TableCell>
                    </TableRow>
                  ))}
                </TableBody>
              </Table>
              </>
            )}
          </Card>

          <p className="text-muted-foreground text-xs">
            Recuerda: en eD2k, el servidor y los clientes que bajan el mismo fichero ven la IP desde la que te
            conectas. La ofuscación oculta el tráfico a tu proveedor; la VPN es lo que oculta tu IP real.
          </p>
        </>
      )}
    </div>
  )
}

function StatusCard({
  icon: Icon,
  title,
  value,
  ok,
  children,
}: {
  icon: typeof Lock
  title: string
  value: string
  ok: boolean | null
  children: ReactNode
}) {
  return (
    <Card className="gap-3">
      <CardHeader className="gap-2">
        <CardTitle className="flex items-center justify-between gap-2 text-sm font-medium">
          <span className="flex items-center gap-2">
            <Icon className="size-4" /> {title}
          </span>
          <Badge variant={ok === null ? 'outline' : ok ? 'success' : 'warning'}>{value}</Badge>
        </CardTitle>
      </CardHeader>
      <CardContent className="text-muted-foreground text-sm">{children}</CardContent>
    </Card>
  )
}

function Counter({ label, value, alert }: { label: string; value: number; alert?: boolean }) {
  return (
    <div className="bg-muted/40 rounded-lg p-3">
      <div className={cn('tabular text-xl font-semibold', alert && value > 0 && 'text-destructive')}>
        {formatNumber(value)}
      </div>
      <div className="text-muted-foreground text-xs">{label}</div>
    </div>
  )
}
