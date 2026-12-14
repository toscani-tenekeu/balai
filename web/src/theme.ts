import { createSignal } from 'solid-js'

// Same storage key as before the rewrite, so a chosen theme is kept.
const KEY = 'vueuse-color-scheme'
const system = () => window.matchMedia('(prefers-color-scheme: dark)').matches

function initial(): 'light' | 'dark' {
  try {
    const saved = localStorage.getItem(KEY)
    if (saved === 'light' || saved === 'dark') return saved
  } catch {
    // Private mode: follow the system.
  }
  return system() ? 'dark' : 'light'
}

export const [mode, setModeSignal] = createSignal(initial())

export function setMode(next: 'light' | 'dark') {
  setModeSignal(next)
  document.documentElement.classList.toggle('dark', next === 'dark')
  try {
    localStorage.setItem(KEY, next)
  } catch {
    // Kept for this visit only.
  }
}
