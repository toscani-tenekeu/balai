import { A } from '@solidjs/router'
import { CircleCheck, CircleDashed, CircleMinus, CircleX, Lock } from 'lucide-solid'
import { createEffect, For, Match, on, Show, Switch } from 'solid-js'
import { cancel, jobs } from '../jobs'
import { useNow } from '../now'
import { dateTime, elapsed } from '../format'
import { amountOf, durationOf, progressOf, remainingOf, stateLabel } from '../tasks'
import { Alert, Badge, Button, Dialog, Progress, Spinner } from './ui'

export function TaskDetails(props: { id: string | null; open: boolean; onClose: () => void }) {
  const live = () => jobs().find((job) => job.id === props.id) ?? null
  const now = useNow()
  let log: HTMLPreElement | undefined

  const tone = () => {
    const state = live()?.state
    return state === 'done' ? 'good' : state === 'failed' ? 'bad' : state === 'running' ? 'warn' : 'idle'
  }

  // Keep the newest output in view while the task runs.
  createEffect(on(() => live()?.output.length, () => queueMicrotask(() => log && (log.scrollTop = log.scrollHeight))))

  const stepTime = (started?: number, finished?: number) => (started ? elapsed((finished ?? now()) - started) : '')

  return (
    <Dialog open={props.open && !!live()} onClose={props.onClose} size="wide">
      <Show when={live()}>
        {(job) => (
          <>
            <div class="col">
              <h2 class="dialog-title">{job().title}</h2>
              <div class="row wrap dialog-desc" style={{ gap: '4px 12px' }}>
                <Badge tone={tone()}>{stateLabel[job().state]}</Badge>
                <span>Started {dateTime(job().startedAt)}</span>
                <span>{job().state === 'running' ? 'Running for' : 'Took'} {durationOf(job(), now())}</span>
              </div>
            </div>

            <div class="col gap-4" style={{ 'min-width': 0 }}>
              <Show when={job().state === 'running'} fallback={<Show when={job().message}><p class="break">{job().message}</p></Show>}>
                <div class="col">
                  <Show when={progressOf(job()) !== null}><Progress value={progressOf(job())!} /></Show>
                  <p class="row wrap muted" style={{ gap: '0 12px' }}>
                    <Show when={amountOf(job())}><span class="num">{amountOf(job())}</span></Show>
                    <Show when={remainingOf(job(), now())}><span>{remainingOf(job(), now())}</span></Show>
                  </p>
                  <Show when={job().now}><p class="truncate mono" title={job().now!}>{job().now}</p></Show>
                </div>
              </Show>

              <Show when={job().state === 'running' && !job().cancellable && job().keep}>
                <Alert icon={<Lock />}>{job().keep}</Alert>
              </Show>

              <Show when={job().steps.length}>
                <ol class="col">
                  <For each={job().steps}>
                    {(item) => (
                      <li class="row" style={{ 'align-items': 'flex-start' }}>
                        <span style={{ 'margin-top': '2px' }}>
                          <Switch fallback={<CircleDashed class="muted" size={16} />}>
                            <Match when={item.state === 'running'}><Spinner /></Match>
                            <Match when={item.state === 'done'}><CircleCheck class="muted" size={16} /></Match>
                            <Match when={item.state === 'failed'}><CircleX class="danger" size={16} /></Match>
                            <Match when={item.state === 'skipped'}><CircleMinus class="muted" size={16} /></Match>
                          </Switch>
                        </span>
                        <div class="grow">
                          <p classList={{ muted: item.state === 'waiting' || item.state === 'skipped' }}>
                            {item.title}{item.state === 'skipped' ? ' (not run)' : ''}
                          </p>
                          <Show when={item.detail}><p class="muted small break">{item.detail}</p></Show>
                        </div>
                        <span class="muted small num">{stepTime(item.startedAt, item.finishedAt)}</span>
                      </li>
                    )}
                  </For>
                </ol>
              </Show>

              <Show when={job().errors.length}>
                <div class="col" style={{ gap: '4px' }}>
                  <p class="medium">Problems</p>
                  <ul class="box danger" style={{ 'max-height': '128px' }}>
                    <For each={job().errors}>{(problem) => <li class="break">{problem}</li>}</For>
                  </ul>
                </div>
              </Show>

              <Show when={job().output.length}>
                <div class="col" style={{ gap: '4px', 'min-width': 0 }}>
                  <p class="medium">Output</p>
                  <pre ref={log} class="box" style={{ 'max-height': '256px' }}>{job().output.join('\n')}</pre>
                </div>
              </Show>
            </div>

            <div class="dialog-footer">
              <Show when={job().link}>
                <A href={job().link!} class="btn outline" onClick={props.onClose}>Open page</A>
              </Show>
              <Show when={job().state === 'running' && job().cancellable}>
                <Button variant="destructive" onClick={() => cancel(job())}>Cancel task</Button>
              </Show>
            </div>
          </>
        )}
      </Show>
    </Dialog>
  )
}
