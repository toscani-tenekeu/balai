import { BrushCleaning } from 'lucide-solid'
import type { ParentProps } from 'solid-js'
import { Card, CardContent, CardHeader } from './ui'

export function AuthCard(props: ParentProps<{ title: string; description: string }>) {
  return (
    <div class="auth">
      <div class="auth-brand">
        <div class="logo"><BrushCleaning style={{ width: '16px', height: '16px' }} /></div>
        Balai
      </div>
      <Card>
        <CardHeader title={props.title} description={props.description} />
        <CardContent>{props.children}</CardContent>
      </Card>
    </div>
  )
}
