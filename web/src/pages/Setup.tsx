import { A, useNavigate, useSearchParams } from '@solidjs/router'
import { createSignal, Show } from 'solid-js'
import { messageOf, post } from '../api'
import { AuthCard } from '../components/AuthCard'
import { Button, Spinner } from '../components/ui'
import { setSignedIn } from '../session'

export default function Setup() {
  const [params] = useSearchParams()
  const navigate = useNavigate()
  const token = String(params.token ?? '')
  const [password, setPassword] = createSignal('')
  const [repeat, setRepeat] = createSignal('')
  const [error, setError] = createSignal(token ? '' : 'Open the setup link exactly as it was printed when Balai was installed.')
  const [busy, setBusy] = createSignal(false)

  const mismatch = () => repeat().length > 0 && repeat() !== password()
  const ready = () => token && password().length >= 10 && repeat() === password()

  async function submit(event: SubmitEvent) {
    event.preventDefault()
    setBusy(true)
    setError('')
    try {
      await post('/setup', { token, password: password() })
      setSignedIn(true)
      navigate('/', { replace: true })
    } catch (failure) {
      setError(messageOf(failure))
    } finally {
      setBusy(false)
    }
  }

  return (
    <AuthCard title="Set up Balai" description="Choose the admin password. It replaces the one generated during installation.">
      <form class="col gap-4" onSubmit={submit}>
        <div class="field">
          <label class="label" for="new-password">Password</label>
          <input id="new-password" class="input" type="password" autocomplete="new-password" autofocus required minLength={10}
            value={password()} onInput={(e) => setPassword(e.currentTarget.value)} />
          <p class="hint">At least 10 characters.</p>
        </div>
        <div class="field">
          <label class="label" for="repeat-password">Repeat password</label>
          <input id="repeat-password" class="input" type="password" autocomplete="new-password" required aria-invalid={mismatch()}
            value={repeat()} onInput={(e) => setRepeat(e.currentTarget.value)} />
          <Show when={mismatch()}><p class="error-text">The two passwords do not match.</p></Show>
        </div>
        <Show when={error()}><p class="error-text">{error()}</p></Show>
        <Button type="submit" disabled={busy() || !ready()}>
          <Show when={busy()}><Spinner /></Show>
          Save and continue
        </Button>
        <A href="/login" class="btn link" style={{ 'align-self': 'center' }}>Sign in instead</A>
      </form>
    </AuthCard>
  )
}
