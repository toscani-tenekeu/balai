import { A } from '@solidjs/router'
import { CircleCheck, CircleX, TriangleAlert } from 'lucide-solid'
import { createEffect, createSignal, For, Match, on, Show, Switch } from 'solid-js'
import { UsageChart } from '../components/UsageChart'
import { Badge, Card, CardContent, CardHeader, Empty, LoadError, Progress, Skeleton, Skeletons, Tabs } from '../components/ui'
import { bytes, duration, percent } from '../format'
import { useResource } from '../resource'
import type { Health, Overview as OverviewData, Sample } from '../types'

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

      <Show when={overview()} fallback={<Skeleton height="28px" width="18rem" />}>
        {(o) => (
          <div class="row wrap" style={{ gap: '4px 12px', 'align-items': 'baseline' }}>
            <h2 class="title">{o().host.name}</h2>
            <p class="muted">{o().host.os} · Linux {o().host.kernel} · up {duration(o().host.uptime)}</p>
          </div>
        )}
      </Show>

      <div class="grid grid-4">
        <Show when={overview()} fallback={<For each={[1, 2, 3, 4]}>{() => <Skeleton height="144px" />}</For>}>
          {(o) => (
            <>
              <Card>
                <CardHeader big description="Memory" title={percent(o().memory.percent)} />
                <CardContent class="col">
                  <Progress value={o().memory.percent} />
                  <p class="muted small">{bytes(o().memory.used)} of {bytes(o().memory.total)} used</p>
                </CardContent>
              </Card>
              <Card>
                <CardHeader big description="Swap" title={o().memory.swapTotal ? percent(o().memory.swapPercent) : 'Off'} />
                <CardContent class="col">
                  <Progress value={o().memory.swapPercent} />
                  <p class="muted small">
                    {o().memory.swapTotal ? `${bytes(o().memory.swapUsed)} of ${bytes(o().memory.swapTotal)} used` : 'No swap space configured'}
                  </p>
                </CardContent>
              </Card>
              <For each={o().filesystems}>
                {(fs) => (
                  <Card>
                    <CardHeader big description={`Disk ${fs.mount}`} title={percent(fs.percent)} />
                    <CardContent class="col">
                      <Progress value={fs.percent} />
                      <p class="muted small">{bytes(fs.available)} free of {bytes(fs.size)}</p>
                    </CardContent>
                  </Card>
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
                        <Switch fallback={<CircleCheck class="muted" size={16} />}>
                          <Match when={check.status === 'critical'}><CircleX class="danger" size={16} /></Match>
                          <Match when={check.status === 'warning'}><TriangleAlert size={16} /></Match>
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
