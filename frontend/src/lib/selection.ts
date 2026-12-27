import { useMemo, useState } from 'react'

/** Multi-selection over a list, by key. Keys that left the list are ignored. */
export function useSelection<T>(items: T[], key: (item: T) => string) {
  const [picked, setPicked] = useState<Set<string>>(new Set())
  const keys = useMemo(() => items.map(key), [items, key])
  // Only what is still listed counts (deleted, cleared or filtered out).
  const selected = useMemo(() => new Set(keys.filter((k) => picked.has(k))), [keys, picked])

  const all = keys.length > 0 && selected.size === keys.length
  const some = !all && selected.size > 0
  return {
    selected,
    count: selected.size,
    items: items.filter((i) => selected.has(key(i))),
    isSelected: (k: string) => selected.has(k),
    toggle: (k: string) =>
      setPicked(() => {
        const next = new Set(selected)
        if (next.has(k)) next.delete(k)
        else next.add(k)
        return next
      }),
    toggleAll: () => setPicked(all ? new Set() : new Set(keys)),
    clear: () => setPicked(new Set()),
    all,
    some,
  }
}

export type Selection = ReturnType<typeof useSelection>

/** Runs `fn` for each item, waits for all, and reports how many failed. */
export async function forEach<T>(
  items: T[],
  fn: (item: T) => Promise<unknown>,
): Promise<{ ok: number; failed: number; error?: unknown }> {
  const results = await Promise.allSettled(items.map(fn))
  const failed = results.filter((r) => r.status === 'rejected') as PromiseRejectedResult[]
  return { ok: results.length - failed.length, failed: failed.length, error: failed[0]?.reason }
}
