// Password for a rustmule opened to other devices (RUSTMULE_API_TOKEN).
// The Android app hands its own per-start token through the bridge; in a
// browser the user types it once and this browser remembers it.

const KEY = 'rustmule-password'
export const UNAUTHORIZED_EVENT = 'rustmule:unauthorized'

function stored(): string {
  try {
    return localStorage.getItem(KEY) ?? ''
  } catch {
    return ''
  }
}

let current = stored()

/** `?token=` in the address (the desktop launcher opens the browser so):
 *  remembered, then removed from the address bar and the history. */
export function takeTokenFromAddress(): void {
  if (typeof window === 'undefined') return
  const url = new URL(window.location.href)
  const token = url.searchParams.get('token')
  if (!token) return
  setPassword(token)
  url.searchParams.delete('token')
  window.history.replaceState(null, '', url.toString())
}

export function password(): string {
  return current
}

export function setPassword(value: string): void {
  current = value
  try {
    if (value) localStorage.setItem(KEY, value)
    else localStorage.removeItem(KEY)
  } catch {
    // Private mode: it lasts until the page is closed.
  }
}
