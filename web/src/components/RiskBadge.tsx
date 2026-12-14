import { Show } from 'solid-js'
import type { Risk } from '../types'
import { Badge } from './ui'

export function RiskBadge(props: { risk: Risk }) {
  return (
    <Show when={props.risk.level !== 'safe'} fallback={<Badge variant="outline" class="muted">Safe</Badge>}>
      <Badge variant={props.risk.level === 'blocked' ? 'destructive' : 'secondary'} title={props.risk.reasons.map((r) => `• ${r}`).join('\n')}>
        {props.risk.level === 'blocked' ? 'Blocked' : 'Check first'}
      </Badge>
    </Show>
  )
}
