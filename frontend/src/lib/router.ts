import { useEffect, useState } from 'react'

export const PAGES = ['servidores', 'buscar', 'transferencias', 'historico', 'subidas', 'compartidos', 'kad', 'seguridad', 'registro', 'configuracion'] as const
export type Page = (typeof PAGES)[number]

function readPage(): Page {
  const hash = window.location.hash.replace(/^#\/?/, '')
  return (PAGES as readonly string[]).includes(hash) ? (hash as Page) : 'servidores'
}

/** Tiny hash router: `#/buscar` etc. Survives reloads, needs no server config. */
export function usePage(): [Page, (p: Page) => void] {
  const [page, setPage] = useState<Page>(readPage)

  useEffect(() => {
    const onHash = () => setPage(readPage())
    window.addEventListener('hashchange', onHash)
    return () => window.removeEventListener('hashchange', onHash)
  }, [])

  const navigate = (p: Page) => {
    window.location.hash = `/${p}`
  }
  return [page, navigate]
}
