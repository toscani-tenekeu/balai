import { Clock, Download, HardDrive, RotateCcw, TriangleAlert } from 'lucide-solid'
import { For, Show } from 'solid-js'
import { bytes, elapsed, signedBytes } from '../format'
import type { UpdatePlan } from '../types'
import { Alert, Progress, Skeleton } from './ui'

const used = (disk: UpdatePlan['disks'][number], free: number) => (disk.size ? ((disk.size - free) / disk.size) * 100 : 0)
const updates = (n: number) => `${n} earlier ${n === 1 ? 'update' : 'updates'}`

/** What installing the updates takes: download, disk space, time, and what to watch for. */
export function UpdatePlanSummary(props: { plan: UpdatePlan | null; error?: string; compact?: boolean }) {
  return (
    <Show
      when={props.plan}
      fallback={
        <Show
          when={props.error}
          fallback={<div class="tiles"><For each={[1, 2, 3]}>{() => <Skeleton height="80px" />}</For></div>}
        >
          <p class="muted">Sizes could not be worked out: {props.error}</p>
        </Show>
      }
    >
      {(plan) => (
        <div class="col gap-4">
          <Show
            when={props.compact}
            fallback={
              <div class="tiles">
                <div class="tile">
                  <Download />
                  <div class="grow">
                    <p class="muted small">To download</p>
                    <p class="tile-value">{bytes(plan().download)}</p>
                    <Show when={plan().cachedBytes}><p class="muted small">{bytes(plan().cachedBytes)} already downloaded</p></Show>
                  </div>
                </div>
                <div class="tile">
                  <HardDrive />
                  <div class="grow">
                    <p class="muted small">Space used once installed</p>
                    <p class="tile-value">{signedBytes(plan().change)}</p>
                    <p class="muted small">compared with the versions installed now</p>
                  </div>
                </div>
                <div class="tile">
                  <Clock />
                  <div class="grow">
                    <p class="muted small">Time it may take</p>
                    <p class="tile-value">about {elapsed(plan().seconds * 1000)}</p>
                    <p class="muted small">
                      {plan().learnedFrom ? `based on ${updates(plan().learnedFrom)} here` : 'a first guess; it improves after each update'}
                    </p>
                  </div>
                </div>
              </div>
            }
          >
            <dl class="facts">
              <dt><Download />To download</dt>
              <dd class="medium num">
                {bytes(plan().download)}
                <Show when={plan().cachedBytes}><span class="muted" style={{ 'font-weight': 400 }}>, {bytes(plan().cachedBytes)} already downloaded</span></Show>
              </dd>
              <dt><HardDrive />Space once installed</dt>
              <dd class="medium num">{signedBytes(plan().change)}</dd>
              <dt><Clock />Time it may take</dt>
              <dd class="medium num">
                about {elapsed(plan().seconds * 1000)}{' '}
                <span class="muted" style={{ 'font-weight': 400 }}>{plan().learnedFrom ? `(from ${updates(plan().learnedFrom)})` : '(first guess)'}</span>
              </dd>
            </dl>
          </Show>

          <For each={plan().disks}>
            {(disk) => (
              <div class="col" style={{ gap: '6px' }}>
                <div class="row wrap between" style={{ gap: '0 16px', 'align-items': 'baseline' }}>
                  <p>
                    Disk <span class="mono">{disk.mount}</span> <span class="muted">({disk.uses.join(' and ')})</span>
                  </p>
                  <p class="num">
                    {bytes(disk.free)} free now → <span class="medium">{bytes(Math.max(0, disk.after))}</span> after
                    <Show when={disk.during < disk.after}><span class="muted">, {bytes(Math.max(0, disk.during))} at the lowest</span></Show>
                  </p>
                </div>
                <Progress value={used(disk, Math.max(0, disk.during))} />
              </div>
            )}
          </For>

          <For each={plan().warnings}>{(warning) => <Alert destructive icon={<TriangleAlert />}>{warning}</Alert>}</For>

          <Show when={plan().restart.length}>
            <Alert icon={<RotateCcw />} title="A restart of the server will probably be needed">
              {plan().restart.slice(0, 6).join(', ')}
              {plan().restart.length > 6 ? ` and ${plan().restart.length - 6} more` : ''} only fully take effect after a restart.
            </Alert>
          </Show>

          <Show when={plan().keptBack.length}>
            {(() => {
              const n = () => plan().keptBack.length
              const one = () => n() === 1
              return (
                <Alert icon={<TriangleAlert />} title={`${n()} ${one() ? 'update is' : 'updates are'} held back`}>
                  {plan().keptBack.join(', ')}: installing {one() ? 'it' : 'them'} would add or remove other packages, so the
                  package manager leaves {one() ? 'it' : 'them'} out of a normal update. Update {one() ? 'it' : 'each one'} on its
                  own from the list to see what changes.
                </Alert>
              )
            })()}
          </Show>
        </div>
      )}
    </Show>
  )
}
