import { useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { ArrowUp, Check, ChevronRight, Folder, HardDrive, House, LoaderCircle } from 'lucide-react'

import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import { Input } from '@/components/ui/input'
import { api } from '@/lib/api'

/**
 * Browse the folders of the computer where rustmule runs and pick one, so
 * nobody has to know or type a path. The browser's own folder dialog cannot
 * do this: it never tells a page the real path, and rustmule may run
 * somewhere else (Docker, the computer a phone is controlling).
 */
export function FolderPicker({
  open,
  title,
  description,
  start,
  onPick,
  onClose,
}: {
  open: boolean
  title: string
  description: string
  /** Folder to open first; the starting places when absent. */
  start?: string
  onPick: (path: string) => void
  onClose: () => void
}) {
  return (
    <Dialog open={open} onOpenChange={(o) => !o && onClose()}>
      <DialogContent className="flex max-h-[85vh] flex-col sm:max-w-xl">
        <DialogHeader>
          <DialogTitle>{title}</DialogTitle>
          <DialogDescription>{description}</DialogDescription>
        </DialogHeader>
        {/* Remounted on every opening: starts again from `start`. */}
        {open ? <Browser start={start} onPick={onPick} onClose={onClose} /> : null}
      </DialogContent>
    </Dialog>
  )
}

function Browser({
  start,
  onPick,
  onClose,
}: {
  start?: string
  onPick: (path: string) => void
  onClose: () => void
}) {
  const [path, setPath] = useState<string | undefined>(start)
  const [typed, setTyped] = useState(start ?? '')
  const query = useQuery({
    queryKey: ['folders', path ?? ''],
    queryFn: () => api.folders(path),
    retry: false,
  })
  const go = (p: string | undefined) => {
    setPath(p)
    setTyped(p ?? '')
  }
  const list = query.data
  const current = list?.path ?? null

  return (
    <>
      <form
        className="flex gap-2"
        onSubmit={(e) => {
          e.preventDefault()
          if (typed.trim()) go(typed.trim())
        }}
      >
        <Button
          type="button"
          variant="outline"
          size="icon"
          aria-label="Inicio: discos y carpetas principales"
          title="Inicio"
          onClick={() => go(undefined)}
        >
          <House />
        </Button>
        <Button
          type="button"
          variant="outline"
          size="icon"
          aria-label="Subir a la carpeta de arriba"
          title="Subir"
          disabled={!current}
          onClick={() => go(list?.parent ?? undefined)}
        >
          <ArrowUp />
        </Button>
        <Input
          value={typed}
          onChange={(e) => setTyped(e.target.value)}
          placeholder="Discos y carpetas principales"
          aria-label="Carpeta actual (puedes escribir una ruta y pulsar Intro)"
          className="font-mono text-xs"
        />
      </form>

      <div className="min-h-48 flex-1 overflow-y-auto rounded-md border">
        {query.isPending ? (
          <p className="text-muted-foreground flex items-center gap-2 p-4 text-sm">
            <LoaderCircle className="size-4 animate-spin" /> Cargando…
          </p>
        ) : query.isError ? (
          <div className="space-y-2 p-4 text-sm">
            <p className="text-destructive">{query.error.message}</p>
            <Button variant="outline" size="sm" onClick={() => go(undefined)}>
              Volver al inicio
            </Button>
          </div>
        ) : list && list.folders.length === 0 ? (
          <p className="text-muted-foreground p-4 text-sm">
            {current ? 'No hay carpetas dentro. Puedes elegir esta.' : 'No se ha encontrado ningún disco.'}
          </p>
        ) : (
          <ul className="divide-y">
            {list?.folders.map((f) => (
              <li key={f.path}>
                <button
                  type="button"
                  className="hover:bg-muted focus-visible:bg-muted flex w-full items-center gap-2 px-3 py-2 text-left text-sm outline-none"
                  onClick={() => go(f.path)}
                  title={f.path}
                >
                  {current ? (
                    <Folder className="text-muted-foreground size-4 shrink-0" />
                  ) : (
                    <HardDrive className="text-muted-foreground size-4 shrink-0" />
                  )}
                  <span className="flex-1 truncate">{f.name}</span>
                  {!current && f.name !== f.path ? (
                    <span className="text-muted-foreground truncate font-mono text-xs">{f.path}</span>
                  ) : null}
                  <ChevronRight className="text-muted-foreground size-4 shrink-0" />
                </button>
              </li>
            ))}
          </ul>
        )}
        {list?.truncated ? (
          <p className="text-muted-foreground border-t p-3 text-xs">
            Hay demasiadas carpetas para mostrarlas todas; escribe la ruta arriba.
          </p>
        ) : null}
      </div>

      <DialogFooter className="items-center gap-2 sm:justify-between">
        <p className="text-muted-foreground min-w-0 truncate font-mono text-xs" title={current ?? undefined}>
          {current ?? 'Entra en un disco o carpeta'}
        </p>
        <div className="flex gap-2">
          <Button variant="ghost" onClick={onClose}>
            Cancelar
          </Button>
          <Button disabled={!current} onClick={() => current && onPick(current)}>
            <Check /> Elegir esta carpeta
          </Button>
        </div>
      </DialogFooter>
    </>
  )
}
