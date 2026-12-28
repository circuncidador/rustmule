import { createContext, useCallback, useContext, useEffect, useState, type ReactNode } from 'react'

import { androidApp } from '@/lib/api'

type Theme = 'light' | 'dark'

const ThemeContext = createContext<{ theme: Theme; toggle: () => void }>({
  theme: 'light',
  toggle: () => {},
})

/** The page background as #rrggbb (it is written in oklch), so the Android
 *  app can paint the system bars to match. */
function backgroundHex(): string | null {
  const css = getComputedStyle(document.documentElement).getPropertyValue('--background').trim()
  const ctx = document.createElement('canvas').getContext('2d')
  if (!css || !ctx) return null
  ctx.fillStyle = css
  ctx.fillRect(0, 0, 1, 1)
  const [r, g, b] = ctx.getImageData(0, 0, 1, 1).data
  return `#${[r, g, b].map((n) => n.toString(16).padStart(2, '0')).join('')}`
}

function initialTheme(): Theme {
  try {
    const saved = localStorage.getItem('rustmule-theme')
    if (saved === 'light' || saved === 'dark') return saved
  } catch {
    // Storage can be unavailable (private mode); fall through.
  }
  return window.matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light'
}

export function ThemeProvider({ children }: { children: ReactNode }) {
  const [theme, setTheme] = useState<Theme>(initialTheme)

  useEffect(() => {
    document.documentElement.classList.toggle('dark', theme === 'dark')
    const hex = androidApp?.setSystemBarsColor ? backgroundHex() : null
    if (hex) androidApp?.setSystemBarsColor?.(hex)
    try {
      localStorage.setItem('rustmule-theme', theme)
    } catch {
      // Ignore: the choice just won't persist.
    }
  }, [theme])

  const toggle = useCallback(() => setTheme((t) => (t === 'dark' ? 'light' : 'dark')), [])

  return <ThemeContext.Provider value={{ theme, toggle }}>{children}</ThemeContext.Provider>
}

// eslint-disable-next-line react-refresh/only-export-components
export function useTheme() {
  return useContext(ThemeContext)
}
