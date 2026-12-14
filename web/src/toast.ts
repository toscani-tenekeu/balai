import { createSignal } from 'solid-js'

export interface Toast {
  id: number
  kind: 'success' | 'error' | 'info'
  message: string
  description?: string
}

export const [toasts, setToasts] = createSignal<Toast[]>([])
let next = 0

function show(kind: Toast['kind'], message: string, options: { description?: string } = {}) {
  const id = ++next
  setToasts((list) => [...list.slice(-4), { id, kind, message, description: options.description }])
  setTimeout(() => dismiss(id), kind === 'error' ? 8000 : 4000)
}

export const dismiss = (id: number) => setToasts((list) => list.filter((t) => t.id !== id))

/** Short notices in the corner, like the ones the old interface showed. */
export const toast = Object.assign((message: string) => show('info', message), {
  success: (message: string, options?: { description?: string }) => show('success', message, options),
  error: (message: string, options?: { description?: string }) => show('error', message, options),
})
