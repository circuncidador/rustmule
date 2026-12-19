import { toast } from 'sonner'

/** Shows a toast for a failed API call. */
export function toastError(e: unknown) {
  toast.error(e instanceof Error ? e.message : String(e))
}

export async function copyText(text: string, what = 'Enlace') {
  try {
    await navigator.clipboard.writeText(text)
    toast.success(`${what} copiado`)
  } catch {
    toast.error('No se pudo copiar al portapapeles')
  }
}
