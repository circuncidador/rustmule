import { createContext, useContext, useState, type ReactNode } from 'react'

export interface SearchTab {
  id: number
  text: string
}

interface SearchTabsState {
  tabs: SearchTab[]
  activeId: number | null
  add: (tab: SearchTab) => void
  close: (id: number) => void
  select: (id: number) => void
}

const Ctx = createContext<SearchTabsState | null>(null)

/** Keeps search tabs alive while the user moves between pages, like eMule. */
export function SearchTabsProvider({ children }: { children: ReactNode }) {
  const [tabs, setTabs] = useState<SearchTab[]>([])
  const [activeId, setActiveId] = useState<number | null>(null)

  const value: SearchTabsState = {
    tabs,
    activeId,
    add: (tab) => {
      setTabs((t) => [...t.filter((x) => x.id !== tab.id), tab].slice(-10))
      setActiveId(tab.id)
    },
    close: (id) => {
      setTabs((t) => {
        const next = t.filter((x) => x.id !== id)
        if (activeId === id) setActiveId(next.at(-1)?.id ?? null)
        return next
      })
    },
    select: setActiveId,
  }

  return <Ctx.Provider value={value}>{children}</Ctx.Provider>
}

// eslint-disable-next-line react-refresh/only-export-components
export function useSearchTabs() {
  const v = useContext(Ctx)
  if (!v) throw new Error('useSearchTabs outside SearchTabsProvider')
  return v
}
