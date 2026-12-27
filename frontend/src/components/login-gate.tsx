import { useEffect, useState, type FormEvent, type ReactNode } from 'react'
import { KeyRound, Loader2, WifiOff } from 'lucide-react'

import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { checkPassword } from '@/lib/api'
import { UNAUTHORIZED_EVENT, password, setPassword, takeTokenFromAddress } from '@/lib/auth'

takeTokenFromAddress()

type State = 'checking' | 'ok' | 'needed' | 'offline'

/** Shows the app only once the API accepts us. Asks for the password when
 *  rustmule has one (it was opened to the phone) and this browser does not
 *  know it yet, or no longer knows the right one. */
export function LoginGate({ children }: { children: ReactNode }) {
  const [state, setState] = useState<State>('checking')
  const [attempt, setAttempt] = useState(0)

  useEffect(() => {
    let cancelled = false
    void checkPassword(password()).then((ok) => {
      if (!cancelled) setState(ok === null ? 'offline' : ok ? 'ok' : 'needed')
    })
    return () => {
      cancelled = true
    }
  }, [attempt])

  useEffect(() => {
    const onUnauthorized = () => setState('needed')
    window.addEventListener(UNAUTHORIZED_EVENT, onUnauthorized)
    return () => window.removeEventListener(UNAUTHORIZED_EVENT, onUnauthorized)
  }, [])

  if (state === 'ok') return children
  if (state === 'checking') {
    return (
      <Centered>
        <Loader2 className="text-muted-foreground size-6 animate-spin" />
      </Centered>
    )
  }
  if (state === 'offline') {
    return (
      <Centered>
        <WifiOff className="text-muted-foreground size-8" />
        <p className="text-center text-sm">
          No se puede conectar con rustmule. Comprueba que el programa sigue abierto en el ordenador.
        </p>
        <Button onClick={() => setAttempt((n) => n + 1)}>Reintentar</Button>
      </Centered>
    )
  }
  return <PasswordForm onAccepted={() => window.location.reload()} />
}

function PasswordForm({ onAccepted }: { onAccepted: () => void }) {
  const [value, setValue] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)

  const submit = async (e: FormEvent) => {
    e.preventDefault()
    setBusy(true)
    setError(null)
    const ok = await checkPassword(value)
    setBusy(false)
    if (ok) {
      setPassword(value)
      onAccepted()
    } else {
      setError(ok === false ? 'Contraseña incorrecta.' : 'No se puede conectar con rustmule.')
    }
  }

  return (
    <Centered>
      <img src="logo-head.png" alt="" className="size-16" width={64} height={64} />
      <form onSubmit={(e) => void submit(e)} className="flex w-full flex-col gap-3">
        <div className="flex flex-col gap-1.5">
          <Label htmlFor="password">Contraseña de rustmule</Label>
          <Input
            id="password"
            type="password"
            autoComplete="current-password"
            autoFocus
            value={value}
            onChange={(e) => setValue(e.target.value)}
          />
          <p className="text-muted-foreground text-xs">
            La que elegiste al abrir rustmule para el móvil. Este navegador la recordará.
          </p>
        </div>
        {error && <p className="text-destructive text-sm">{error}</p>}
        <Button type="submit" disabled={busy || !value}>
          {busy ? <Loader2 className="animate-spin" /> : <KeyRound />}
          Entrar
        </Button>
      </form>
    </Centered>
  )
}

function Centered({ children }: { children: ReactNode }) {
  return (
    <div className="flex min-h-svh items-center justify-center p-6">
      <div className="flex w-full max-w-xs flex-col items-center gap-4">{children}</div>
    </div>
  )
}
