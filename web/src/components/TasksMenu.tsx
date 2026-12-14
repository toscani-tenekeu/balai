import { CircleCheck, CircleX, ListChecks, X } from 'lucide-solid'
import { createSignal, For, Match, onCleanup, onMount, Show, Switch } from 'solid-js'
import { cancel, clearFinished, jobs, running, startPolling } from '../jobs'
import { useNow } from '../now'
import { amountOf, durationOf, progressOf } from '../tasks'
import type { Job } from '../types'
import { TaskDetails } from './TaskDetails'
import { Badge, Button, Empty, Progress, Spinner } from './ui'

export function TasksMenu() {
  onMount(startPolling)
  const now = useNow()
  const [menu, setMenu] = createSignal(false)
  const [details, setDetails] = createSignal(false)
  const [chosen, setChosen] = createSignal<string | null>(null)
  const finished = () => jobs().some((job) => job.state !== 'running')
  let anchor: HTMLDivElement | undefined

  // A click anywhere else closes the menu.
  const outside = (event: MouseEvent) => menu() && anchor && !anchor.contains(event.target as Node) && setMenu(false)
  onMount(() => document.addEventListener('mousedown', outside))
  onCleanup(() => document.removeEventListener('mousedown', outside))

  function show(job: Job) {
    setChosen(job.id)
    setMenu(false)
    setDetails(true)
  }

  function summary(job: Job) {
    if (job.state !== 'running') return job.message ?? ''
    return [amountOf(job), job.now].filter(Boolean).join(' · ')
  }

  return (
    <div class="anchor" ref={anchor}>
      <Button variant="ghost" size="sm" aria-label="Tasks" aria-expanded={menu()} onClick={() => setMenu(!menu())}>
        <Show when={running().length} fallback={<ListChecks />}><Spinner /></Show>
        <span class="hide-sm">Tasks</span>
        <Show when={running().length}><Badge variant="secondary" class="num">{running().length}</Badge></Show>
      </Button>
      <Show when={menu()}>
        <div class="popover">
          <div class="popover-head">
            <p class="medium">Tasks</p>
            <Show when={finished()}><Button variant="ghost" size="xs" onClick={clearFinished}>Clear finished</Button></Show>
          </div>
          <Show
            when={jobs().length}
            fallback={<Empty title="Nothing running" description="Searches, cleanups, deletions and package work show their progress here." />}
          >
            <ul class="divided">
              <For each={jobs()}>
                {(job) => (
                  <li class="task">
                    <div class="row">
                      <Switch fallback={<CircleX class="state danger" />}>
                        <Match when={job.state === 'running'}><Spinner class="state" /></Match>
                        <Match when={job.state === 'done'}><CircleCheck class="state muted" /></Match>
                      </Switch>
                      <button type="button" class="grow truncate" title={job.title} onClick={() => show(job)}>{job.title}</button>
                      <span class="muted small num">{durationOf(job, now())}</span>
                      <Show when={job.state === 'running' && job.cancellable}>
                        <Button variant="ghost" size="icon-xs" aria-label={`Cancel ${job.title}`} onClick={() => cancel(job)}><X /></Button>
                      </Show>
                    </div>
                    <Show when={job.state === 'running' && progressOf(job) !== null}><Progress value={progressOf(job)!} /></Show>
                    <div class="row">
                      <p class="grow truncate muted small" title={summary(job)}>{summary(job)}</p>
                      <Button variant="link" size="xs" class="small" onClick={() => show(job)}>Details</Button>
                    </div>
                  </li>
                )}
              </For>
            </ul>
          </Show>
        </div>
      </Show>
      <TaskDetails id={chosen()} open={details()} onClose={() => setDetails(false)} />
    </div>
  )
}
