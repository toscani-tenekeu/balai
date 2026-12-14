import { createSignal } from 'solid-js'

/** online: all good. offline: this device has no network. unreachable: the network is up but the server does not answer. */
export type Connection = 'online' | 'offline' | 'unreachable'

export const [connection, setConnection] = createSignal<Connection>(
  typeof navigator !== 'undefined' && !navigator.onLine ? 'offline' : 'online',
)

/** Called by every request: a failed connection marks the server unreachable, any answer marks it reachable again. */
export function reportRequest(reached: boolean) {
  if (reached) {
    if (connection() === 'unreachable') setConnection('online')
    return
  }
  if (connection() === 'online') setConnection(navigator.onLine ? 'unreachable' : 'offline')
}

let watching = false
let timer: ReturnType<typeof setTimeout> | undefined

/** Asks the server again every few seconds while it is out of reach. */
async function probe() {
  clearTimeout(timer)
  if (connection() === 'online') return
  if (!navigator.onLine) {
    setConnection('offline')
  } else {
    try {
      const response = await fetch('/api/session', { cache: 'no-store', credentials: 'same-origin' })
      setConnection(response.ok || response.status === 401 ? 'online' : 'unreachable')
    } catch {
      setConnection('unreachable')
    }
  }
  if (connection() !== 'online') timer = setTimeout(probe, 4000)
}

export const retryNow = () => void probe()
export const startProbing = () => void probe()

export function watchConnection() {
  if (watching) return
  watching = true
  window.addEventListener('offline', () => {
    setConnection('offline')
    void probe()
  })
  window.addEventListener('online', () => void probe())
}
