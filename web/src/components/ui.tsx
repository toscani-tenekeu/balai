// The small building blocks every page uses: buttons, cards, badges, dialogs and the like.
import { LoaderCircle, TriangleAlert, X } from 'lucide-solid'
import { For, onCleanup, onMount, Show, splitProps, type JSX, type ParentProps } from 'solid-js'
import { Portal } from 'solid-js/web'

type ButtonProps = JSX.ButtonHTMLAttributes<HTMLButtonElement> & {
  variant?: 'default' | 'outline' | 'ghost' | 'destructive' | 'link'
  size?: 'default' | 'sm' | 'xs' | 'icon' | 'icon-sm' | 'icon-xs'
}

export function Button(props: ButtonProps) {
  const [own, rest] = splitProps(props, ['variant', 'size', 'class'])
  const cls = () =>
    ['btn', own.variant && own.variant !== 'default' ? own.variant : '', own.size && own.size !== 'default' ? own.size : '', own.class ?? '']
      .filter(Boolean)
      .join(' ')
  return <button type="button" {...rest} class={cls()} />
}

export const Spinner = (props: { class?: string }) => <LoaderCircle class={`spinner ${props.class ?? ''}`} aria-label="Loading" />

export function Card(props: ParentProps<{ class?: string; id?: string }>) {
  return <section class={`card ${props.class ?? ''}`} id={props.id}>{props.children}</section>
}

export function CardHeader(props: ParentProps<{ title?: JSX.Element; description?: JSX.Element; action?: JSX.Element; big?: boolean }>) {
  return (
    <div class="card-header">
      <Show when={props.description !== undefined && props.big}>
        <div class="card-desc">{props.description}</div>
      </Show>
      <Show when={props.title !== undefined}>
        <div class={`card-title ${props.big ? 'big' : ''}`}>{props.title}</div>
      </Show>
      <Show when={props.description !== undefined && !props.big}>
        <div class="card-desc">{props.description}</div>
      </Show>
      {props.children}
      <Show when={props.action}>
        <div class="card-action">{props.action}</div>
      </Show>
    </div>
  )
}

export const CardContent = (props: ParentProps<{ class?: string }>) => <div class={`card-content ${props.class ?? ''}`}>{props.children}</div>
export const CardFooter = (props: ParentProps<{ class?: string }>) => <div class={`card-footer ${props.class ?? ''}`}>{props.children}</div>

export type Tone = 'good' | 'bad' | 'warn' | 'idle'

/** A small label; its colour follows how good or bad the news is: green, amber, red or plain. */
export function Badge(props: ParentProps<{ tone?: Tone; variant?: 'secondary' | 'outline' | 'destructive'; title?: string; class?: string }>) {
  const look = () => {
    if (props.variant) return props.variant
    if (props.tone === 'bad') return 'destructive'
    if (props.tone === 'good') return 'tint t-green'
    if (props.tone === 'warn') return 'tint t-amber'
    return 'outline'
  }
  return <span class={`badge ${look()} ${props.class ?? ''}`} title={props.title}>{props.children}</span>
}

export function Alert(props: ParentProps<{ icon?: JSX.Element; title?: JSX.Element; destructive?: boolean }>) {
  return (
    <div class={`alert ${props.destructive ? 'destructive' : ''}`} role="alert">
      {props.icon}
      <Show when={props.title}>
        <div class="alert-title">{props.title}</div>
      </Show>
      <Show when={props.children}>
        <div class="alert-body">{props.children}</div>
      </Show>
    </div>
  )
}

export function LoadError(props: { message: string }) {
  return (
    <Show when={props.message}>
      <Alert destructive icon={<TriangleAlert />} title="This could not be loaded">{props.message}</Alert>
    </Show>
  )
}

/** A bar from 0 to 100. Give it a tint class (t-blue…) to colour it. */
export const Progress = (props: { value: number; class?: string }) => (
  <div class={`progress ${props.class ?? ''}`} role="progressbar" aria-valuenow={Math.round(props.value)} aria-valuemin={0} aria-valuemax={100}>
    <div style={{ width: `${Math.max(0, Math.min(100, props.value || 0))}%` }} />
  </div>
)

export const Skeleton = (props: { height?: string; width?: string; class?: string }) => (
  <div class={`skeleton ${props.class ?? ''}`} style={{ height: props.height ?? '20px', width: props.width ?? '100%' }} />
)

export const Skeletons = (props: { count: number; height: string }) => (
  <div class="col" style={{ gap: '12px' }}>
    <For each={Array.from({ length: props.count })}>{() => <Skeleton height={props.height} />}</For>
  </div>
)

export function Switch(props: { id?: string; checked: boolean; onChange: (value: boolean) => void; label?: string }) {
  return (
    <button
      type="button"
      role="switch"
      id={props.id}
      class="switch"
      aria-checked={props.checked}
      aria-label={props.label}
      onClick={() => props.onChange(!props.checked)}
    />
  )
}

export function Tabs<T extends string>(props: {
  value: T
  onChange: (value: T) => void
  items: { value: T; label: JSX.Element; disabled?: boolean; hidden?: boolean }[]
  class?: string
}) {
  return (
    <div class={`tabs ${props.class ?? ''}`} role="tablist">
      <For each={props.items.filter((item) => !item.hidden)}>
        {(item) => (
          <button
            type="button"
            role="tab"
            aria-selected={props.value === item.value}
            disabled={item.disabled}
            onClick={() => props.onChange(item.value)}
          >
            {item.label}
          </button>
        )}
      </For>
    </div>
  )
}

export function Empty(props: { title: string; description: JSX.Element }) {
  return (
    <div class="empty">
      <p class="medium">{props.title}</p>
      <p class="muted text-sm">{props.description}</p>
    </div>
  )
}

/** Closes on Escape, unless the caller says it cannot be closed by hand. */
function useEscape(close: () => void) {
  const handler = (event: KeyboardEvent) => event.key === 'Escape' && close()
  onMount(() => document.addEventListener('keydown', handler))
  onCleanup(() => document.removeEventListener('keydown', handler))
}

export function Dialog(props: ParentProps<{ open: boolean; onClose?: () => void; size?: 'wide' | 'wider'; closeButton?: boolean; label?: string }>) {
  return (
    <Show when={props.open}>
      <DialogBody {...props} />
    </Show>
  )
}

function DialogBody(props: ParentProps<{ onClose?: () => void; size?: 'wide' | 'wider'; closeButton?: boolean; label?: string }>) {
  useEscape(() => props.onClose?.())
  return (
    <Portal>
      <div class="overlay" onClick={() => props.onClose?.()} />
      <div class={`dialog ${props.size ?? ''}`} role="dialog" aria-modal="true" aria-label={props.label}>
        {props.children}
        <Show when={props.onClose && props.closeButton !== false}>
          <Button variant="ghost" size="icon-xs" class="close" aria-label="Close" onClick={() => props.onClose?.()}>
            <X />
          </Button>
        </Show>
      </div>
    </Portal>
  )
}

/** A dialog that asks before doing something: Cancel on the left, the action on the right. */
export function Confirm(props: ParentProps<{
  open: boolean
  title: JSX.Element
  description?: JSX.Element
  action?: string
  cancel?: string
  destructive?: boolean
  size?: 'wide'
  onConfirm?: () => void
  onClose: () => void
}>) {
  return (
    <Dialog open={props.open} onClose={props.onClose} closeButton={false} size={props.size}>
      <div class="col">
        <h2 class="dialog-title">{props.title}</h2>
        <Show when={props.description}>
          <div class="dialog-desc">{props.description}</div>
        </Show>
      </div>
      {props.children}
      <div class="dialog-footer">
        <Button variant="outline" onClick={props.onClose}>{props.cancel ?? 'Cancel'}</Button>
        <Show when={props.action}>
          <Button variant={props.destructive ? 'destructive' : 'default'} onClick={() => props.onConfirm?.()}>
            {props.action}
          </Button>
        </Show>
      </div>
    </Dialog>
  )
}

export function Sheet(props: ParentProps<{ open: boolean; onClose: () => void }>) {
  return (
    <Show when={props.open}>
      <SheetBody onClose={props.onClose}>{props.children}</SheetBody>
    </Show>
  )
}

function SheetBody(props: ParentProps<{ onClose: () => void }>) {
  useEscape(props.onClose)
  return (
    <Portal>
      <div class="overlay" onClick={props.onClose} />
      <aside class="sheet" role="dialog" aria-modal="true">
        {props.children}
        <Button variant="ghost" size="icon-xs" class="close" aria-label="Close" onClick={props.onClose}>
          <X />
        </Button>
      </aside>
    </Portal>
  )
}
