import { CircleCheck, CircleMinus, CircleX, HardDrive, MemoryStick, RefreshCw, TriangleAlert } from 'lucide-solid'
import { createEffect, createMemo, createSignal, For, Match, on, Show, Switch } from 'solid-js'
import { createStore } from 'solid-js/store'
import { messageOf, post } from '../api'
import { Alert, Button, Card, CardContent, CardFooter, CardHeader, Confirm, LoadError, Progress, Skeletons, Spinner, Switch as Toggle } from '../components/ui'
import { bytes, dateTime } from '../format'
import { cancel, jobResult, jobs, startPolling, track } from '../jobs'
import { useResource } from '../resource'
import { progressOf } from '../tasks'
import { toast } from '../toast'
import type { CleanupItem, CleanupOutcome, CleanupSchedule, Job, Started } from '../types'

const SHOWN = 12

function names(list: string[]): string {
  const rest = list.length - SHOWN
  return rest > 0 ? `${list.slice(0, SHOWN).join(', ')} and ${rest} more` : list.join(', ')
}

function size(item: CleanupItem): string {
  if (item.bytes === null) return item.note ?? ''
  return item.note ? `${bytes(item.bytes)} ${item.note}` : bytes(item.bytes)
}

const hasSomething = (item: CleanupItem) => (item.bytes === null ? !item.note?.startsWith('0 ') : item.bytes > 0)

export default function Cleanup() {
  const { data, error, loading, refresh } = useResource<CleanupItem[]>('/cleanup')
  const { data: schedule, setData: setSchedule } = useResource<CleanupSchedule>('/cleanup/schedule')
  const [selected, setSelected] = createStore<Record<string, boolean>>({})
  const [confirming, setConfirming] = createSignal(false)
  const [result, setResult] = createSignal<{ job: Job; outcome: CleanupOutcome | null } | null>(null)
  const [started, setStarted] = createSignal<string | null>(null)
  const [order, setOrder] = createSignal('suggested')

  async function changeSchedule(enabled: boolean) {
    try {
      setSchedule(await post<CleanupSchedule>('/cleanup/schedule', { enabled }))
    } catch (failure) {
      toast.error(messageOf(failure))
    }
  }

  // The cleanup this page follows: one started here, or one already running, such as the weekly run.
  const task = createMemo(
    () => jobs().find((job) => job.id === started()) ?? jobs().find((job) => job.kind === 'cleanup' && job.state === 'running') ?? null,
  )
  const running = () => task()?.state === 'running'
  const stepOf = (item: CleanupItem) => (running() ? task()?.steps.find((entry) => entry.title === item.title) : undefined)

  startPolling()
  createEffect(
    on(
      () => task()?.state,
      async (state, before) => {
        const finished = task()
        if (before !== 'running' || state === 'running' || !finished) return
        const answer = await jobResult<CleanupOutcome>(finished.id).catch(() => null)
        setResult({ job: answer?.job ?? finished, outcome: answer?.result ?? null })
        await refresh()
      },
    ),
  )

  let initialised = false
  createEffect(() => {
    const items = data()
    if (!items || initialised) return
    initialised = true
    for (const item of items) setSelected(item.id, item.recommended && hasSomething(item))
  })

  const chosen = () => (data() ?? []).filter((item) => selected[item.id])

  // Suggested order, or by size; items whose size is not a number of bytes go last.
  const ordered = createMemo(() => {
    const list = [...(data() ?? [])]
    if (order() === 'suggested') return list
    const direction = order() === 'largest' ? -1 : 1
    return list.sort((a, b) => {
      if (a.bytes === null || b.bytes === null) return a.bytes === null ? (b.bytes === null ? 0 : 1) : -1
      return (a.bytes - b.bytes) * direction
    })
  })
  const total = () => chosen().reduce((sum, item) => sum + (item.kind === 'disk' && item.id !== 'journal' ? item.bytes ?? 0 : 0), 0)

  async function run() {
    setConfirming(false)
    setResult(null)
    const list = chosen()
    try {
      const answer = await post<Started>('/cleanup', { ids: list.map((item) => item.id) })
      setStarted(answer.job.id)
      void track(answer.job, { quiet: true })
      for (const item of list) setSelected(item.id, false)
    } catch (failure) {
      toast.error(messageOf(failure))
    }
  }

  const doneSteps = (job: Job) => job.steps.filter((entry) => entry.state === 'done')

  return (
    <>
      <LoadError message={error()} />

      <Show when={running() && task()}>
        {(t) => (
          <Card>
            <CardHeader title={t().title} description={t().now ?? 'Starting…'} action={<Button variant="outline" size="sm" onClick={() => cancel(t())}>Cancel</Button>} />
            <CardContent>
              <Progress value={progressOf(t()) ?? 0} />
              <p class="muted small num" style={{ 'margin-top': '8px' }}>{t().done} of {t().total} done</p>
            </CardContent>
          </Card>
        )}
      </Show>

      <Show when={result()}>
        {(r) => (
          <Switch
            fallback={
              <Alert destructive icon={<TriangleAlert />} title="The cleanup failed">{r().job.message}</Alert>
            }
          >
            <Match when={r().job.state === 'cancelled'}>
              <Alert icon={<CircleMinus />} title="Cleanup cancelled">
                Items cleaned before it was cancelled stay cleaned.
                <Show when={doneSteps(r().job).length}> Done: {doneSteps(r().job).map((entry) => entry.title).join(', ')}.</Show>
              </Alert>
            </Match>
            <Match when={r().outcome}>
              {(outcome) => (
                <Alert
                  destructive={r().job.state !== 'done'}
                  icon={r().job.state === 'done' ? <CircleCheck /> : <TriangleAlert />}
                  title={r().job.state === 'done' ? `Done. ${bytes(outcome().freed)} freed.` : `Finished with errors. ${bytes(outcome().freed)} freed.`}
                >
                  <ul>
                    <For each={outcome().results}>
                      {(entry) => (
                        <li>
                          {entry.title}:{' '}
                          {entry.ok
                            ? entry.freed
                              ? bytes(entry.freed)
                              : entry.released
                                ? `${bytes(entry.released)} of memory released`
                                : 'done'
                            : entry.message}
                        </li>
                      )}
                    </For>
                  </ul>
                </Alert>
              )}
            </Match>
          </Switch>
        )}
      </Show>

      <Card>
        <CardHeader
          title="What to clean"
          description="Items that are always safe to remove are ticked for you. The others are explained and left for you to decide."
          action={
            <>
              <select class="select sm" aria-label="Order" value={order()} onChange={(e) => setOrder(e.currentTarget.value)}>
                <option value="suggested">Suggested order</option>
                <option value="largest">Largest first</option>
                <option value="smallest">Smallest first</option>
              </select>
              <Button variant="outline" size="sm" disabled={loading() || running()} onClick={() => void refresh()}>
                <RefreshCw />
                Measure again
              </Button>
            </>
          }
        />
        <CardContent>
          <Show when={data()} fallback={<Skeletons count={7} height="48px" />}>
            <div class="divided">
              <For each={ordered()}>
                {(item) => (
                  <div class="field h" style={{ padding: '12px 0' }}>
                    <input
                      type="checkbox"
                      class="checkbox"
                      id={`clean-${item.id}`}
                      checked={!!selected[item.id]}
                      disabled={running()}
                      onChange={(e) => setSelected(item.id, e.currentTarget.checked)}
                    />
                    <span class={`chip sm ${item.kind === 'memory' ? 't-violet' : 't-amber'}`} title={item.kind === 'memory' ? 'Frees memory' : 'Frees disk space'}>
                      <Show when={item.kind === 'memory'} fallback={<HardDrive />}><MemoryStick /></Show>
                    </span>
                    <div class="grow">
                      <label class="label" for={`clean-${item.id}`}>{item.title}</label>
                      <p class="hint">{item.description}</p>
                      <Show when={item.removes.length}>
                        <p class="hint break">Would remove: {names(item.removes)}</p>
                      </Show>
                      <Show when={item.keeps.length}>
                        <details class="muted">
                          <summary>{item.keeps.length} kept</summary>
                          <ul style={{ 'margin-top': '4px' }}>
                            <For each={item.keeps}>{(kept) => <li class="break">{kept.name}: {kept.reason}</li>}</For>
                          </ul>
                        </details>
                      </Show>
                    </div>
                    <Show when={stepOf(item)} fallback={<span class="medium nowrap num">{size(item)}</span>}>
                      {(step) => (
                        <span class="row muted nowrap" style={{ gap: '6px' }}>
                          <Switch>
                            <Match when={step().state === 'running'}><Spinner /></Match>
                            <Match when={step().state === 'done'}><CircleCheck size={16} /></Match>
                            <Match when={step().state === 'failed'}><CircleX class="danger" size={16} /></Match>
                          </Switch>
                          {step().state === 'running' ? 'Cleaning…' : step().state === 'waiting' ? 'Waiting' : step().detail ?? step().state}
                        </span>
                      )}
                    </Show>
                  </div>
                )}
              </For>
            </div>
          </Show>
        </CardContent>
        <CardFooter>
          <p class="muted">
            {chosen().length ? `${chosen().length} selected, about ${bytes(total())} to free` : 'Nothing selected'}
          </p>
          <Button disabled={!chosen().length || running()} onClick={() => setConfirming(true)}>
            <Show when={running()}><Spinner /></Show>
            {running() ? 'Cleaning…' : 'Clean selected'}
          </Button>
        </CardFooter>
      </Card>

      <Show when={schedule()}>
        {(s) => (
          <Card>
            <CardContent>
              <div class="field h">
                <div class="grow">
                  <label class="label" for="auto-clean">Clean every week</label>
                  <p class="hint">
                    Once a week, Balai removes the items that are always safe to remove. The others are never cleaned on their own.
                    <Show when={s().nextRun}> Next run on {dateTime(s().nextRun!)}.</Show>
                    <Show when={s().lastRun}> Last run on {dateTime(s().lastRun!)}.</Show>
                  </p>
                </div>
                <Toggle id="auto-clean" checked={s().enabled} onChange={changeSchedule} />
              </div>
            </CardContent>
          </Card>
        )}
      </Show>

      <Confirm
        open={confirming()}
        title={`Clean ${chosen().length} ${chosen().length === 1 ? 'item' : 'items'}?`}
        description={`${chosen().map((item) => item.title).join(', ')}. Removed files cannot be brought back.`}
        action="Clean"
        onConfirm={run}
        onClose={() => setConfirming(false)}
      >
        <Show when={chosen().some((item) => item.removes.length)}>
          <ul class="col" style={{ 'max-height': '240px', 'overflow-y': 'auto' }}>
            <For each={chosen().filter((entry) => entry.removes.length)}>
              {(item) => <li class="break"><span class="medium">{item.title}:</span> {item.removes.join(', ')}</li>}
            </For>
          </ul>
        </Show>
      </Confirm>
    </>
  )
}
