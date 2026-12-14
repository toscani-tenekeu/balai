import { createSignal, onCleanup } from 'solid-js'
import { api, messageOf } from './api'

/**
 * Loads a resource and, when an interval is given, keeps it fresh while the
 * tab is visible. Polling stops when the page is hidden or the view is left.
 */
export function useResource<T>(path: string | (() => string), everyMs = 0) {
  const [data, setData] = createSignal<T | null>(null)
  const [error, setError] = createSignal('')
  const [loading, setLoading] = createSignal(true)
  let request = 0
  let alive = true

  async function refresh() {
    const current = ++request
    try {
      const result = await api<T>(typeof path === 'function' ? path() : path)
      if (!alive || current !== request) return
      setData(() => result)
      setError('')
    } catch (failure) {
      if (alive && current === request) setError(messageOf(failure))
    } finally {
      if (alive && current === request) setLoading(false)
    }
  }

  void refresh()
  const timer = everyMs ? setInterval(() => !document.hidden && void refresh(), everyMs) : undefined
  onCleanup(() => {
    alive = false
    clearInterval(timer)
  })

  return { data, setData, error, loading, refresh }
}
