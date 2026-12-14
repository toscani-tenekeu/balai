import { A } from '@solidjs/router'
import { ArrowLeftRight, CircleCheck, CircleX, Cpu, HardDrive, MemoryStick, Server, TriangleAlert } from 'lucide-solid'
import { createEffect, createSignal, For, Match, on, Show, Switch, type JSX } from 'solid-js'
import { UsageChart } from '../components/UsageChart'
import { Badge, Card, CardContent, CardHeader, Empty, LoadError, Progress, Skeleton, Skeletons, Tabs } from '../components/ui'
import { bytes, duration, percent } from '../format'
import { useResource } from '../resource'
import type { Health, Overview as OverviewData, Sample } from '../types'

/** Disks take these colours in turn, so each one is easy to tell apart. */
const DISK_TINTS = ['t-amber', 't-teal', 't-orange', 't-green']

/** The bar keeps the card's colour, and turns orange then red as it fills. */
const barTint = (value: number, tint: string) => (value >= 90 ? 't-red' : value >= 80 ? 't-orange' : tint)

/** One coloured card on the overview: an icon chip, a figure, a bar and a line of detail. */
function Stat(props: { icon: JSX.Element; tint: string; label: string; value: string; bar: number; detail: string; title?: string }) {
  return (
    <Card class="stat">
      <div class="stat-head" title={props.title}>
        <span class={`chip ${props.tint}`}>{props.icon}</span>
        <span class="muted truncate">{props.label}</span>
        <span class="stat-value">{props.value}</span>
      </div>
      <Progress value={props.bar} class={barTint(props.bar, props.tint)} />
      <p class="muted small truncate" title={props.detail}>{props.detail}</p>
    </Card>
  )
}

export default function Overview() {
  const { data: overview, error } = useResource<OverviewData>('/overview', 5000)
  const { data: health } = useResource<Health>('/health', 30_000)
  const [range, setRange] = createSignal<'1' | '24' | '168'>('24')
  const { data: samples, refresh: reloadSamples } = useResource<Sample[]>(() => `/history?hours=${range()}`, 60_000)
  createEffect(on(range, () => void reloadSamples(), { defer: true }))

  const problems = () => health()?.checks.filter((check) => check.status !== 'ok').length ?? 0
  const summary = () => {
    const h = health()
    if (!h) return ''
    if (h.status === 'ok') return 'Everything looks fine.'
    return problems() === 1 ? '1 thing needs attention.' : `${problems()} things need attention.`
  }

  return (
    <>
      <LoadError message={error()} />

      <Show when={overview()} fallback={<Skeleton height="40px" width="20rem" />}>
        {(o) => (
          <div class="row" style={{ gap: '12px' }}>
            <span class="chip t-teal" style={{ width: '40px', height: '40px' }}><Server /></span>
            <div class="grow">
              <h2 class="title truncate">{o().host.name}</h2>
              <p class="muted small">{o().host.os} · Linux {o().host.kernel} · {o().host.arch} · up {duration(o().host.uptime)}</p>
            </div>
          </div>
        )}
      </Show>

      <div class="grid grid-4">
        <Show when={overview()} fallback={<For each={[1, 2, 3, 4]}>{() => <Skeleton height="120px" />}</For>}>
          {(o) => (
            <>
              <Stat
                icon={<Cpu />}
                tint="t-blue"
                label="Processor"
                value={percent(o().cpu.percent)}
                bar={o().cpu.percent}
                detail={`Load ${o().cpu.load.map((n) => n.toFixed(2)).join(' · ')} on ${o().cpu.cores} ${o().cpu.cores === 1 ? 'core' : 'cores'}`}
                title={o().cpu.model}
              />
              <Stat
                icon={<MemoryStick />}
                tint="t-violet"
                label="Memory"
                value={percent(o().memory.percent)}
                bar={o().memory.percent}
                detail={`${bytes(o().memory.used)} of ${bytes(o().memory.total)} used`}
              />
              <Stat
                icon={<ArrowLeftRight />}
                tint="t-pink"
                label="Swap"
                value={o().memory.swapTotal ? percent(o().memory.swapPercent) : 'Off'}
                bar={o().memory.swapPercent}
                detail={o().memory.swapTotal ? `${bytes(o().memory.swapUsed)} of ${bytes(o().memory.swapTotal)} used` : 'No swap space configured'}
              />
              <For each={o().filesystems}>
                {(fs, i) => (
                  <Stat
                    icon={<HardDrive />}
                    tint={DISK_TINTS[i() % DISK_TINTS.length]!}
                    label={`Disk ${fs.mount}`}
                    value={percent(fs.percent)}
                    bar={fs.percent}
                    detail={`${bytes(fs.available)} free of ${bytes(fs.size)}`}
                    title={`${fs.source} (${fs.type})`}
                  />
                )}
              </For>
            </>
          )}
        </Show>
      </div>

      <div class="split">
        <Card>
          <CardHeader
            title="Health"
            description={summary() || 'Checking the server…'}
            action={
              <Show when={health()}>
                {(h) => (
                  <Badge tone={h().status === 'ok' ? 'good' : h().status === 'critical' ? 'bad' : 'warn'}>
                    {h().status === 'ok' ? 'Healthy' : h().status === 'critical' ? 'Problem' : 'Attention'}
                  </Badge>
                )}
              </Show>
            }
          />
          <CardContent>
            <Show when={health()} fallback={<Skeletons count={6} height="36px" />}>
              {(h) => (
                <ul class="divided">
                  <For each={h().checks}>
                    {(check) => (
                      <li class="row" style={{ gap: '12px', padding: '10px 0' }}>
                        <Switch fallback={<span class="chip sm round t-green"><CircleCheck /></span>}>
                          <Match when={check.status === 'critical'}><span class="chip sm round t-red"><CircleX /></span></Match>
                          <Match when={check.status === 'warning'}><span class="chip sm round t-amber"><TriangleAlert /></span></Match>
                        </Switch>
                        <div class="grow">
                          <p class="medium">{check.title}</p>
                          <p class="muted small truncate" title={check.detail}>{check.detail}</p>
                        </div>
                        <Show when={check.link && check.status !== 'ok'}>
                          <A href={check.link!} class="btn outline sm">Look</A>
                        </Show>
                      </li>
                    )}
                  </For>
                </ul>
              )}
            </Show>
          </CardContent>
        </Card>

        <Card>
          <CardHeader
            title="Usage"
            description="Memory and disk use over time"
            action={
              <Tabs
                value={range()}
                onChange={setRange}
                items={[
                  { value: '1', label: '1 hour' },
                  { value: '24', label: '24 hours' },
                  { value: '168', label: '7 days' },
                ]}
              />
            }
          />
          <CardContent>
            <Show
              when={(samples()?.length ?? 0) > 1}
              fallback={<Empty title="Not enough data yet" description="A reading is saved every minute. The chart appears after the first few." />}
            >
              <UsageChart samples={samples()!} hours={Number(range())} />
            </Show>
          </CardContent>
        </Card>
      </div>
    </>
  )
}
