import { createContext, useContext, useEffect, useState, type ReactNode } from 'react'
import { useQueryClient } from '@tanstack/react-query'
import { toast } from 'sonner'

import { api, wsUrl, type EngineEvent, type LogEntry, type Status } from '@/lib/api'

/** Window events carrying audit log lines from the WebSocket to the log page. */
export const LOG_EVENT = 'rustmule:log'
export const LOG_RESYNC_EVENT = 'rustmule:log-resync'

interface LiveState {
  status: Status | null
  online: boolean
}

const LiveContext = createContext<LiveState>({ status: null, online: false })

/**
 * Keeps one WebSocket open to the backend. Status arrives inline; every other
 * event just invalidates the matching React Query cache so pages refetch.
 */
export function EventsProvider({ children }: { children: ReactNode }) {
  const queryClient = useQueryClient()
  const [state, setState] = useState<LiveState>({ status: null, online: false })

  useEffect(() => {
    let socket: WebSocket | null = null
    let retryMs = 1000
    let timer: ReturnType<typeof setTimeout> | undefined
    let stopped = false

    const refreshStatus = () =>
      api
        .status()
        .then((status) => setState((s) => ({ ...s, status })))
        .catch(() => {})

    const handle = (event: EngineEvent) => {
      switch (event.type) {
        case 'status': {
          const { type: _type, ...status } = event
          setState((s) => ({ ...s, status }))
          break
        }
        case 'serversChanged':
          void queryClient.invalidateQueries({ queryKey: ['servers'] })
          break
        case 'serverMessage':
          void queryClient.invalidateQueries({ queryKey: ['serverMessages'] })
          break
        case 'searchUpdated':
          void queryClient.invalidateQueries({ queryKey: ['search', event.id] })
          break
        case 'downloadsChanged':
          void queryClient.invalidateQueries({ queryKey: ['downloads'] })
          break
        case 'sharedChanged':
          void queryClient.invalidateQueries({ queryKey: ['shared'] })
          break
        case 'securityChanged':
          void queryClient.invalidateQueries({ queryKey: ['security'] })
          break
        case 'settingsChanged':
          void queryClient.invalidateQueries({ queryKey: ['settings'] })
          break
        case 'kadChanged':
          void queryClient.invalidateQueries({ queryKey: ['kad'] })
          break
        case 'historyChanged':
          void queryClient.invalidateQueries({ queryKey: ['history'] })
          break
        case 'commentsChanged':
          void queryClient.invalidateQueries({ queryKey: ['comments', event.hash] })
          void queryClient.invalidateQueries({ queryKey: ['search'] })
          break
        case 'uploadsChanged':
          void queryClient.invalidateQueries({ queryKey: ['uploads'] })
          void queryClient.invalidateQueries({ queryKey: ['shared'] })
          break
        case 'log':
          if (event.level === 'error') toast.error(event.message)
          else if (event.level === 'warn') toast.warning(event.message)
          break
        case 'logLine':
          window.dispatchEvent(new CustomEvent<LogEntry>(LOG_EVENT, { detail: event.data }))
          break
        case 'logResync':
          window.dispatchEvent(new CustomEvent(LOG_RESYNC_EVENT))
          break
        case 'resync':
          void queryClient.invalidateQueries()
          void refreshStatus()
          break
      }
    }

    const open = () => {
      socket = new WebSocket(wsUrl())
      socket.onopen = () => {
        retryMs = 1000
        setState((s) => ({ ...s, online: true }))
        void queryClient.invalidateQueries()
      }
      socket.onmessage = (msg) => {
        try {
          handle(JSON.parse(msg.data as string) as EngineEvent)
        } catch (e) {
          console.warn('bad event', e)
        }
      }
      socket.onclose = () => {
        setState((s) => ({ ...s, online: false }))
        if (!stopped) {
          timer = setTimeout(open, retryMs)
          retryMs = Math.min(retryMs * 2, 15000)
        }
      }
    }

    open()
    return () => {
      stopped = true
      clearTimeout(timer)
      socket?.close()
    }
  }, [queryClient])

  return <LiveContext.Provider value={state}>{children}</LiveContext.Provider>
}

// eslint-disable-next-line react-refresh/only-export-components
export function useLive() {
  return useContext(LiveContext)
}

// eslint-disable-next-line react-refresh/only-export-components
export function useIsConnected() {
  return useLive().status?.connection.state === 'connected'
}
