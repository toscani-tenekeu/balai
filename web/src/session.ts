import { createSignal } from 'solid-js'
import { api } from './api'
import type { UpdateState } from './types'

export const [signedIn, setSignedIn] = createSignal<boolean | null>(null)
export const [updateAvailable, setUpdateAvailable] = createSignal(false)

export async function loadSession(): Promise<boolean> {
  try {
    setSignedIn((await api<{ signedIn: boolean }>('/session')).signedIn)
  } catch {
    setSignedIn(false)
  }
  return signedIn() === true
}

export async function loadUpdateState() {
  try {
    setUpdateAvailable((await api<UpdateState>('/update')).available)
  } catch {
    // Not important enough to interrupt anything.
  }
}
