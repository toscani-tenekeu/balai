import { ArrowDown, ArrowUp, ArrowUpDown } from 'lucide-solid'
import { Show } from 'solid-js'

export function SortHead(props: {
  label: string
  column: string
  sortBy: string
  descending: boolean
  align?: 'right'
  class?: string
  onSort: (column: string) => void
}) {
  const active = () => props.sortBy === props.column
  return (
    <th class={`${props.align === 'right' ? 'right' : ''} ${props.class ?? ''}`} aria-sort={active() ? (props.descending ? 'descending' : 'ascending') : 'none'}>
      <button
        type="button"
        class="sort"
        style={props.align === 'right' ? { 'flex-direction': 'row-reverse' } : undefined}
        title={`Sort by ${props.label.toLowerCase()}`}
        onClick={() => props.onSort(props.column)}
      >
        {props.label}
        <Show when={active()} fallback={<ArrowUpDown class="muted" style={{ opacity: 0.6 }} />}>
          <Show when={props.descending} fallback={<ArrowUp />}>
            <ArrowDown />
          </Show>
        </Show>
      </button>
    </th>
  )
}
