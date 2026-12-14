import { createMemo, createSignal } from 'solid-js'

type Value = number | string | null | undefined

/**
 * Sorting for a list: click a column once for one direction, again for the other.
 * Sizes and numbers start largest first; names start from A.
 */
export function useSorting<T>(
  items: () => T[],
  columns: Record<string, (item: T) => Value>,
  initial: { by: string; descending: boolean },
) {
  const [sortBy, setSortBy] = createSignal(initial.by)
  const [descending, setDescending] = createSignal(initial.descending)

  const sorted = createMemo(() => {
    const read = columns[sortBy()]
    const list = [...items()]
    if (!read) return list
    const direction = descending() ? -1 : 1
    return list.sort((a, b) => {
      const x = read(a)
      const y = read(b)
      // Unknown values always go last, whatever the direction.
      if (x == null || y == null) return x == null ? (y == null ? 0 : 1) : -1
      if (typeof x === 'number' && typeof y === 'number') return (x - y) * direction
      return String(x).localeCompare(String(y), undefined, { numeric: true }) * direction
    })
  })

  function toggle(column: string, textual = false) {
    if (sortBy() === column) setDescending(!descending())
    else {
      setSortBy(column)
      setDescending(!textual)
    }
  }

  return { sortBy, descending, sorted, toggle }
}
