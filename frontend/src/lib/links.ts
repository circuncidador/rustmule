import { useEffect } from 'react'
import { useQueryClient } from '@tanstack/react-query'
import { toast } from 'sonner'

import { api } from '@/lib/api'
import { toastError } from '@/lib/mutations'

// An ed2k:// link clicked in a browser reaches rustmule as `?ed2k=<link>` in
// the address: Windows (rustmule.exe registered for ed2k links) and the
// Android app open the web that way. The web adds it, so it works with a
// password too, the same as pasting it in Buscar.

/** The link in the address, taken out of it. */
function takeLinkFromAddress(): string | null {
  if (typeof window === 'undefined') return null
  const url = new URL(window.location.href)
  const link = url.searchParams.get('ed2k')
  if (!link) return null
  url.searchParams.delete('ed2k')
  window.history.replaceState(null, '', url.toString())
  return link.trim().toLowerCase().startsWith('ed2k://') ? link.trim() : null
}

/** Adds the link the page was opened with, and shows Transferencias. */
export function useLinkFromAddress() {
  const queryClient = useQueryClient()
  useEffect(() => {
    // Read here, not when the page loads: if it first asks for the password,
    // it reloads, and the link has to still be in the address then.
    const link = takeLinkFromAddress()
    if (!link) return
    window.location.hash = '/transferencias'
    api
      .addDownloadLink(link)
      .then((d) => {
        toast.success(`Descarga añadida: ${d.name}`)
        void queryClient.invalidateQueries({ queryKey: ['downloads'] })
      })
      .catch(toastError)
  }, [queryClient])
}
