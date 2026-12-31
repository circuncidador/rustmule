import { useMemo, useRef, useState, type FormEvent } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Download, FileUp, Loader2, Lock, MessageSquare, Plug, Plus, Server, Trash2 } from 'lucide-react'
import { toast } from 'sonner'

import { SortableHead } from '@/components/sortable-head'
import { EmptyState, PageHeader } from '@/components/page'
import { BulkBar, Checkbox, SelectAll } from '@/components/selection'
import { forEach, useSelection, type Selection } from '@/lib/selection'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  DialogTrigger,
} from '@/components/ui/dialog'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from '@/components/ui/table'
import { api, type ServerInfo } from '@/lib/api'
import { useSort } from '@/lib/sort'
import { useLive } from '@/lib/events'
import { formatNumber, formatTime } from '@/lib/format'
import { toastError } from '@/lib/mutations'

const byId = (s: ServerInfo) => s.id

/** The server list that aMule offers by default. */
const DEFAULT_SERVER_MET_URL = 'https://upd.emule-security.org/server.met'

export function ServersPage() {
  const queryClient = useQueryClient()
  const servers = useQuery({ queryKey: ['servers'], queryFn: api.servers })
  const messages = useQuery({ queryKey: ['serverMessages'], queryFn: api.serverMessages })
  const { status } = useLive()
  const fileInput = useRef<HTMLInputElement>(null)

  const connectedId =
    status?.connection.state === 'connected' || status?.connection.state === 'connecting'
      ? status.connection.serverId
      : null

  const connect = useMutation({ mutationFn: (id: string) => api.connect(id), onError: toastError })
  const remove = useMutation({ mutationFn: (id: string) => api.removeServer(id), onError: toastError })
  const onImported = (r: { added: number }) =>
    toast.success(r.added === 1 ? '1 servidor nuevo importado' : `${r.added} servidores nuevos importados`)
  const importMet = useMutation({
    mutationFn: (file: File) => api.importServerMet(file),
    onSuccess: onImported,
    onError: toastError,
  })
  const importDefault = useMutation({
    mutationFn: () => api.importServerMetUrl(DEFAULT_SERVER_MET_URL),
    onSuccess: onImported,
    onError: toastError,
  })
  const downloadList = (
    <Button onClick={() => importDefault.mutate()} disabled={importDefault.isPending}>
      {importDefault.isPending ? <Loader2 className="animate-spin" /> : <Download />} Descargar lista de servidores
    </Button>
  )

  const list = useMemo(() => servers.data ?? [], [servers.data])
  const sel = useSelection(list, byId)
  const { sorted, sort, toggle } = useSort(
    'servidores',
    list,
    {
      name: (s) => s.name ?? s.host,
      address: (s) => `${s.host}:${s.port}`,
      users: (s) => s.users,
      files: (s) => s.files,
      failures: (s) => s.failures,
      obfuscation: (s) => (s.obfuscationPort ? 1 : 0),
    },
    { key: 'users', desc: true },
  )
  const removeMany = useMutation({
    mutationFn: (ids: string[]) => forEach(ids, (id) => api.removeServer(id)),
    onSuccess: (r) => {
      if (r.ok > 0) toast.success(r.ok === 1 ? '1 servidor eliminado' : `${r.ok} servidores eliminados`)
      if (r.failed > 0) toastError(r.error)
      sel.clear()
      void queryClient.invalidateQueries({ queryKey: ['servers'] })
    },
    onError: toastError,
  })

  return (
    <div className="space-y-6 p-4 md:p-6">
      <PageHeader
        title="Servidores"
        description="Servidores eD2k conocidos. Descarga la lista, importa un server.met o añade uno a mano."
        actions={
          <>
            {list.length > 0 && downloadList}
            <input
              ref={fileInput}
              type="file"
              accept=".met,application/octet-stream"
              className="hidden"
              onChange={(e) => {
                const file = e.target.files?.[0]
                if (file) importMet.mutate(file)
                e.target.value = ''
              }}
            />
            <Button
              variant="outline"
              onClick={() => fileInput.current?.click()}
              disabled={importMet.isPending}
            >
              <FileUp /> Importar server.met
            </Button>
            <AddServerDialog />
          </>
        }
      />

      <Card className="gap-0 py-0">
        {list.length === 0 ? (
          <EmptyState icon={Server} title="No hay servidores">
            <span className="flex flex-col items-center gap-3">
              <span>
                Descarga la lista de servidores para empezar. También puedes importar un <code>server.met</code>{' '}
                o añadir uno con su IP y puerto.
              </span>
              {downloadList}
            </span>
          </EmptyState>
        ) : (
          <>
          <BulkBar sel={sel}>
            <Button
              size="sm"
              variant="destructive"
              onClick={() => removeMany.mutate(sel.items.map((s) => s.id))}
              disabled={removeMany.isPending}
            >
              <Trash2 /> Eliminar servidores
            </Button>
          </BulkBar>
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead className="w-0 pl-4">
                  <SelectAll sel={sel} />
                </TableHead>
                <SortableHead column="name" sort={sort} onSort={toggle}>Nombre</SortableHead>
                <SortableHead column="address" sort={sort} onSort={toggle}>Dirección</SortableHead>
                <SortableHead column="users" sort={sort} onSort={toggle} align="right" className="text-right">Usuarios</SortableHead>
                <SortableHead column="files" sort={sort} onSort={toggle} align="right" className="text-right">Archivos</SortableHead>
                <SortableHead column="failures" sort={sort} onSort={toggle} align="right" className="text-right">Fallos</SortableHead>
                <SortableHead column="obfuscation" sort={sort} onSort={toggle}>Cifrado</SortableHead>
                <TableHead className="w-0 pr-4" />
              </TableRow>
            </TableHeader>
            <TableBody>
              {sorted.map((s) => (
                <ServerRow
                  key={s.id}
                  server={s}
                  active={s.id === connectedId}
                  sel={sel}
                  onConnect={() => connect.mutate(s.id)}
                  onRemove={() => remove.mutate(s.id)}
                />
              ))}
            </TableBody>
          </Table>
          </>
        )}
      </Card>

      <Card>
        <CardHeader>
          <CardTitle className="flex items-center gap-2">
            <MessageSquare className="size-4" /> Mensajes del servidor
          </CardTitle>
          <CardDescription>Bienvenida, avisos y estado del servidor actual.</CardDescription>
        </CardHeader>
        <CardContent>
          {messages.data?.length ? (
            <div className="bg-muted/40 max-h-72 space-y-1 overflow-y-auto rounded-md p-3 font-mono text-xs">
              {messages.data.map((m, i) => (
                <div key={i} className="flex gap-3">
                  <span className="text-muted-foreground shrink-0">{formatTime(m.at)}</span>
                  <span className="break-words whitespace-pre-wrap">{m.text}</span>
                </div>
              ))}
            </div>
          ) : (
            <p className="text-muted-foreground text-sm">Todavía no hay mensajes.</p>
          )}
        </CardContent>
      </Card>
    </div>
  )
}

function ServerRow({
  server: s,
  active,
  sel,
  onConnect,
  onRemove,
}: {
  server: ServerInfo
  active: boolean
  sel: Selection
  onConnect: () => void
  onRemove: () => void
}) {
  return (
    <TableRow data-state={active || sel.isSelected(s.id) ? 'selected' : undefined}>
      <TableCell className="pl-4">
        <Checkbox checked={sel.isSelected(s.id)} onChange={() => sel.toggle(s.id)} label={`Seleccionar ${s.id}`} />
      </TableCell>
      <TableCell className="max-w-80">
        <div className="flex items-center gap-2">
          <span className="truncate font-medium">{s.name ?? 'Sin nombre'}</span>
          {active ? <Badge variant="success">actual</Badge> : null}
        </div>
        {s.description ? (
          <div className="text-muted-foreground truncate text-xs">{s.description}</div>
        ) : null}
      </TableCell>
      <TableCell className="font-mono text-xs">{s.id}</TableCell>
      <TableCell className="tabular text-right">{formatNumber(s.users)}</TableCell>
      <TableCell className="tabular text-right">{formatNumber(s.files)}</TableCell>
      <TableCell className="tabular text-right">
        {s.failures > 0 ? <span className="text-destructive">{s.failures}</span> : '0'}
      </TableCell>
      <TableCell>
        {s.obfuscationPort ? (
          <span className="text-success inline-flex items-center gap-1 text-xs" title="Puerto ofuscado conocido">
            <Lock className="size-3.5" /> {s.obfuscationPort}
          </span>
        ) : (
          <span className="text-muted-foreground text-xs" title="Se averigua por UDP al conectar">
            por averiguar
          </span>
        )}
      </TableCell>
      <TableCell className="pr-4">
        <div className="flex justify-end gap-1">
          <Button size="sm" variant="outline" onClick={onConnect} disabled={active}>
            <Plug /> Conectar
          </Button>
          <Button size="icon-sm" variant="ghost" onClick={onRemove} aria-label="Eliminar servidor">
            <Trash2 />
          </Button>
        </div>
      </TableCell>
    </TableRow>
  )
}

function AddServerDialog() {
  const [open, setOpen] = useState(false)
  const [host, setHost] = useState('')
  const [port, setPort] = useState('4661')
  const [name, setName] = useState('')

  const add = useMutation({
    mutationFn: () => api.addServer(host.trim(), Number(port), name.trim()),
    onSuccess: () => {
      toast.success('Servidor añadido')
      setOpen(false)
      setHost('')
      setName('')
    },
    onError: toastError,
  })

  const submit = (e: FormEvent) => {
    e.preventDefault()
    // Accept a pasted ed2k://|server|host|port|/ link too.
    const m = host.match(/ed2k:\/\/\|server\|([^|]+)\|(\d+)\|/i)
    if (m) {
      setHost(m[1])
      setPort(m[2])
      void api
        .addServer(m[1], Number(m[2]), name.trim())
        .then(() => {
          toast.success('Servidor añadido')
          setOpen(false)
        })
        .catch(toastError)
      return
    }
    add.mutate()
  }

  const portNum = Number(port)
  const valid = host.trim() !== '' && Number.isInteger(portNum) && portNum > 0 && portNum < 65536

  return (
    <Dialog open={open} onOpenChange={setOpen}>
      <DialogTrigger asChild>
        <Button>
          <Plus /> Añadir servidor
        </Button>
      </DialogTrigger>
      <DialogContent>
        <form onSubmit={submit} className="grid gap-4">
          <DialogHeader>
            <DialogTitle>Añadir servidor</DialogTitle>
            <DialogDescription>
              IP o nombre y puerto. También puedes pegar un enlace{' '}
              <code className="text-xs">ed2k://|server|…|/</code>.
            </DialogDescription>
          </DialogHeader>
          <div className="grid grid-cols-[1fr_7rem] gap-3">
            <div className="grid gap-2">
              <Label htmlFor="srv-host">Host</Label>
              <Input
                id="srv-host"
                value={host}
                onChange={(e) => setHost(e.target.value)}
                placeholder="45.82.80.155"
                autoFocus
              />
            </div>
            <div className="grid gap-2">
              <Label htmlFor="srv-port">Puerto</Label>
              <Input
                id="srv-port"
                inputMode="numeric"
                value={port}
                onChange={(e) => setPort(e.target.value.replace(/\D/g, ''))}
              />
            </div>
          </div>
          <div className="grid gap-2">
            <Label htmlFor="srv-name">Nombre (opcional)</Label>
            <Input id="srv-name" value={name} onChange={(e) => setName(e.target.value)} />
          </div>
          <DialogFooter>
            <Button type="submit" disabled={(!valid && !host.includes('ed2k://')) || add.isPending}>
              Añadir
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  )
}
