import { createMemo, createSignal, For, Show } from 'solid-js'
import type { Sample } from '../types'

const W = 600
const H = 200
const PAD = { left: 36, right: 12, top: 8, bottom: 22 }
const series = [
  { key: 'mem' as const, label: 'Memory', color: 'var(--chart-2)' },
  { key: 'disk' as const, label: 'Disk', color: 'var(--chart-4)' },
]

const time = new Intl.DateTimeFormat(undefined, { hour: '2-digit', minute: '2-digit' })
const day = new Intl.DateTimeFormat(undefined, { weekday: 'short', hour: '2-digit' })
const full = new Intl.DateTimeFormat(undefined, { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' })

/** Memory and disk use in percent over time, drawn as two lines. */
export function UsageChart(props: { samples: Sample[]; hours: number }) {
  const [hover, setHover] = createSignal<number | null>(null)
  const range = createMemo(() => {
    const first = props.samples[0]?.at ?? 0
    const last = props.samples[props.samples.length - 1]?.at ?? first + 1
    return { first, span: Math.max(1, last - first) }
  })
  const x = (at: number) => PAD.left + ((at - range().first) / range().span) * (W - PAD.left - PAD.right)
  const y = (value: number) => PAD.top + (1 - Math.max(0, Math.min(100, value)) / 100) * (H - PAD.top - PAD.bottom)
  const path = (key: 'mem' | 'disk') =>
    props.samples.map((s, i) => `${i ? 'L' : 'M'}${x(s.at).toFixed(1)},${y(s[key]).toFixed(1)}`).join('')
  const ticks = createMemo(() => {
    const fmt = props.hours > 24 ? day : time
    return Array.from({ length: 6 }, (_, i) => {
      const at = range().first + (range().span * i) / 5
      return { at, label: fmt.format(at) }
    })
  })

  function move(event: MouseEvent) {
    const svg = event.currentTarget as SVGSVGElement
    const box = svg.getBoundingClientRect()
    const at = range().first + (((event.clientX - box.left) / box.width) * W - PAD.left) / (W - PAD.left - PAD.right) * range().span
    let best = 0
    props.samples.forEach((s, i) => {
      if (Math.abs(s.at - at) < Math.abs(props.samples[best]!.at - at)) best = i
    })
    setHover(best)
  }

  const point = () => (hover() === null ? null : props.samples[hover()!] ?? null)

  return (
    <div style={{ position: 'relative' }}>
      <svg class="chart" viewBox={`0 0 ${W} ${H}`} preserveAspectRatio="none" onMouseMove={move} onMouseLeave={() => setHover(null)} role="img" aria-label="Memory and disk use over time">
        <For each={[0, 25, 50, 75, 100]}>
          {(v) => (
            <>
              <line class="grid-line" x1={PAD.left} x2={W - PAD.right} y1={y(v)} y2={y(v)} stroke-dasharray={v ? '3 3' : undefined} vector-effect="non-scaling-stroke" />
              <text x={PAD.left - 6} y={y(v) + 4} text-anchor="end">{v}%</text>
            </>
          )}
        </For>
        <For each={ticks()}>
          {(t, i) => <text x={x(t.at)} y={H - 4} text-anchor={i() === 0 ? 'start' : i() === 5 ? 'end' : 'middle'}>{t.label}</text>}
        </For>
        <For each={series}>
          {(s) => <path d={path(s.key)} fill="none" stroke={s.color} stroke-width="1.5" vector-effect="non-scaling-stroke" />}
        </For>
        <Show when={point()}>
          {(p) => (
            <>
              <line x1={x(p().at)} x2={x(p().at)} y1={PAD.top} y2={H - PAD.bottom} stroke="var(--border)" vector-effect="non-scaling-stroke" />
              <For each={series}>{(s) => <circle cx={x(p().at)} cy={y(p()[s.key])} r="3" fill={s.color} />}</For>
            </>
          )}
        </Show>
      </svg>
      <Show when={point()}>
        {(p) => (
          <div class="chart-tip" style={{ left: `${Math.min(70, (x(p().at) / W) * 100)}%`, top: '8px' }}>
            <p class="medium">{full.format(p().at)}</p>
            <For each={series}>
              {(s) => (
                <p class="row" style={{ gap: '6px' }}>
                  <i style={{ width: '8px', height: '8px', 'border-radius': '2px', background: s.color }} />
                  {s.label} <span class="num medium">{Math.round(p()[s.key])}%</span>
                </p>
              )}
            </For>
          </div>
        )}
      </Show>
      <div class="legend">
        <For each={series}>{(s) => <span><i style={{ background: s.color }} />{s.label}</span>}</For>
      </div>
    </div>
  )
}
