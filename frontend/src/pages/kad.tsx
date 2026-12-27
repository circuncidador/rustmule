import { useRef, useState } from 'react'
import { useMutation, useQuery } from '@tanstack/react-query'
import { FileUp, Link2, Loader2, Network, ShieldCheck } from 'lucide-react'
import { toast } from 'sonner'

import { PageHeader } from '@/components/page'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card'
import { Input } from '@/components/ui/input'
import { api, type KadState } from '@/lib/api'
import { formatNumber } from '@/lib/format'
import { toastError } from '@/lib/mutations'

const STATE: Record<KadState, { label: string; tone: 'success' | 'warning' | 'secondary'; help: string }> = {
  connected: {
    label: 'Conectado',
    tone: 'success',
    help: 'Las búsquedas y las descargas ya consultan Kad.',
  },
  connecting: {
    label: 'Conectando',
    tone: 'warning',
    help: 'Contactando con los nodos. Si no avanza en un par de minutos, importa un nodes.dat más reciente.',
  },
  noNodes: {
    label: 'Sin nodos',
    tone: 'warning',
    help: 'Importa un nodes.dat para entrar en la red.',
  },
  disabled: {
    label: 'Desactivado',
    tone: 'secondary',
    help: 'Actívalo en Configuración → Red Kad.',
  },
}

/** The nodes.dat that aMule offers by default. */
const DEFAULT_NODES_URL = 'https://upd.emule-security.org/nodes.dat'

export function KadPage() {
  const kad = useQuery({ queryKey: ['kad'], queryFn: api.kad, refetchInterval: 5000 })
  const fileInput = useRef<HTMLInputElement>(null)
  const [url, setUrl] = useState(DEFAULT_NODES_URL)

  const onImported = (r: { added: number }) =>
    toast.success(r.added === 1 ? '1 nodo nuevo importado' : `${formatNumber(r.added)} nodos nuevos importados`)
  const importFile = useMutation({
    mutationFn: (file: File) => api.importNodesDat(file),
    onSuccess: onImported,
    onError: toastError,
  })
  const importUrl = useMutation({
    mutationFn: (u: string) => api.importNodesDatUrl(u),
    onSuccess: (r) => {
      onImported(r)
      setUrl(DEFAULT_NODES_URL)
    },
    onError: toastError,
  })

  const status = kad.data
  const info = status ? STATE[status.state] : null

  return (
    <div className="space-y-6 p-4 md:p-6">
      <PageHeader title="Red Kad" description="La red sin servidores de eMule, para buscar y encontrar fuentes." />

      <Card>
        <CardHeader className="flex flex-row items-start justify-between gap-4">
          <div className="space-y-1.5">
            <CardTitle className="flex items-center gap-2">
              <Network className="size-5" /> Estado
            </CardTitle>
            <CardDescription>{info?.help ?? 'Cargando…'}</CardDescription>
          </div>
          {info ? <Badge variant={info.tone}>{info.label}</Badge> : null}
        </CardHeader>
        <CardContent>
          <dl className="grid grid-cols-3 gap-4 text-sm">
            <Stat label="Nodos activos" value={status?.responsive} />
            <Stat label="Nodos conocidos" value={status?.contacts} />
            <Stat label="Búsquedas en curso" value={status?.lookups} />
          </dl>
        </CardContent>
      </Card>

      <Card>
        <CardHeader>
          <CardTitle>Importar nodes.dat</CardTitle>
          <CardDescription>
            La lista de nodos con la que se entra en la red. Basta con hacerlo una vez: después rustmule guarda los nodos
            que responden.
          </CardDescription>
        </CardHeader>
        <CardContent className="space-y-4">
          <div>
            <input
              ref={fileInput}
              type="file"
              accept=".dat,application/octet-stream"
              className="hidden"
              onChange={(e) => {
                const file = e.target.files?.[0]
                if (file) importFile.mutate(file)
                e.target.value = ''
              }}
            />
            <Button variant="outline" onClick={() => fileInput.current?.click()} disabled={importFile.isPending}>
              {importFile.isPending ? <Loader2 className="animate-spin" /> : <FileUp />} Subir archivo
            </Button>
          </div>
          <form
            className="flex flex-col gap-2 sm:flex-row"
            onSubmit={(e) => {
              e.preventDefault()
              if (url.trim()) importUrl.mutate(url.trim())
            }}
          >
            <Input
              value={url}
              onChange={(e) => setUrl(e.target.value)}
              placeholder="https://…/nodes.dat"
              aria-label="URL del nodes.dat"
              className="sm:max-w-md"
            />
            <Button type="submit" variant="outline" disabled={!url.trim() || importUrl.isPending}>
              {importUrl.isPending ? <Loader2 className="animate-spin" /> : <Link2 />} Descargar e importar
            </Button>
          </form>
          <p className="text-muted-foreground text-xs">
            La descarga la hace rustmule (a través de la VPN si la usas) y solo acepta direcciones públicas.
          </p>
        </CardContent>
      </Card>

      <Card>
        <CardHeader>
          <CardTitle className="flex items-center gap-2">
            <ShieldCheck className="size-5" /> Cómo protege tu privacidad
          </CardTitle>
        </CardHeader>
        <CardContent>
          <ul className="text-muted-foreground list-disc space-y-1.5 pl-5 text-sm">
            <li>Solo habla con nodos que admiten cifrado, y todo lo que envía va cifrado: tus búsquedas no viajan en claro.</li>
            <li>
              Funciona solo como cliente: no se anuncia a la red, así que nadie lo usa como nodo ni le hace llegar
              búsquedas de otros.
            </li>
            <li>Solo acepta respuestas a lo que ha preguntado; cualquier otro paquete se descarta.</li>
            <li>Su identificador en Kad cambia cada vez que arranca.</li>
            <li>De las fuentes, solo usa las que admiten conexión cifrada, como en el resto de rustmule.</li>
          </ul>
        </CardContent>
      </Card>
    </div>
  )
}

function Stat({ label, value }: { label: string; value?: number }) {
  return (
    <div>
      <dt className="text-muted-foreground">{label}</dt>
      <dd className="tabular text-2xl font-semibold">{value === undefined ? '—' : formatNumber(value)}</dd>
    </div>
  )
}
