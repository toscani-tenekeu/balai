import { ExternalLink, Trash2 } from 'lucide-solid'
import { createEffect, createSignal, For, on, Show } from 'solid-js'
import { bytes, dateTime } from '../format'
import type { FileUse, FoundFile } from '../types'
import { Button, Sheet, Skeleton } from './ui'
import { UseBadge } from './UseBadge'

const IMAGES = /\.(png|jpe?g|gif|webp|avif|svg|ico|bmp)$/i
const gitLabel = { tracked: 'kept in git', untracked: 'not committed to git', ignored: 'ignored by git' } as const

export function FileDetails(props: {
  open: boolean
  file: FoundFile | null
  use: FileUse | null
  checking: boolean
  onClose: () => void
  onDelete: (file: FoundFile) => void
}) {
  const [previewFailed, setPreviewFailed] = createSignal(false)
  createEffect(on(() => props.file?.path, () => setPreviewFailed(false)))
  const name = () => props.file?.path.split('/').pop() ?? ''
  const folder = () => props.file?.path.slice(0, props.file.path.lastIndexOf('/')) || '/'

  return (
    <Sheet open={props.open && !!props.file} onClose={props.onClose}>
      <Show when={props.file}>
        {(file) => (
          <>
            <div class="sheet-header">
              <h2 class="dialog-title break">{name()}</h2>
              <p class="mono muted break">{folder()}</p>
            </div>

            <div class="sheet-body">
              <Show when={IMAGES.test(file().path) && !previewFailed()}>
                <div class="preview">
                  <img src={`/api/files/preview?path=${encodeURIComponent(file().path)}`} alt={`Preview of ${name()}`} onError={() => setPreviewFailed(true)} />
                </div>
              </Show>

              <dl class="facts">
                <dt>Size</dt>
                <dd class="num">{bytes(file().size)}</dd>
                <dt>Last changed</dt>
                <dd>{dateTime(file().modified)}</dd>
                <Show when={props.use?.project}>
                  {(project) => (
                    <>
                      <dt>Project</dt>
                      <dd class="break">
                        <span class="mono">{project().root}</span>
                        <Show when={project().git}><span class="muted">, {gitLabel[project().git!]}</span></Show>
                      </dd>
                    </>
                  )}
                </Show>
                <Show when={props.use?.requests}>
                  {(requests) => (
                    <>
                      <dt>Visits</dt>
                      <dd>
                        {requests().count} {requests().count === 1 ? 'request' : 'requests'}
                        <Show when={requests().since}><span class="muted"> since {dateTime(requests().since!)}</span></Show>
                        <Show when={requests().last}><span class="muted">, last on {dateTime(requests().last!)}</span></Show>
                      </dd>
                    </>
                  )}
                </Show>
              </dl>

              <div class="sep" />

              <section class="col">
                <h3 class="medium">Where it is used</h3>
                <Show
                  when={props.use}
                  fallback={
                    <Show when={props.checking} fallback={<p class="muted">Not checked.</p>}>
                      <div class="col"><Skeleton height="20px" width="10rem" /><Skeleton height="16px" /></div>
                    </Show>
                  }
                >
                  {(use) => (
                    <>
                      <div><UseBadge use={use()} /></div>
                      <ul class="bullets muted col" style={{ gap: '4px' }}>
                        <For each={use().reasons}>{(reason) => <li class="break">{reason}</li>}</For>
                      </ul>
                      <Show when={use().site}>
                        {(site) => (
                          <a href={site().url} target="_blank" rel="noreferrer noopener" class="btn outline sm" style={{ 'align-self': 'flex-start' }}>
                            <ExternalLink />
                            Open on {site().name}
                          </a>
                        )}
                      </Show>
                    </>
                  )}
                </Show>
              </section>

              <Show when={props.use?.references.length}>
                <section class="col">
                  <h3 class="medium">
                    Referred to in <span class="muted" style={{ 'font-weight': 400 }}>({props.use!.referenceCount})</span>
                  </h3>
                  <ul class="box" style={{ 'max-height': '224px' }}>
                    <For each={props.use!.references}>
                      {(entry) => <li class="break">{entry.file}<span class="muted">:{entry.line}</span></li>}
                    </For>
                    <Show when={props.use!.referenceCount > props.use!.references.length}>
                      <li class="muted" style={{ 'font-family': 'var(--font)' }}>and {props.use!.referenceCount - props.use!.references.length} more</li>
                    </Show>
                  </ul>
                  <p class="muted small">Matched by file name, so a file with the same name elsewhere in the folder counts too.</p>
                </section>
              </Show>

              <Show when={props.use?.copyOf}>
                <section class="col" style={{ gap: '4px' }}>
                  <h3 class="medium">Live copy</h3>
                  <p class="mono break">{props.use!.copyOf}</p>
                </section>
              </Show>
            </div>

            <div class="sheet-footer">
              <Show when={!file().locked} fallback={<p class="muted">This file belongs to the system and cannot be deleted from here.</p>}>
                <Button variant="destructive" onClick={() => props.onDelete(file())}>
                  <Trash2 />
                  Delete this file
                </Button>
              </Show>
            </div>
          </>
        )}
      </Show>
    </Sheet>
  )
}
