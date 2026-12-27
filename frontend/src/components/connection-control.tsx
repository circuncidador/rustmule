import { useState } from 'react'
import { Loader2, Lock, LockOpen, Plug, PlugZap, Unplug } from 'lucide-react'

import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip'
import { api } from '@/lib/api'
import { useLive } from '@/lib/events'
import { toastError } from '@/lib/mutations'

export function ConnectionControl() {
  const { status } = useLive()
  const [busy, setBusy] = useState(false)
  const c = status?.connection

  const run = async (fn: () => Promise<void>) => {
    setBusy(true)
    try {
      await fn()
    } catch (e) {
      toastError(e)
    } finally {
      setBusy(false)
    }
  }

  if (!c || c.state === 'disconnected') {
    return (
      <div className="flex items-center gap-2">
        <Badge variant="outline" className="text-muted-foreground hidden sm:inline-flex">
          <Unplug /> Desconectado
        </Badge>
        <Button size="sm" disabled={busy || !status} onClick={() => run(() => api.connect())}>
          {busy ? <Loader2 className="animate-spin" /> : <Plug />}
          Conectar
        </Button>
      </div>
    )
  }

  if (c.state === 'connecting') {
    return (
      <div className="flex min-w-0 items-center gap-2">
        <Badge variant="warning">
          <Loader2 className="animate-spin" /> Conectando
        </Badge>
        <span className="text-muted-foreground hidden truncate text-sm sm:inline">{c.serverId}</span>
        <Button size="sm" variant="outline" disabled={busy} onClick={() => run(api.disconnect)}>
          Cancelar
        </Button>
      </div>
    )
  }

  return (
    <div className="flex min-w-0 items-center gap-2">
      <Tooltip>
        <TooltipTrigger asChild>
          <Badge variant={c.lowId ? 'warning' : 'success'}>
            <PlugZap /> {c.lowId ? 'LowID' : 'HighID'}
          </Badge>
        </TooltipTrigger>
        <TooltipContent className="max-w-72">
          {c.lowId
            ? `El servidor no pudo conectar a tu puerto TCP ${status?.tcpPort}. Abre/redirige ese puerto en el router y en Docker para obtener HighID.`
            : 'Tu puerto TCP es accesible desde fuera.'}
        </TooltipContent>
      </Tooltip>
      <span className="hidden items-center gap-1 truncate text-sm font-medium sm:inline-flex">
        {c.obfuscated ? (
          <Lock className="text-success size-3.5" aria-label="Conexión cifrada" />
        ) : (
          <LockOpen className="text-warning size-3.5" aria-label="Conexión sin cifrar" />
        )}
        {c.serverName ?? c.serverId}
      </span>
      <Button
        size="sm"
        variant="outline"
        disabled={busy}
        onClick={() => run(api.disconnect)}
        aria-label="Desconectar"
        title="Desconectar"
      >
        <Unplug className="sm:hidden" />
        <span className="hidden sm:inline">Desconectar</span>
      </Button>
    </div>
  )
}
