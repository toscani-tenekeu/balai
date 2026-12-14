import { ServerOff, WifiOff } from 'lucide-solid'
import { createEffect, on, onMount, Show } from 'solid-js'
import { connection, retryNow, startProbing, watchConnection } from '../connection'
import { toast } from '../toast'
import { Button, Dialog, Spinner } from './ui'

/** Cannot be closed by hand: it goes away by itself once the panel answers again. */
export function ConnectionNotice() {
  onMount(watchConnection)
  createEffect(
    on(connection, (now, before) => {
      if (now !== 'online') startProbing()
      else if (before && before !== 'online') toast.success('Connection restored. The panel is up to date again.')
    }),
  )
  const offline = () => connection() === 'offline'
  return (
    <Dialog open={connection() !== 'online'} label="Connection lost">
      <div class="col">
        <div class="row" style={{ width: '40px', height: '40px', 'justify-content': 'center', 'border-radius': '9999px', background: 'var(--muted)' }}>
          <Show when={offline()} fallback={<ServerOff style={{ width: '20px', height: '20px' }} />}>
            <WifiOff style={{ width: '20px', height: '20px' }} />
          </Show>
        </div>
        <h2 class="dialog-title">{offline() ? 'You are offline' : 'The server is not answering'}</h2>
        <p class="dialog-desc">
          {offline()
            ? 'This device has lost its network connection. The panel reconnects by itself as soon as it is back.'
            : 'The panel cannot reach the server. It may be restarting after an update, or the network between you is down. Work already started on the server carries on.'}
        </p>
      </div>
      <div class="row between">
        <span class="row muted text-sm"><Spinner /> Trying again every few seconds</span>
        <Button variant="outline" onClick={retryNow}>Try now</Button>
      </div>
    </Dialog>
  )
}
