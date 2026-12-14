import { Download, RefreshCw, TriangleAlert } from 'lucide-solid'
import { createSignal, For, Show } from 'solid-js'
import { api, messageOf, post } from '../api'
import { GithubIcon } from '../components/GithubIcon'
import { Alert, Button, Card, CardContent, CardFooter, CardHeader, LoadError, Skeleton, Spinner, Switch } from '../components/ui'
import { ago } from '../format'
import { useResource } from '../resource'
import { setUpdateAvailable } from '../session'
import { toast } from '../toast'
import type { ActionResult, UpdateState } from '../types'

const REPO = 'https://github.com/toscani-tenekeu/balai'

export default function Settings() {
  const { data: update, setData: setUpdate, error } = useResource<UpdateState>('/update')
  const [checking, setChecking] = createSignal(false)
  const [installing, setInstalling] = createSignal(false)
  const [restarting, setRestarting] = createSignal(false)

  async function check() {
    setChecking(true)
    try {
      const state = await post<UpdateState>('/update/check')
      setUpdate(state)
      setUpdateAvailable(state.available)
      if (state.error) toast.error(state.error)
      else if (!state.available) toast.success('You have the latest version.')
    } catch (failure) {
      toast.error(messageOf(failure))
    }
    setChecking(false)
  }

  async function setAuto(enabled: boolean) {
    try {
      setUpdate(await post<UpdateState>('/update/auto', { enabled }))
    } catch (failure) {
      toast.error(messageOf(failure))
    }
  }

  async function waitForRestart() {
    setRestarting(true)
    await new Promise((resolve) => setTimeout(resolve, 3000))
    for (let attempt = 0; attempt < 60; attempt += 1) {
      try {
        await api('/session')
        window.location.reload()
        return
      } catch {
        await new Promise((resolve) => setTimeout(resolve, 2000))
      }
    }
    setRestarting(false)
    toast.error('The panel did not come back. Check the service on the server.')
  }

  async function install() {
    setInstalling(true)
    try {
      const result = await post<ActionResult>('/update/apply')
      toast.success(result.message)
      await waitForRestart()
    } catch (failure) {
      toast.error(messageOf(failure))
    }
    setInstalling(false)
  }

  const [current, setCurrent] = createSignal('')
  const [next, setNext] = createSignal('')
  const [repeat, setRepeat] = createSignal('')
  const [passwordError, setPasswordError] = createSignal('')
  const [saving, setSaving] = createSignal(false)
  const mismatch = () => repeat().length > 0 && repeat() !== next()
  const canSave = () => current() && next().length >= 10 && next() === repeat()

  async function changePassword(event: SubmitEvent) {
    event.preventDefault()
    setSaving(true)
    setPasswordError('')
    try {
      await post('/password', { current: current(), password: next() })
      setCurrent('')
      setNext('')
      setRepeat('')
      toast.success('Password changed. Other devices have been signed out.')
    } catch (failure) {
      setPasswordError(messageOf(failure))
    }
    setSaving(false)
  }

  return (
    <>
      <LoadError message={error()} />

      <Card>
        <CardHeader
          title="Updates"
          action={
            <a class="btn outline sm" href={REPO} target="_blank" rel="noopener noreferrer" title="Balai on GitHub">
              <GithubIcon />
              GitHub
            </a>
          }
          description={
            <Show when={update()}>
              {(u) => <>Version {u().version}{u().commit ? ` (${u().commit})` : ''}. Last checked {ago(u().checkedAt)}.</>}
            </Show>
          }
        />
        <Show when={update()} fallback={<CardContent><Skeleton height="80px" /></CardContent>}>
          {(u) => (
            <CardContent class="col gap-4">
              <Show
                when={u().managed}
                fallback={
                  <Alert icon={<TriangleAlert />} title="Updates are not available for this copy">
                    Balai updates itself from its GitHub releases. Install it with the install script to get updates here.
                  </Alert>
                }
              >
                <Show
                  when={!restarting()}
                  fallback={<Alert icon={<Spinner />} title="Restarting">The new version is starting. This page reloads on its own.</Alert>}
                >
                  <Show when={u().available} fallback={<p class="muted">You have the latest version.</p>}>
                    <Alert icon={<Download />} title={`Version ${u().latestVersion} is available`}>
                      <ul>
                        <For each={u().commits.slice(0, 8)}>{(commit) => <li>{commit.subject}</li>}</For>
                        <Show when={u().commits.length > 8}><li>and {u().commits.length - 8} more</li></Show>
                      </ul>
                    </Alert>
                  </Show>
                </Show>
                <div class="field h">
                  <div class="grow">
                    <label class="label" for="auto-update">Install updates automatically</label>
                    <p class="hint">Balai checks every six hours and installs new versions on its own.</p>
                  </div>
                  <Switch id="auto-update" checked={u().auto} onChange={setAuto} />
                </div>
              </Show>
            </CardContent>
          )}
        </Show>
        <Show when={update()?.managed}>
          <CardFooter class="" >
            <div class="row">
              <Show when={update()!.available}>
                <Button disabled={installing() || restarting()} onClick={install}>
                  <Show when={installing()} fallback={<Download />}><Spinner /></Show>
                  {installing() ? 'Installing…' : 'Install update'}
                </Button>
              </Show>
              <Button variant="outline" disabled={checking() || installing() || restarting()} onClick={check}>
                <Show when={checking()} fallback={<RefreshCw />}><Spinner /></Show>
                Check for updates
              </Button>
            </div>
          </CardFooter>
        </Show>
      </Card>

      <Card>
        <CardHeader title="Password" description="Changing it signs out every other device." />
        <form onSubmit={changePassword} class="col" style={{ gap: '24px' }}>
          <CardContent>
            <div class="col gap-4" style={{ 'max-width': '24rem' }}>
              <div class="field">
                <label class="label" for="current">Current password</label>
                <input id="current" class="input" type="password" autocomplete="current-password" required
                  value={current()} onInput={(e) => setCurrent(e.currentTarget.value)} />
              </div>
              <div class="field">
                <label class="label" for="next">New password</label>
                <input id="next" class="input" type="password" autocomplete="new-password" required minLength={10}
                  value={next()} onInput={(e) => setNext(e.currentTarget.value)} />
                <p class="hint">At least 10 characters.</p>
              </div>
              <div class="field">
                <label class="label" for="repeat">Repeat new password</label>
                <input id="repeat" class="input" type="password" autocomplete="new-password" required aria-invalid={mismatch()}
                  value={repeat()} onInput={(e) => setRepeat(e.currentTarget.value)} />
                <Show when={mismatch()}><p class="error-text">The two passwords do not match.</p></Show>
              </div>
              <Show when={passwordError()}><p class="error-text">{passwordError()}</p></Show>
            </div>
          </CardContent>
          <CardFooter>
            <Button type="submit" disabled={saving() || !canSave()}>
              <Show when={saving()}><Spinner /></Show>
              Change password
            </Button>
          </CardFooter>
        </form>
      </Card>
    </>
  )
}
