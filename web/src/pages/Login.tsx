import { useNavigate } from '@solidjs/router'
import { createSignal, Show } from 'solid-js'
import { messageOf, post } from '../api'
import { AuthCard } from '../components/AuthCard'
import { Button, Spinner } from '../components/ui'
import { setSignedIn } from '../session'

export default function Login() {
  const navigate = useNavigate()
  const [password, setPassword] = createSignal('')
  const [error, setError] = createSignal('')
  const [busy, setBusy] = createSignal(false)

  async function submit(event: SubmitEvent) {
    event.preventDefault()
    setBusy(true)
    setError('')
    try {
      await post('/login', { password: password() })
      setSignedIn(true)
      navigate('/')
    } catch (failure) {
      setError(messageOf(failure))
    } finally {
      setBusy(false)
    }
  }

  return (
    <AuthCard title="Sign in" description="Enter the admin password for this server.">
      <form class="col gap-4" onSubmit={submit}>
        <div class="field">
          <label class="label" for="password">Password</label>
          <input
            id="password"
            class="input"
            type="password"
            autocomplete="current-password"
            autofocus
            required
            aria-invalid={!!error()}
            value={password()}
            onInput={(e) => setPassword(e.currentTarget.value)}
          />
          <Show when={error()}><p class="error-text">{error()}</p></Show>
        </div>
        <Button type="submit" disabled={busy() || !password()}>
          <Show when={busy()}><Spinner /></Show>
          Sign in
        </Button>
      </form>
    </AuthCard>
  )
}
