import { AppShell } from '@/components/app-shell'
import { useLinkFromAddress } from '@/lib/links'
import { usePage } from '@/lib/router'
import { HistoryPage } from '@/pages/history'
import { KadPage } from '@/pages/kad'
import { LogsPage } from '@/pages/logs'
import { SearchPage } from '@/pages/search'
import { SecurityPage } from '@/pages/security'
import { SettingsPage } from '@/pages/settings'
import { ServersPage } from '@/pages/servers'
import { SharedPage } from '@/pages/shared'
import { TransfersPage } from '@/pages/transfers'
import { UploadsPage } from '@/pages/uploads'

export default function App() {
  const [page, navigate] = usePage()
  useLinkFromAddress()

  return (
    <AppShell page={page} onNavigate={navigate}>
      {page === 'servidores' && <ServersPage />}
      {page === 'buscar' && <SearchPage />}
      {page === 'transferencias' && <TransfersPage />}
      {page === 'historico' && <HistoryPage />}
      {page === 'subidas' && <UploadsPage />}
      {page === 'compartidos' && <SharedPage />}
      {page === 'seguridad' && <SecurityPage />}
      {page === 'kad' && <KadPage />}
      {page === 'registro' && <LogsPage />}
      {page === 'configuracion' && <SettingsPage />}
    </AppShell>
  )
}
