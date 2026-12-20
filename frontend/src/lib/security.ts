import { useQuery } from '@tanstack/react-query'

import { api, type SecurityStatus } from '@/lib/api'

export function useSecurity() {
  return useQuery({ queryKey: ['security'], queryFn: api.security, refetchInterval: 15_000 })
}

/** Overall verdict for the header badge. */
export function securityLevel(s: SecurityStatus | undefined): 'ok' | 'warn' | 'bad' | 'unknown' {
  if (!s) return 'unknown'
  if (s.tunnel && !s.tunnel.up) return 'bad'
  if (!s.tunnel || s.obfuscation !== 'required') return 'warn'
  return 'ok'
}
