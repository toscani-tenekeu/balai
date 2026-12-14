import { CircleCheck, CircleX, Info } from 'lucide-solid'
import { For, Match, Show, Switch } from 'solid-js'
import { dismiss, toasts } from '../toast'

export function Toaster() {
  return (
    <div class="toaster" aria-live="polite">
      <For each={toasts()}>
        {(item) => (
          <div class="toast" role="status" onClick={() => dismiss(item.id)}>
            <Switch fallback={<Info />}>
              <Match when={item.kind === 'success'}><CircleCheck /></Match>
              <Match when={item.kind === 'error'}><CircleX class="danger" /></Match>
            </Switch>
            <div class="col" style={{ gap: '2px' }}>
              <p class="medium">{item.message}</p>
              <Show when={item.description}><p class="desc">{item.description}</p></Show>
            </div>
          </div>
        )}
      </For>
    </div>
  )
}
