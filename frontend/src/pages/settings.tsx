import { useMemo, useState, type ReactNode } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { FolderOpen, FolderPlus, FolderSearch, Lock, RotateCcw, Save, Smartphone, Trash2, TriangleAlert } from 'lucide-react'
import { toast } from 'sonner'

import { FolderPicker } from '@/components/folder-picker'
import { PageHeader } from '@/components/page'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
import { Separator } from '@/components/ui/separator'
import { Switch } from '@/components/ui/switch'
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip'
import {
  androidApp,
  api,
  type ObfuscationMode,
  type SettingKey,
  type Settings,
  type SettingsView,
  type UpnpStatus,
} from '@/lib/api'
import { useFileOpener } from '@/lib/open-file'
import { toastError } from '@/lib/mutations'
import { cn } from '@/lib/utils'

export function SettingsPage() {
  const query = useQuery({ queryKey: ['settings'], queryFn: api.settings })
  if (!query.data) {
    return (
      <div className="p-4 md:p-6">
        <PageHeader title="Configuración" description="Cargando…" />
      </div>
    )
  }
  // Remount with fresh values whenever the saved settings change.
  return <SettingsForm key={JSON.stringify(query.data.values)} view={query.data} />
}

function changedFields(draft: Settings, saved: Settings): Partial<Settings> {
  const out: Partial<Settings> = {}
  for (const k of Object.keys(saved) as SettingKey[]) {
    if (JSON.stringify(draft[k]) !== JSON.stringify(saved[k])) {
      ;(out as Record<string, unknown>)[k] = draft[k]
    }
  }
  return out
}

/** What the router said, under the UPnP option. */
function UpnpLine() {
  const security = useQuery({ queryKey: ['security'], queryFn: api.security })
  const s: UpnpStatus | undefined = security.data?.upnp
  if (!s || s.state === 'off') return null
  const text =
    s.state === 'searching'
      ? 'Buscando el router…'
      : s.state === 'open'
        ? `Abiertos en el router (${s.router}): TCP ${s.tcpPort}${s.udpPort ? ` y UDP ${s.udpPort}` : ''}${
            s.externalIp ? ` · IP pública ${s.externalIp}` : ''
          }`
        : s.error
  return (
    <p
      className={cn(
        'text-xs',
        s.state === 'open' ? 'text-success' : s.state === 'failed' ? 'text-destructive' : 'text-muted-foreground',
      )}
      role="status"
    >
      {text}
    </p>
  )
}

/** Where finished downloads go: chosen by browsing, opened from here. */
function DownloadsFolderCard({
  value,
  saved,
  locked,
  onChange,
}: {
  value: string
  saved: string
  locked: boolean
  onChange: (dir: string) => void
}) {
  const opener = useFileOpener()
  const [picking, setPicking] = useState(false)
  const onPhone = androidApp?.downloadsDir?.()
  return (
    <Card>
      <CardHeader>
        <CardTitle className="flex items-center gap-2">
          Carpeta de descargas {locked && !onPhone ? <LockBadge /> : null}
        </CardTitle>
        <CardDescription>
          Donde quedan los archivos terminados. Ábrelos con doble clic en Transferencias o en Histórico.
        </CardDescription>
      </CardHeader>
      <CardContent className="space-y-3">
        {onPhone ? (
          <div className="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
            <div className="flex items-center gap-2 text-sm font-medium">
              <Smartphone className="text-muted-foreground size-4 shrink-0" /> {onPhone}
            </div>
            <Button variant="outline" onClick={() => androidApp?.openAppSettings?.()}>
              <FolderOpen /> Cambiar carpeta
            </Button>
          </div>
        ) : (
          <>
            <div className="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
              <code className="text-xs break-all">{value}</code>
              <div className="flex shrink-0 gap-2">
                {opener.canOpenFolder && value === saved ? (
                  <Button variant="outline" onClick={() => void opener.openFolder()}>
                    <FolderOpen /> Abrir
                  </Button>
                ) : null}
                <Button variant="outline" disabled={locked} onClick={() => setPicking(true)}>
                  <FolderSearch /> Elegir carpeta
                </Button>
              </div>
            </div>
            {value !== saved ? (
              <p className="text-muted-foreground text-xs">
                Al guardar, lo que termine a partir de ahora irá a la carpeta nueva. Lo ya descargado se queda en{' '}
                <code>{saved}</code>; si quieres seguir compartiéndolo, añádela en Carpetas compartidas.
              </p>
            ) : null}
            <FolderPicker
              open={picking}
              title="Carpeta de descargas"
              description="Elige dónde guardar los archivos terminados. Son las carpetas del equipo donde funciona rustmule."
              start={value}
              onClose={() => setPicking(false)}
              onPick={(dir) => {
                onChange(dir)
                setPicking(false)
              }}
            />
          </>
        )}
      </CardContent>
    </Card>
  )
}

/** ed2k:// links clicked in the browser: Windows needs rustmule registered
 *  for them; the Android app already is. Hidden elsewhere (Docker, a phone
 *  using the computer's rustmule). */
function LinksCard() {
  const queryClient = useQueryClient()
  const client = useQuery({ queryKey: ['client'], queryFn: api.client, staleTime: Infinity })
  const set = useMutation({
    mutationFn: (on: boolean) => api.setLinkHandler(on),
    onSuccess: (_, on) => {
      toast.success(on ? 'Los enlaces ed2k se abrirán con rustmule' : 'rustmule ya no abre los enlaces ed2k')
      void queryClient.invalidateQueries({ queryKey: ['client'] })
    },
    onError: toastError,
  })
  const handler = client.data?.linkHandler
  if (handler === undefined && !androidApp) return null
  return (
    <Card>
      <CardHeader>
        <CardTitle>Enlaces ed2k</CardTitle>
        <CardDescription>
          Pulsa un enlace <code className="text-xs">ed2k://</code> en cualquier página web y la descarga se añade a
          rustmule.
        </CardDescription>
      </CardHeader>
      <CardContent>
        {androidApp ? (
          <p className="text-muted-foreground text-sm">
            Ya está listo: al tocar un enlace ed2k, el navegador te ofrecerá abrirlo con rustmule.
          </p>
        ) : (
          <div className="flex items-center justify-between gap-4">
            <div className="space-y-1">
              <Label htmlFor="link-handler">Abrir los enlaces ed2k con rustmule</Label>
              <p className="text-muted-foreground text-xs">
                El navegador preguntará la primera vez si quieres abrir rustmule. Si usas eMule, los enlaces pasarán a
                abrirse con rustmule en vez de con él.
              </p>
            </div>
            <Switch
              id="link-handler"
              checked={!!handler}
              disabled={set.isPending}
              onCheckedChange={(v) => set.mutate(v)}
            />
          </div>
        )}
      </CardContent>
    </Card>
  )
}

function SettingsForm({ view }: { view: SettingsView }) {
  const queryClient = useQueryClient()
  const [draft, setDraft] = useState<Settings>(view.values)
  const [newDir, setNewDir] = useState('')
  const [pickingShared, setPickingShared] = useState(false)

  const saved = view.values
  const changes = useMemo(() => changedFields(draft, saved), [draft, saved])
  const dirty = Object.keys(changes).length > 0

  const save = useMutation({
    mutationFn: () => api.updateSettings(changes),
    onSuccess: (v) => {
      queryClient.setQueryData(['settings'], v)
      toast.success(
        v.restartRequired.length > 0
          ? 'Guardado. Algunos cambios se aplicarán al reiniciar rustmule.'
          : 'Configuración guardada',
      )
    },
    onError: toastError,
  })

  const locked = (k: SettingKey) => view.locked.includes(k)
  const set = <K extends SettingKey>(k: K, v: Settings[K]) => setDraft((d) => ({ ...d, [k]: v }))
  const num = (
    k: 'tcpPort' | 'maxPeerConnections' | 'maxSessionsPerFile' | 'uploadLimitKbps' | 'uploadSlots',
    raw: string,
  ) => {
    const v = Number(raw.replace(/\D/g, ''))
    if (Number.isFinite(v)) set(k, v)
  }

  const { limits, fixed } = view
  const portOk = draft.tcpPort >= limits.portMin && draft.tcpPort <= 65535
  const connOk = draft.maxPeerConnections >= limits.maxConnections[0] && draft.maxPeerConnections <= limits.maxConnections[1]
  const sessOk =
    draft.maxSessionsPerFile >= limits.sessionsPerFile[0] && draft.maxSessionsPerFile <= limits.sessionsPerFile[1]
  const nickOk = draft.nickname.trim().length > 0 && draft.nickname.trim().length <= limits.nickMaxChars
  const upLimitOk = draft.uploadLimitKbps >= limits.uploadLimit[0] && draft.uploadLimitKbps <= limits.uploadLimit[1]
  const upSlotsOk = draft.uploadSlots >= limits.uploadSlots[0] && draft.uploadSlots <= limits.uploadSlots[1]
  const valid = portOk && connOk && sessOk && nickOk && upLimitOk && upSlotsOk

  const addDir = (raw: string) => {
    const d = raw.trim()
    if (!d) return
    // Absolute: /shared/musica (Docker, Linux) or C:\Música (Windows).
    if (!d.startsWith('/') && !/^[A-Za-z]:[\\/]/.test(d) && !d.startsWith('\\\\')) {
      toast.error('Usa una ruta completa, o pulsa «Elegir carpeta» para buscarla')
      return
    }
    if (!draft.sharedDirs.includes(d)) set('sharedDirs', [...draft.sharedDirs, d])
    setNewDir('')
  }

  return (
    <div className="space-y-6 p-4 pb-24 md:p-6 md:pb-24">
      <PageHeader
        title="Configuración"
        description="Ajustes habituales. Los marcados con candado los fija la instalación (docker-compose.yml, rustmule.env o la app del móvil) y no se pueden cambiar desde aquí."
      />

      <Card>
        <CardHeader>
          <CardTitle>General</CardTitle>
        </CardHeader>
        <CardContent className="space-y-5">
          <Field
            label="Nick"
            hint={`Lo ven el servidor y los demás clientes. Máximo ${limits.nickMaxChars} caracteres. Se aplica al reconectar.`}
            locked={locked('nickname')}
            error={!nickOk ? 'Escribe un nick' : undefined}
          >
            <Input
              value={draft.nickname}
              maxLength={limits.nickMaxChars}
              onChange={(e) => set('nickname', e.target.value)}
              disabled={locked('nickname')}
              className="max-w-xs"
            />
          </Field>
          <Separator />
          <ToggleField
            label="Conectar al arrancar"
            hint="Conecta al mejor servidor al iniciar y vuelve a conectar si se cae la conexión."
            checked={draft.autoConnect}
            onChange={(v) => set('autoConnect', v)}
            locked={locked('autoConnect')}
          />
        </CardContent>
      </Card>

      <DownloadsFolderCard
        value={draft.incomingDir}
        saved={saved.incomingDir}
        locked={locked('incomingDir')}
        onChange={(d) => set('incomingDir', d)}
      />
      <LinksCard />

      <Card>
        <CardHeader>
          <CardTitle>Red</CardTitle>
          <CardDescription>Conexiones con otros clientes.</CardDescription>
        </CardHeader>
        <CardContent className="space-y-5">
          <Field
            label="Puerto TCP"
            hint={
              fixed.portFromVpn
                ? 'Lo asigna la VPN y rustmule lo sigue automáticamente.'
                : locked('tcpPort')
                  ? 'Tiene que coincidir con el puerto publicado en docker-compose y redirigido en tu router.'
                  : 'Redirígelo en el router para tener HighID. Se aplica al momento.'
            }
            locked={locked('tcpPort')}
            error={!portOk ? `Entre ${limits.portMin} y 65535` : undefined}
          >
            <Input
              inputMode="numeric"
              value={String(draft.tcpPort)}
              onChange={(e) => num('tcpPort', e.target.value)}
              disabled={locked('tcpPort')}
              className="w-32"
            />
          </Field>
          <ToggleField
            label="Abrir los puertos con UPnP"
            hint={
              locked('upnp') && (fixed.requireInterface || fixed.portFromVpn)
                ? 'Con la VPN no se usa: el puerto lo abre la VPN, y UPnP abriría el router de casa fuera del túnel.'
                : 'Pide al router que abra el puerto TCP (y el UDP de Kad) hacia este equipo, para tener HighID sin tocar el router. Solo esos puertos, nunca el de esta web. Se cierran al desactivarlo o al salir.'
            }
            checked={draft.upnp}
            onChange={(v) => set('upnp', v)}
            locked={locked('upnp')}
          />
          {view.values.upnp ? <UpnpLine /> : null}
          <Separator />
          <Field
            label="Conexiones simultáneas"
            hint="Conexiones salientes a otros clientes, en total."
            locked={locked('maxPeerConnections')}
            error={!connOk ? `Entre ${limits.maxConnections[0]} y ${limits.maxConnections[1]}` : undefined}
          >
            <Input
              inputMode="numeric"
              value={String(draft.maxPeerConnections)}
              onChange={(e) => num('maxPeerConnections', e.target.value)}
              disabled={locked('maxPeerConnections')}
              className="w-32"
            />
          </Field>
          <Field
            label="Fuentes simultáneas por descarga"
            hint="Con cuántos clientes se baja a la vez cada fichero."
            locked={locked('maxSessionsPerFile')}
            error={!sessOk ? `Entre ${limits.sessionsPerFile[0]} y ${limits.sessionsPerFile[1]}` : undefined}
          >
            <Input
              inputMode="numeric"
              value={String(draft.maxSessionsPerFile)}
              onChange={(e) => num('maxSessionsPerFile', e.target.value)}
              disabled={locked('maxSessionsPerFile')}
              className="w-32"
            />
          </Field>
        </CardContent>
      </Card>

      <Card>
        <CardHeader>
          <CardTitle>Privacidad</CardTitle>
        </CardHeader>
        <CardContent className="space-y-5">
          <Field
            label="Ofuscación de protocolo"
            hint="Cifra el tráfico frente a tu proveedor de Internet."
            locked={locked('obfuscation')}
          >
            <Select
              value={draft.obfuscation}
              onValueChange={(v) => set('obfuscation', v as ObfuscationMode)}
              disabled={locked('obfuscation')}
            >
              <SelectTrigger className="w-56">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="required">Obligatoria</SelectItem>
                <SelectItem value="preferred">Preferida</SelectItem>
              </SelectContent>
            </Select>
          </Field>
          {draft.obfuscation === 'preferred' && !locked('obfuscation') ? (
            <Warning>
              Con «Preferida» rustmule acepta servidores y clientes sin cifrar cuando no hay otra opción. Tu proveedor
              podría ver que usas eD2k y qué transfieres.
            </Warning>
          ) : null}
          <Separator />
          <ToggleField
            label="Nueva identidad en cada arranque"
            hint="Cambia tu user hash al iniciar para que nadie pueda enlazar tus sesiones. Al desactivarlo se conserva el actual."
            checked={draft.rotateUserHash}
            onChange={(v) => set('rotateUserHash', v)}
            locked={locked('rotateUserHash')}
            restart={view.restartRequired.includes('rotateUserHash')}
          />
        </CardContent>
      </Card>

      <Card>
        <CardHeader>
          <CardTitle>Subidas</CardTitle>
          <CardDescription>
            Lo que otros pueden bajarse de ti: los archivos completos de incoming y de las carpetas compartidas. Lo
            que estás descargando no se comparte.
          </CardDescription>
        </CardHeader>
        <CardContent className="space-y-5">
          <ToggleField
            label="Compartir mis archivos"
            hint="Los anuncia al servidor y en Kad, y los sirve solo a clientes con conexión cifrada. Nadie puede ver la lista completa."
            checked={draft.shareFiles}
            onChange={(v) => set('shareFiles', v)}
            locked={locked('shareFiles')}
          />
          <Separator />
          <Field
            label="Límite de subida (KB/s)"
            hint="Velocidad máxima para todas las subidas juntas. 0 quita el límite. Se aplica al momento."
            locked={locked('uploadLimitKbps')}
            error={!upLimitOk ? `Entre ${limits.uploadLimit[0]} y ${limits.uploadLimit[1]}` : undefined}
          >
            <Input
              inputMode="numeric"
              value={String(draft.uploadLimitKbps)}
              onChange={(e) => num('uploadLimitKbps', e.target.value)}
              disabled={locked('uploadLimitKbps') || !draft.shareFiles}
              className="w-32"
            />
          </Field>
          <Field
            label="Conexiones de subida"
            hint="Cuántos clientes pueden bajarse algo de ti a la vez. El resto espera en la cola."
            locked={locked('uploadSlots')}
            error={!upSlotsOk ? `Entre ${limits.uploadSlots[0]} y ${limits.uploadSlots[1]}` : undefined}
          >
            <Input
              inputMode="numeric"
              value={String(draft.uploadSlots)}
              onChange={(e) => num('uploadSlots', e.target.value)}
              disabled={locked('uploadSlots') || !draft.shareFiles}
              className="w-32"
            />
          </Field>
        </CardContent>
      </Card>

      <Card>
        <CardHeader>
          <CardTitle>Red Kad</CardTitle>
          <CardDescription>La red sin servidores de eMule. Los nodos se importan en la página «Kad».</CardDescription>
        </CardHeader>
        <CardContent className="space-y-5">
          <ToggleField
            label="Conectar a Kad"
            hint="Busca y encuentra fuentes en Kad, solo como cliente y solo con nodos que admiten cifrado. Usa el mismo puerto UDP."
            checked={draft.kadEnabled}
            onChange={(v) => set('kadEnabled', v)}
            locked={locked('kadEnabled')}
          />
        </CardContent>
      </Card>

      <Card>
        <CardHeader>
          <CardTitle>Auditoría</CardTitle>
          <CardDescription>Registro de lo que hace rustmule, visible en la página «Registro».</CardDescription>
        </CardHeader>
        <CardContent className="space-y-5">
          <ToggleField
            label="Registro de auditoría"
            hint="Guarda conexiones, errores y bloqueos en audit.log dentro de la carpeta de configuración (máx. 10 MB, rota solo) y los muestra en vivo."
            checked={draft.auditLog}
            onChange={(v) => set('auditLog', v)}
            locked={locked('auditLog')}
          />
          <ToggleField
            label="Detalle de protocolo"
            hint="Añade los pasos internos de cada conexión (handshakes, sesiones con clientes). Útil para diagnosticar; genera mucho más texto."
            checked={draft.auditVerbose}
            onChange={(v) => set('auditVerbose', v)}
            locked={locked('auditVerbose') || !draft.auditLog}
          />
          {draft.auditLog ? (
            <Warning>
              El registro contiene IPs de servidores y clientes y nombres de archivos. Queda en tu disco sin cifrar:
              apágalo cuando no lo necesites si te preocupa que alguien con acceso al equipo vea tu actividad.
            </Warning>
          ) : null}
        </CardContent>
      </Card>

      <Card>
        <CardHeader>
          <CardTitle>Carpetas compartidas</CardTitle>
          <CardDescription>
            La carpeta de descargas (<code className="text-xs">{draft.incomingDir}</code>) siempre se incluye. Para
            compartir otra, pulsa «Elegir carpeta». Con Docker, móntala antes en docker-compose.yml (por ejemplo{' '}
            <code className="text-xs">- D:/Musica:/shared/musica:ro</code>).
          </CardDescription>
        </CardHeader>
        <CardContent className="space-y-3">
          {locked('sharedDirs') ? <LockedNote /> : null}
          {draft.sharedDirs.length === 0 ? (
            <p className="text-muted-foreground text-sm">Ninguna carpeta extra.</p>
          ) : (
            <ul className="divide-y rounded-md border">
              {draft.sharedDirs.map((d) => (
                <li key={d} className="flex items-center gap-2 px-3 py-2">
                  <code className="flex-1 truncate text-xs">{d}</code>
                  <Button
                    size="icon-sm"
                    variant="ghost"
                    aria-label={`Quitar ${d}`}
                    disabled={locked('sharedDirs')}
                    onClick={() =>
                      set(
                        'sharedDirs',
                        draft.sharedDirs.filter((x) => x !== d),
                      )
                    }
                  >
                    <Trash2 />
                  </Button>
                </li>
              ))}
            </ul>
          )}
          <div className="flex flex-wrap gap-2">
            <Button
              variant="outline"
              onClick={() => setPickingShared(true)}
              disabled={locked('sharedDirs') || draft.sharedDirs.length >= limits.maxSharedDirs}
            >
              <FolderSearch /> Elegir carpeta
            </Button>
            <form
              className="flex min-w-0 flex-1 gap-2"
              onSubmit={(e) => {
                e.preventDefault()
                addDir(newDir)
              }}
            >
              <Input
                value={newDir}
                onChange={(e) => setNewDir(e.target.value)}
                placeholder="o escribe la ruta"
                aria-label="Ruta de la carpeta que compartir"
                className="max-w-sm font-mono text-xs"
                disabled={locked('sharedDirs') || draft.sharedDirs.length >= limits.maxSharedDirs}
              />
              <Button type="submit" variant="outline" disabled={locked('sharedDirs') || !newDir.trim()}>
                <FolderPlus /> Añadir
              </Button>
            </form>
          </div>
          <FolderPicker
            open={pickingShared}
            title="Compartir una carpeta"
            description="Todo lo que haya dentro se compartirá con los demás. Son las carpetas del equipo donde funciona rustmule."
            onClose={() => setPickingShared(false)}
            onPick={(dir) => {
              addDir(dir)
              setPickingShared(false)
            }}
          />
          <p className="text-muted-foreground text-xs">
            Por seguridad no se aceptan carpetas del sistema ni las que contengan la configuración o los temporales.
          </p>
        </CardContent>
      </Card>

      <Card>
        <CardHeader>
          <CardTitle className="flex items-center gap-2">
            <Lock className="size-4" /> Carpetas de rustmule
          </CardTitle>
          <CardDescription>Las fija la instalación. No se cambian desde aquí.</CardDescription>
        </CardHeader>
        <CardContent>
          <dl className="grid gap-x-6 gap-y-2 text-sm sm:grid-cols-[auto_1fr]">
            <dt className="text-muted-foreground">Temporales</dt>
            <dd className="font-mono text-xs break-all">{fixed.tempDir}</dd>
            <dt className="text-muted-foreground">Configuración</dt>
            <dd className="font-mono text-xs break-all">{fixed.dataDir}</dd>
            <dt className="text-muted-foreground">Interfaz VPN obligatoria</dt>
            <dd className="text-xs">{fixed.requireInterface ?? 'ninguna (sin VPN)'}</dd>
          </dl>
        </CardContent>
      </Card>

      <div
        className={cn(
          'bg-background/95 fixed inset-x-0 bottom-8 z-20 border-t backdrop-blur transition-transform md:left-56',
          dirty ? 'translate-y-0' : 'pointer-events-none translate-y-[200%]',
        )}
      >
        <div className="flex items-center gap-3 px-4 py-3 md:px-6">
          <span className="text-sm">
            {Object.keys(changes).length === 1 ? '1 cambio sin guardar' : `${Object.keys(changes).length} cambios sin guardar`}
          </span>
          <div className="ml-auto flex gap-2">
            <Button variant="ghost" onClick={() => setDraft(saved)} disabled={save.isPending}>
              <RotateCcw /> Descartar
            </Button>
            <Button onClick={() => save.mutate()} disabled={!valid || save.isPending}>
              <Save /> Guardar
            </Button>
          </div>
        </div>
      </div>
    </div>
  )
}

function LockBadge() {
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <Badge variant="outline" className="text-muted-foreground">
          <Lock /> Fijado
        </Badge>
      </TooltipTrigger>
      <TooltipContent className="max-w-64">
        Lo fija una variable de entorno (en docker-compose.yml, en rustmule.env o la app del móvil). Quítala allí para gestionarlo desde esta página.
      </TooltipContent>
    </Tooltip>
  )
}

function LockedNote() {
  return (
    <p className="text-muted-foreground flex items-center gap-2 text-sm">
      <LockBadge /> Esta lista la fija una variable de entorno.
    </p>
  )
}

function Field({
  label,
  hint,
  locked,
  error,
  children,
}: {
  label: string
  hint?: ReactNode
  locked?: boolean
  error?: string
  children: ReactNode
}) {
  return (
    <div className="grid gap-2 sm:grid-cols-[16rem_1fr] sm:items-start sm:gap-6">
      <div className="space-y-1">
        <Label className="flex items-center gap-2">
          {label} {locked ? <LockBadge /> : null}
        </Label>
        {hint ? <p className="text-muted-foreground text-xs">{hint}</p> : null}
      </div>
      <div className="space-y-1">
        {children}
        {error ? <p className="text-destructive text-xs">{error}</p> : null}
      </div>
    </div>
  )
}

function ToggleField({
  label,
  hint,
  checked,
  onChange,
  locked,
  restart,
}: {
  label: string
  hint: string
  checked: boolean
  onChange: (v: boolean) => void
  locked?: boolean
  restart?: boolean
}) {
  return (
    <div className="flex items-start justify-between gap-6">
      <div className="space-y-1">
        <Label className="flex flex-wrap items-center gap-2">
          {label} {locked ? <LockBadge /> : null}
          {restart ? <Badge variant="warning">Se aplica al reiniciar</Badge> : null}
        </Label>
        <p className="text-muted-foreground max-w-xl text-xs">{hint}</p>
      </div>
      <Switch checked={checked} onCheckedChange={onChange} disabled={locked} aria-label={label} />
    </div>
  )
}

function Warning({ children }: { children: ReactNode }) {
  return (
    <div className="border-warning/40 bg-warning/10 flex gap-2 rounded-md border p-3 text-sm">
      <TriangleAlert className="text-warning mt-0.5 size-4 shrink-0" />
      <div>{children}</div>
    </div>
  )
}
