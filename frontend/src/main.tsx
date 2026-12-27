import { StrictMode } from 'react'
import { createRoot } from 'react-dom/client'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'

import App from '@/App'
import { LoginGate } from '@/components/login-gate'
import { Toaster } from '@/components/ui/sonner'
import { TooltipProvider } from '@/components/ui/tooltip'
import { EventsProvider } from '@/lib/events'
import { SearchTabsProvider } from '@/lib/search-tabs'
import { ThemeProvider } from '@/lib/theme'
import './index.css'

const queryClient = new QueryClient({
  defaultOptions: {
    // Freshness comes from WebSocket events, not polling.
    queries: { staleTime: 30_000, refetchOnWindowFocus: false },
  },
})

const root = document.getElementById('root')
if (!root) throw new Error('missing #root')

createRoot(root).render(
  <StrictMode>
    <ThemeProvider>
      <LoginGate>
        <QueryClientProvider client={queryClient}>
          <EventsProvider>
            <TooltipProvider>
              <SearchTabsProvider>
                <App />
              </SearchTabsProvider>
            </TooltipProvider>
          </EventsProvider>
          <Toaster richColors position="bottom-right" />
        </QueryClientProvider>
      </LoginGate>
    </ThemeProvider>
  </StrictMode>,
)
