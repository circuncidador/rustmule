import { AppShell } from '@/components/app-shell'
import { usePage } from '@/lib/router'
import { SearchPage } from '@/pages/search'
import { ServersPage } from '@/pages/servers'
import { SharedPage } from '@/pages/shared'
import { TransfersPage } from '@/pages/transfers'

export default function App() {
  const [page, navigate] = usePage()

  return (
    <AppShell page={page} onNavigate={navigate}>
      {page === 'servidores' && <ServersPage />}
      {page === 'buscar' && <SearchPage />}
      {page === 'transferencias' && <TransfersPage />}
      {page === 'compartidos' && <SharedPage />}
    </AppShell>
  )
}
