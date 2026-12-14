import { CircleCheck, CircleDashed, CircleHelp } from 'lucide-solid'
import { Match, Switch } from 'solid-js'
import type { FileUse } from '../types'
import { Badge } from './ui'

export function UseBadge(props: { use: FileUse }) {
  return (
    <Badge tone={props.use.use === 'used' ? 'good' : props.use.use === 'maybe' ? 'warn' : 'idle'} title={props.use.reasons.join(' ')}>
      <Switch fallback={<CircleDashed />}>
        <Match when={props.use.use === 'used'}><CircleCheck /></Match>
        <Match when={props.use.use === 'maybe'}><CircleHelp /></Match>
      </Switch>
      {props.use.label}
    </Badge>
  )
}
