import { ShieldAlert } from 'lucide-react'

import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import type { FileOpener } from '@/lib/open-file'

/** Warns before opening a program from the network. */
export function ProgramWarning({ opener }: { opener: FileOpener }) {
  const f = opener.confirming
  return (
    <Dialog open={!!f} onOpenChange={(o) => !o && opener.cancel()}>
      <DialogContent>
        <DialogHeader>
          <DialogTitle className="flex items-center gap-2">
            <ShieldAlert className="text-destructive size-5" /> Esto es un programa
          </DialogTitle>
          <DialogDescription className="break-all">{f?.name}</DialogDescription>
        </DialogHeader>
        <p className="text-sm">
          Al abrirlo, se ejecuta. Los programas descargados de esta red pueden llevar virus, y es típico que un
          «vídeo» o una «película» sea en realidad un programa. Ábrelo solo si sabes qué es y confías en él.
        </p>
        <DialogFooter>
          <Button variant="outline" onClick={opener.cancel}>
            No abrir
          </Button>
          <Button variant="destructive" onClick={opener.confirm}>
            Abrir de todas formas
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}
