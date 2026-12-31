import { useMemo, useState } from 'react'

/** What a column sorts by. `null`/`undefined` always go last. */
export type SortValue = string | number | boolean | null | undefined

export interface SortState<K extends string> {
  key: K
  desc: boolean
}

const collator = new Intl.Collator('es', { numeric: true, sensitivity: 'base' })

function compare(a: SortValue, b: SortValue): number {
  if (typeof a === 'string' && typeof b === 'string') return collator.compare(a, b)
  return Number(a) - Number(b)
}

function load<K extends string>(storageKey: string, keys: K[], fallback: SortState<K> | null): SortState<K> | null {
  try {
    const saved = JSON.parse(localStorage.getItem(storageKey) ?? 'null') as SortState<K> | null
    if (saved && keys.includes(saved.key) && typeof saved.desc === 'boolean') return saved
  } catch {
    // No storage (private mode, some webviews): the default order.
  }
  return fallback
}

/**
 * Sorts `rows` by the clicked column, and remembers the choice for this table
 * in this browser. The first click on a column of numbers sorts from the
 * biggest; on text, A to Z. A second click reverses it. With `initial` null
 * the rows keep their own order (a queue, say) until a column is clicked.
 */
export function useSort<T, K extends string>(
  table: string,
  rows: T[],
  columns: Record<K, (row: T) => SortValue>,
  initial: SortState<NoInfer<K>> | null,
) {
  const storageKey = `rustmule.orden.${table}`
  const [sort, setSort] = useState<SortState<K> | null>(() => load(storageKey, Object.keys(columns) as K[], initial))

  const sorted = useMemo(() => {
    if (!sort) return rows
    const value = columns[sort.key]
    const dir = sort.desc ? -1 : 1
    return rows
      .map((row, i) => ({ row, i, v: value(row) }))
      .sort((a, b) => {
        const aEmpty = a.v === null || a.v === undefined || a.v === ''
        const bEmpty = b.v === null || b.v === undefined || b.v === ''
        if (aEmpty || bEmpty) return aEmpty === bEmpty ? a.i - b.i : aEmpty ? 1 : -1
        // Ties keep their original order.
        return dir * compare(a.v, b.v) || a.i - b.i
      })
      .map((x) => x.row)
    // `columns` is rebuilt on every render; what it sorts by only changes with rows.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [rows, sort])

  const toggle = (key: K) => {
    setSort((s) => {
      let next: SortState<K>
      if (s?.key === key) {
        next = { key, desc: !s.desc }
      } else {
        const sample = rows.map(columns[key]).find((v) => v !== null && v !== undefined && v !== '')
        next = { key, desc: typeof sample !== 'string' }
      }
      try {
        localStorage.setItem(storageKey, JSON.stringify(next))
      } catch {
        // Not remembered, still sorted.
      }
      return next
    })
  }

  return { sorted, sort, toggle }
}
