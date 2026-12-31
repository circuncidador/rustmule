import { useMemo, useState, type FormEvent } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Check, Copy, Download, FileText, Loader2, MessageSquare, Search, X } from 'lucide-react'
import { toast } from 'sonner'

import { CommentsDialog, RatingBadge } from '@/components/comments'
import { SortableHead } from '@/components/sortable-head'
import { EmptyState, PageHeader, SourcesBar } from '@/components/page'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Card } from '@/components/ui/card'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Switch } from '@/components/ui/switch'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select'
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from '@/components/ui/table'
import { api, type FileType, type SearchEntry } from '@/lib/api'
import { useIsConnected, useLive } from '@/lib/events'
import { fileTypeLabel, formatBytes, formatDuration } from '@/lib/format'
import { copyText, toastError } from '@/lib/mutations'
import { useSearchTabs } from '@/lib/search-tabs'
import { useSort } from '@/lib/sort'
import { cn } from '@/lib/utils'

const TYPES: { value: FileType | 'any'; label: string }[] = [
  { value: 'any', label: 'Cualquiera' },
  { value: 'audio', label: 'Audio' },
  { value: 'video', label: 'Vídeo' },
  { value: 'image', label: 'Imagen' },
  { value: 'program', label: 'Programa' },
  { value: 'document', label: 'Documento' },
  { value: 'archive', label: 'Archivo comprimido' },
  { value: 'cd_image', label: 'Imagen de CD/DVD' },
]

const MB = 1024 * 1024

export function SearchPage() {
  const connected = useIsConnected()
  const { status } = useLive()
  const kadReady = status?.kad.state === 'connected'
  const tabs = useSearchTabs()

  return (
    <div className="space-y-6 p-4 md:p-6">
      <PageHeader
        title="Buscar"
        description="Busca en el servidor conectado, con «Global» en el resto de tu lista y con «Kad» en la red sin servidores."
      />
      <SearchForm disabled={!connected && !kadReady} />
      <LinkForm />

      {tabs.tabs.length > 0 ? (
        <div className="space-y-3">
          <div className="flex flex-wrap gap-1 border-b">
            {tabs.tabs.map((t) => (
              <div
                key={t.id}
                className={cn(
                  '-mb-px flex items-center gap-1 rounded-t-md border border-b-0 px-3 py-1.5 text-sm',
                  t.id === tabs.activeId
                    ? 'bg-card border-border font-medium'
                    : 'text-muted-foreground border-transparent',
                )}
              >
                <button type="button" onClick={() => tabs.select(t.id)} className="max-w-40 truncate">
                  {t.text}
                </button>
                <button
                  type="button"
                  onClick={() => tabs.close(t.id)}
                  className="hover:text-foreground"
                  aria-label={`Cerrar búsqueda ${t.text}`}
                >
                  <X className="size-3.5" />
                </button>
              </div>
            ))}
          </div>
          {tabs.activeId != null ? <SearchResults id={tabs.activeId} /> : null}
        </div>
      ) : (
        <Card className="py-0">
          <EmptyState icon={Search} title={connected ? 'Haz tu primera búsqueda' : 'No conectado'}>
            {connected
              ? 'Los resultados aparecerán aquí, en pestañas, como en eMule.'
              : 'Conéctate a un servidor para poder buscar. Mientras tanto puedes añadir descargas desde enlaces ed2k.'}
          </EmptyState>
        </Card>
      )}
    </div>
  )
}

function SearchForm({ disabled }: { disabled: boolean }) {
  const tabs = useSearchTabs()
  const [text, setText] = useState('')
  const [type, setType] = useState<FileType | 'any'>('any')
  const [minMb, setMinMb] = useState('')
  const [maxMb, setMaxMb] = useState('')
  const [ext, setExt] = useState('')
  const [global, setGlobal] = useState(true)
  const [kad, setKad] = useState(true)

  const search = useMutation({
    mutationFn: () =>
      api.search({
        text: text.trim(),
        fileType: type === 'any' ? null : type,
        minSize: minMb ? Math.round(Number(minMb) * MB) : null,
        maxSize: maxMb ? Math.round(Number(maxMb) * MB) : null,
        extension: ext.trim() || null,
        global,
        kad,
      }),
    onSuccess: ({ id }) => tabs.add({ id, text: text.trim() }),
    onError: toastError,
  })

  const submit = (e: FormEvent) => {
    e.preventDefault()
    if (text.trim()) search.mutate()
  }

  return (
    <form onSubmit={submit} className="bg-card grid gap-3 rounded-xl border p-4 shadow-sm">
      <div className="flex gap-2">
        <div className="relative flex-1">
          <Search className="text-muted-foreground absolute top-1/2 left-3 size-4 -translate-y-1/2" />
          <Input
            value={text}
            onChange={(e) => setText(e.target.value)}
            placeholder={disabled ? 'Conéctate a un servidor o a Kad para buscar' : 'Nombre del archivo…'}
            className="pl-9"
            disabled={disabled}
          />
        </div>
        <Button type="submit" disabled={disabled || !text.trim() || search.isPending}>
          {search.isPending ? <Loader2 className="animate-spin" /> : <Search />}
          Buscar
        </Button>
      </div>
      <div className="grid grid-cols-2 gap-3 sm:grid-cols-6">
        <div className="grid gap-1.5">
          <Label className="text-muted-foreground text-xs">Tipo</Label>
          <Select value={type} onValueChange={(v) => setType(v as FileType | 'any')} disabled={disabled}>
            <SelectTrigger className="w-full" size="sm">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {TYPES.map((t) => (
                <SelectItem key={t.value} value={t.value}>
                  {t.label}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </div>
        <div className="grid gap-1.5">
          <Label className="text-muted-foreground text-xs">Tamaño mín. (MB)</Label>
          <Input
            className="h-8"
            inputMode="decimal"
            value={minMb}
            onChange={(e) => setMinMb(e.target.value.replace(/[^\d.]/g, ''))}
            disabled={disabled}
          />
        </div>
        <div className="grid gap-1.5">
          <Label className="text-muted-foreground text-xs">Tamaño máx. (MB)</Label>
          <Input
            className="h-8"
            inputMode="decimal"
            value={maxMb}
            onChange={(e) => setMaxMb(e.target.value.replace(/[^\d.]/g, ''))}
            disabled={disabled}
          />
        </div>
        <div className="grid gap-1.5">
          <Label className="text-muted-foreground text-xs">Extensión</Label>
          <Input
            className="h-8"
            placeholder="mkv, mp3…"
            value={ext}
            onChange={(e) => setExt(e.target.value)}
            disabled={disabled}
          />
        </div>
        <div className="grid gap-1.5">
          <Label htmlFor="search-global" className="text-muted-foreground text-xs">
            Global
          </Label>
          <div
            className="flex h-8 items-center gap-2"
            title="Pregunta también, cifrado, al resto de servidores de tu lista, como la búsqueda global de eMule"
          >
            <Switch id="search-global" checked={global} onCheckedChange={setGlobal} disabled={disabled} />
            <span className="text-muted-foreground text-xs">{global ? 'Todos los servidores' : 'Solo el actual'}</span>
          </div>
        </div>
        <div className="grid gap-1.5">
          <Label htmlFor="search-kad" className="text-muted-foreground text-xs">
            Kad
          </Label>
          <div className="flex h-8 items-center gap-2" title="Busca también en la red Kad, cifrado, si estás conectado">
            <Switch id="search-kad" checked={kad} onCheckedChange={setKad} disabled={disabled} />
            <span className="text-muted-foreground text-xs">{kad ? 'Incluir' : 'No'}</span>
          </div>
        </div>
      </div>
    </form>
  )
}

function LinkForm() {
  const [link, setLink] = useState('')
  const queryClient = useQueryClient()
  const add = useMutation({
    mutationFn: async () => {
      const links = link
        .split(/\s+/)
        .map((l) => l.trim())
        .filter((l) => l.toLowerCase().startsWith('ed2k://'))
      if (links.length === 0) throw new Error('Pega uno o más enlaces ed2k://|file|…|/')
      let ok = 0
      for (const l of links) {
        try {
          await api.addDownloadLink(l)
          ok++
        } catch (e) {
          toastError(e)
        }
      }
      return ok
    },
    onSuccess: (ok) => {
      if (ok > 0) toast.success(ok === 1 ? 'Descarga añadida' : `${ok} descargas añadidas`)
      setLink('')
      void queryClient.invalidateQueries({ queryKey: ['downloads'] })
    },
    onError: toastError,
  })

  return (
    <form
      onSubmit={(e) => {
        e.preventDefault()
        add.mutate()
      }}
      className="flex gap-2"
    >
      <Input
        value={link}
        onChange={(e) => setLink(e.target.value)}
        placeholder="Pega aquí enlaces ed2k://|file|…|/"
        className="font-mono text-xs"
      />
      <Button type="submit" variant="secondary" disabled={!link.trim() || add.isPending}>
        <Download /> Añadir
      </Button>
    </form>
  )
}

function SearchResults({ id }: { id: number }) {
  const queryClient = useQueryClient()
  const search = useQuery({ queryKey: ['search', id], queryFn: () => api.getSearch(id), retry: false })
  const [filter, setFilter] = useState('')
  const [infoFor, setInfoFor] = useState<SearchEntry | null>(null)

  const download = useMutation({
    mutationFn: (e: SearchEntry) => api.addDownload(e),
    onSuccess: (d) => {
      toast.success(`Añadido: ${d.name}`)
      void queryClient.invalidateQueries({ queryKey: ['search', id] })
    },
    onError: toastError,
  })
  const more = useMutation({ mutationFn: () => api.searchMore(id), onError: toastError })

  const filtered = useMemo(() => {
    const f = filter.trim().toLowerCase()
    return (search.data?.results ?? []).filter((r) => !f || r.name.toLowerCase().includes(f))
  }, [search.data, filter])
  const { sorted: rows, sort, toggle } = useSort(
    'busqueda',
    filtered,
    {
      name: (r) => r.name,
      size: (r) => r.size,
      sources: (r) => r.sources,
      type: (r) => fileTypeLabel(r.fileType),
    },
    { key: 'sources', desc: true },
  )

  if (search.isError) {
    return (
      <Card className="py-0">
        <EmptyState icon={Search} title="Búsqueda caducada">
          El servidor solo guarda las últimas búsquedas. Cierra esta pestaña y vuelve a buscar.
        </EmptyState>
      </Card>
    )
  }

  const running = search.data?.state === 'running' || search.isLoading
  const total = search.data?.results.length ?? 0


  return (
    <Card className="gap-0 py-0">
      <div className="flex flex-wrap items-center gap-3 border-b px-4 py-3">
        <div className="text-sm">
          {running ? (
            <span className="text-muted-foreground inline-flex items-center gap-2">
              <Loader2 className="size-4 animate-spin" /> Buscando…
              {total ? <span className="tabular">{total} resultados</span> : null}
            </span>
          ) : (
            <span>
              <span className="tabular font-medium">{total}</span> resultados
            </span>
          )}
          {search.data && (search.data.globalServers > 0 || search.data.globalSkipped > 0) ? (
            <span
              className="text-muted-foreground ml-3 text-xs"
              title={
                search.data.globalSkipped
                  ? 'Los servidores sin UDP cifrado se omiten: la búsqueda iría en claro'
                  : undefined
              }
            >
              Global: {search.data.globalServers} {search.data.globalServers === 1 ? 'servidor' : 'servidores'}
              {search.data.globalSkipped ? ` · ${search.data.globalSkipped} omitidos sin cifrado` : ''}
            </span>
          ) : null}
          {search.data && (search.data.kadRunning || search.data.kadResults > 0) ? (
            <span className="text-muted-foreground ml-3 inline-flex items-center gap-1 text-xs">
              {search.data.kadRunning ? <Loader2 className="size-3 animate-spin" /> : null}
              Kad: {search.data.kadResults} {search.data.kadResults === 1 ? 'resultado' : 'resultados'}
            </span>
          ) : null}
        </div>
        <Input
          value={filter}
          onChange={(e) => setFilter(e.target.value)}
          placeholder="Filtrar resultados"
          className="ml-auto h-8 w-56"
        />
        {search.data?.moreAvailable ? (
          <Button size="sm" variant="outline" onClick={() => more.mutate()} disabled={more.isPending}>
            Más resultados
          </Button>
        ) : null}
      </div>
      {rows.length === 0 ? (
        <EmptyState
          icon={Search}
          title={running ? 'Esperando al servidor…' : 'Sin resultados'}
          className="py-10"
        />
      ) : (
        <Table>
          <TableHeader>
            <TableRow>
              <SortableHead column="name" sort={sort} onSort={toggle} className="pl-4">
                Nombre
              </SortableHead>
              <SortableHead column="size" sort={sort} onSort={toggle} align="right" className="hidden text-right sm:table-cell">
                Tamaño
              </SortableHead>
              <SortableHead column="sources" sort={sort} onSort={toggle} className="hidden sm:table-cell">
                Fuentes
              </SortableHead>
              <SortableHead column="type" sort={sort} onSort={toggle} className="hidden md:table-cell">
                Tipo
              </SortableHead>
              <TableHead className="w-0 pr-4" />
            </TableRow>
          </TableHeader>
          <TableBody>
            {rows.map((r) => (
              <TableRow key={r.hash}>
                <TableCell className="max-w-[48vw] pl-4 sm:max-w-[28rem]">
                  <div className="flex flex-wrap items-center gap-x-2 sm:flex-nowrap">
                    <span
                      className={cn('truncate font-medium', r.downloaded && 'text-destructive')}
                      title={r.downloaded ? `${r.name} · Ya lo descargaste (está en el Histórico)` : r.name}
                    >
                      {r.name}
                    </span>
                    {r.downloaded ? (
                      <Badge variant="outline" className="border-destructive/50 text-destructive shrink-0">
                        Ya bajado
                      </Badge>
                    ) : null}
                    {r.rating ? <RatingBadge rating={r.rating} className="shrink-0" /> : null}
                  </div>
                  <MediaInfo entry={r} />
                  <div className="text-muted-foreground tabular text-xs sm:hidden">
                    {formatBytes(r.size)} · {r.sources} fuentes ({r.completeSources} completas)
                  </div>
                </TableCell>
                <TableCell className="tabular hidden text-right sm:table-cell">{formatBytes(r.size)}</TableCell>
                <TableCell className="hidden sm:table-cell">
                  <SourcesBar sources={r.sources} complete={r.completeSources} />
                </TableCell>
                <TableCell className="hidden md:table-cell">
                  <Badge variant="outline">{fileTypeLabel(r.fileType)}</Badge>
                </TableCell>
                <TableCell className="pr-4">
                  <div className="flex justify-end gap-1">
                    {hasInfo(r) ? (
                      <Button
                        size="icon-sm"
                        variant="ghost"
                        className="text-primary relative"
                        onClick={() => setInfoFor(r)}
                        aria-label="Ver información adicional"
                        title={r.comments > 0 ? `Información adicional y ${r.comments} comentarios` : 'Información adicional'}
                      >
                        <FileText />
                        {r.comments > 0 ? (
                          <span className="bg-primary text-primary-foreground absolute -top-0.5 -right-0.5 min-w-3.5 rounded-full px-0.5 text-[9px] leading-3.5">
                            {r.comments > 9 ? '9+' : r.comments}
                          </span>
                        ) : null}
                      </Button>
                    ) : (
                      <Button
                        size="icon-sm"
                        variant="ghost"
                        className="text-muted-foreground"
                        onClick={() => setInfoFor(r)}
                        aria-label="Comentarios"
                        title="Buscar comentarios en Kad"
                      >
                        <MessageSquare />
                      </Button>
                    )}
                    <Button
                      size="icon-sm"
                      variant="ghost"
                      onClick={() => copyText(r.link)}
                      aria-label="Copiar enlace ed2k"
                    >
                      <Copy />
                    </Button>
                    {r.known ? (
                      <Button size="sm" variant="ghost" disabled aria-label="En cola">
                        <Check /> <span className="hidden sm:inline">En cola</span>
                      </Button>
                    ) : (
                      <Button
                        size="sm"
                        onClick={() => download.mutate(r)}
                        disabled={download.isPending}
                        aria-label="Descargar"
                      >
                        <Download /> <span className="hidden sm:inline">Descargar</span>
                      </Button>
                    )}
                  </div>
                </TableCell>
              </TableRow>
            ))}
          </TableBody>
        </Table>
      )}
      <CommentsDialog
        file={infoFor}
        editable={!!infoFor?.known}
        extra={infoFor ? <ExtraInfo entry={infoFor} /> : null}
        onClose={() => setInfoFor(null)}
      />
    </Card>
  )
}

/** True when the result carries anything beyond name, size and sources. */
function hasInfo(r: SearchEntry): boolean {
  return Boolean(
    r.artist || r.album || r.title || r.lengthSecs || r.bitrate || r.codec || r.rating || r.format || r.comments > 0,
  )
}

/** The extra information a result carried, as a list. */
function ExtraInfo({ entry: r }: { entry: SearchEntry }) {
  const rows: [string, React.ReactNode][] = [
    ['Título', r.title],
    ['Artista', r.artist],
    ['Álbum', r.album],
    ['Duración', r.lengthSecs ? formatDuration(r.lengthSecs) : null],
    ['Bitrate', r.bitrate ? `${r.bitrate} kbps` : null],
    ['Códec', r.codec],
    ['Formato', r.format],
    ['Tipo', r.fileType ? fileTypeLabel(r.fileType) : null],
    ['Tamaño', formatBytes(r.size)],
    ['Fuentes', `${r.sources} (${r.completeSources} completas)`],
    ['Valoración del servidor', r.rating ? <RatingBadge rating={r.rating} /> : null],
  ]
  const shown = rows.filter(([, v]) => v !== null && v !== undefined && v !== '')
  return (
    <dl className="bg-muted/40 grid grid-cols-[auto_1fr] gap-x-4 gap-y-1.5 rounded-md border p-3 text-sm">
      {shown.map(([k, v]) => (
        <div key={k} className="contents">
          <dt className="text-muted-foreground">{k}</dt>
          <dd className="min-w-0 break-words">{v}</dd>
        </div>
      ))}
    </dl>
  )
}

function MediaInfo({ entry: r }: { entry: SearchEntry }) {
  const bits = [
    r.artist,
    formatDuration(r.lengthSecs),
    r.bitrate ? `${r.bitrate} kbps` : null,
    r.codec,
  ].filter(Boolean)
  if (bits.length === 0) return null
  return <div className="text-muted-foreground truncate text-xs">{bits.join(' · ')}</div>
}
