import { Show } from 'solid-js'
import type { Risk } from '../types'
import { Badge } from './ui'

export function RiskBadge(props: { risk: Risk }) {
  return (
    <Show when={props.risk.level !== 'safe'} fallback={<Badge tone="good">Safe</Badge>}>
      <Badge tone={props.risk.level === 'blocked' ? 'bad' : 'warn'} title={props.risk.reasons.map((r) => `• ${r}`).join('\n')}>
        {props.risk.level === 'blocked' ? 'Blocked' : 'Check first'}
      </Badge>
    </Show>
  )
}
