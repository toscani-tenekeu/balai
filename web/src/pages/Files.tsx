import { ArrowDown, ArrowUp, Search, Trash2, TriangleAlert, X } from 'lucide-solid'
import { createEffect, createMemo, createSignal, For, on, onMount, Show } from 'solid-js'
import { createStore, reconcile } from 'solid-js/store'
import { messageOf, post } from '../api'
import { FileDetails } from '../components/FileDetails'
import { FileIcon } from '../components/FileIcon'
import { Alert, Badge, Button, Card, CardContent, CardFooter, CardHeader, Confirm, Empty, Progress, Skeleton, Spinner, Tabs } from '../components/ui'
import { UseBadge } from '../components/UseBadge'
import { bytes, dateTime } from '../format'
import { cancel, jobResult, jobs, startPolling, track } from '../jobs'
import { useNow } from '../now'
import { durationOf, progressOf } from '../tasks'
import { toast } from '../toast'
import type { DeleteResult, FileSearch, FileUse, FoundFile, Job, Started, Use } from '../types'

const PRESETS = [
  { label: 'Images', value: 'png, jpg, jpeg, webp, gif, svg' },
  { label: 'Archives', value: 'zip, tar, gz, tgz, bz2, xz, 7z, rar' },
  { label: 'Backups', value: 'bak, old, orig, sql, dump' },
  { label: 'Logs', value: 'log' },
  { label: 'Disk images', value: 'iso, img, qcow2' },
  { label: 'Videos', value: 'mp4, mkv, avi, mov, webm' },
]

const MB = 1024 ** 2
/** Where the last search is remembered, so coming back to the page shows it again. */
const MEMORY = 'balai.files.search'

const baseName = (path: string) => path.split('/').pop() ?? path

export default function Files() {
  const [folder, setFolder] = createSignal('/')
  const [extensions, setExtensions] = createSignal('')
  const [minimum, setMinimum] = createSignal('0')
  const [customSize, setCustomSize] = createSignal('')
  const [age, setAge] = createSignal('0')
  const [customAge, setCustomAge] = createSignal('')

  const now = useNow()
  const [searchId, setSearchId] = createSignal<string | null>(null)
  const [usageId, setUsageId] = createSignal<string | null>(null)
  const [result, setResult] = createSignal<FileSearch | null>(null)
  const [uses, setUses] = createSignal<Record<string, FileUse>>({})
  const [failure, setFailure] = createSignal('')
  const [deleting, setDeleting] = createSignal(false)
  const [confirming, setConfirming] = createSignal(false)
  const [outcome, setOutcome] = createSignal<DeleteResult | null>(null)
  const [selected, setSelected] = createStore<Record<string, boolean>>({})

  const searchJob = () => jobs().find((job) => job.id === searchId()) ?? null
  const usageJob = () => jobs().find((job) => job.id === usageId()) ?? null
  const searching = () => searchJob()?.state === 'running'
  const checking = () => usageJob()?.state === 'running'

  const minBytes = () => {
    if (minimum() !== 'custom') return Number(minimum()) * MB
    const value = Number(customSize().replace(',', '.'))
    return Number.isFinite(value) && value > 0 ? Math.round(value * MB) : 0
  }
  const days = () => (age() === 'custom' ? Math.max(0, Math.floor(Number(customAge()) || 0)) : Number(age()))
  const canSearch = () => extensions().trim() !== '' || minBytes() > 0

  startPolling()

  const byPath = (list: FileUse[] | null) => Object.fromEntries((list ?? []).map((item) => [item.path, item]))

  async function search(event?: SubmitEvent) {
    event?.preventDefault()
    if (!canSearch() || searching()) return
    setFailure('')
    setOutcome(null)
    try {
      const answer = await post<Started>('/files/search', {
        path: folder().trim() || '/',
        ext: extensions(),
        min: minBytes(),
        days: days(),
      })
      setSearchId(answer.job.id)
      sessionStorage.setItem(MEMORY, JSON.stringify({ search: answer.job.id, usage: null }))
      await follow(answer.job)
    } catch (error) {
      setFailure(messageOf(error))
    }
  }

  /** Waits for a search, shows its files, then checks where each one is used. */
  async function follow(job: Job) {
    const finished = await track(job, { quiet: true })
    if (finished.state === 'cancelled') return
    const answer = await jobResult<FileSearch>(finished.id)
    if (finished.state !== 'done' || !answer.result) {
      setFailure(finished.message ?? 'The search did not finish.')
      return
    }
    setResult(answer.result)
    setSelected(reconcile({}))
    setUses({})
    setFilter('all')
    if (answer.result.files.length) await checkUsage(answer.result.files.map((file) => file.path))
  }

  async function checkUsage(paths: string[]) {
    try {
      const answer = await post<Started>('/files/usage', { paths })
      setUsageId(answer.job.id)
      sessionStorage.setItem(MEMORY, JSON.stringify({ search: searchId(), usage: answer.job.id }))
      await showUsage(answer.job)
    } catch (error) {
      toast.error(messageOf(error))
    }
  }

  async function showUsage(job: Job) {
    const finished = await track(job, { quiet: true })
    if (finished.state !== 'done') {
      if (finished.state === 'failed') toast.error(finished.message ?? 'The check did not finish.')
      return
    }
    const answer = await jobResult<FileUse[]>(finished.id)
    setUses(byPath(answer.result))
  }

  // Coming back to the page shows the last search and its check, even if they are still running.
  onMount(async () => {
    const saved = sessionStorage.getItem(MEMORY)
    if (!saved) return
    try {
      const { search: lastSearch, usage } = JSON.parse(saved) as { search: string | null; usage: string | null }
      if (!lastSearch) return
      const answer = await jobResult<FileSearch>(lastSearch)
      setSearchId(lastSearch)
      if (answer.job.state === 'running') return void follow(answer.job)
      if (!answer.result) return
      setResult(answer.result)
      if (!usage) return
      const checked = await jobResult<FileUse[]>(usage)
      setUsageId(usage)
      if (checked.job.state === 'running') return void showUsage(checked.job)
      setUses(byPath(checked.result))
    } catch {
      // The tasks are gone after an hour or a restart; the page starts empty.
      sessionStorage.removeItem(MEMORY)
    }
  })

  // ---- Filtering and sorting ----------------------------------------------------------

  const [filter, setFilter] = createSignal<'all' | Use>('all')
  const [text, setText] = createSignal('')
  const [sortBy, setSortBy] = createSignal<'size' | 'path' | 'modified'>('size')
  const [descending, setDescending] = createSignal(true)

  const counts = createMemo(() => {
    const all = result()?.files ?? []
    const of = (use: Use) => all.filter((file) => uses()[file.path]?.use === use).length
    return { all: all.length, unused: of('unused'), maybe: of('maybe'), used: of('used') }
  })

  const visible = createMemo(() => {
    const needle = text().trim().toLowerCase()
    const list = (result()?.files ?? []).filter((file) => {
      if (filter() !== 'all' && uses()[file.path]?.use !== filter()) return false
      if (!needle) return true
      return file.path.toLowerCase().includes(needle) || uses()[file.path]?.label.toLowerCase().includes(needle)
    })
    const direction = descending() ? -1 : 1
    const by = sortBy()
    return [...list].sort((a, b) => (by === 'path' ? a.path.localeCompare(b.path) : a[by] - b[by]) * direction)
  })

  function sort(column: 'size' | 'path' | 'modified') {
    if (sortBy() === column) setDescending(!descending())
    else {
      setSortBy(column)
      setDescending(column !== 'path')
    }
  }

  createEffect(on(filter, () => setSelected(reconcile({})), { defer: true }))

  // ---- Selection and deletion ---------------------------------------------------------

  const deletable = () => visible().filter((file) => !file.locked)
  const chosen = createMemo(() => (result()?.files ?? []).filter((file) => !file.locked && selected[file.path]))
  const chosenSize = () => chosen().reduce((sum, file) => sum + file.size, 0)
  const allChosen = () => deletable().length > 0 && deletable().every((file) => selected[file.path])
  const risky = () => chosen().filter((file) => uses()[file.path] && uses()[file.path]!.use !== 'unused')

  function toggleAll() {
    const next = !allChosen()
    for (const file of deletable()) setSelected(file.path, next)
  }

  async function remove(paths = chosen().map((file) => file.path)) {
    setConfirming(false)
    setDetails(false)
    setDeleting(true)
    try {
      const answer = await post<DeleteResult>('/files/delete', { paths })
      setOutcome(answer)
      if (answer.deleted) toast.success(`${answer.deleted} deleted, ${bytes(answer.freed)} freed.`)
      const gone = new Set(paths.filter((path) => !answer.failed.some((entry) => entry.path === path)))
      const current = result()
      if (current) {
        const removed = current.files.filter((file) => gone.has(file.path))
        setResult({
          ...current,
          files: current.files.filter((file) => !gone.has(file.path)),
          count: current.count - gone.size,
          total: Math.max(0, current.total - removed.reduce((sum, file) => sum + file.size, 0)),
        })
      }
      for (const path of gone) setSelected(path, undefined!)
    } catch (error) {
      toast.error(messageOf(error))
    }
    setDeleting(false)
  }

  // ---- Details ------------------------------------------------------------------------

  const [details, setDetails] = createSignal(false)
  const [shown, setShown] = createSignal<FoundFile | null>(null)
  const [single, setSingle] = createSignal<FoundFile | null>(null)

  function show(file: FoundFile) {
    setShown(file)
    setDetails(true)
  }

  function askDeleteOne(file: FoundFile) {
    setSingle(file)
    setDetails(false)
  }

  const SortIcon = (props: { column: 'size' | 'path' | 'modified' }) => (
    <Show when={sortBy() === props.column}>
      <Show when={descending()} fallback={<ArrowUp />}><ArrowDown /></Show>
    </Show>
  )

  const checked = () => Object.keys(uses()).length > 0
  const usageProgress = (job: Job) =>
    progressOf(job) ?? (job.steps.filter((entry) => entry.state === 'done').length / Math.max(1, job.steps.length)) * 100

  return (
    <>
      <Card>
        <CardHeader
          title="Find files"
          description="Look for files by type, size or age anywhere on the server. Balai then checks whether a website, a project or a program uses each one, so you can tell what is safe to delete."
        />
        <CardContent>
          <form id="file-search" onSubmit={search}>
            <div class="grid grid-2">
              <div class="field">
                <label class="label" for="extensions">File extensions</label>
                <input id="extensions" class="input" placeholder="png, zip, log" autocomplete="off" value={extensions()} onInput={(e) => setExtensions(e.currentTarget.value)} />
                <div class="row wrap" style={{ gap: '4px' }}>
                  <For each={PRESETS}>
                    {(preset) => <Button variant="outline" size="xs" onClick={() => setExtensions(preset.value)}>{preset.label}</Button>}
                  </For>
                </div>
              </div>
              <div class="field">
                <label class="label" for="folder">Folder</label>
                <input id="folder" class="input mono" placeholder="/" autocomplete="off" value={folder()} onInput={(e) => setFolder(e.currentTarget.value)} />
                <p class="hint">Use / to search the whole server.</p>
              </div>
              <div class="field">
                <label class="label" for="minimum">Size</label>
                <div class="row">
                  <select id="minimum" class="select" style={{ 'min-width': '10rem' }} value={minimum()} onChange={(e) => setMinimum(e.currentTarget.value)}>
                    <option value="0">Any size</option>
                    <option value="1">1 MB or more</option>
                    <option value="10">10 MB or more</option>
                    <option value="100">100 MB or more</option>
                    <option value="1024">1 GB or more</option>
                    <option value="custom">Your own size…</option>
                  </select>
                  <Show when={minimum() === 'custom'}>
                    <div class="suffix">
                      <input class="input" type="number" min="0" step="any" inputmode="decimal" placeholder="250" aria-label="Minimum size in MB"
                        value={customSize()} onInput={(e) => setCustomSize(e.currentTarget.value)} />
                      <span>MB or more</span>
                    </div>
                  </Show>
                </div>
              </div>
              <div class="field">
                <label class="label" for="age">Last changed</label>
                <div class="row">
                  <select id="age" class="select" style={{ 'min-width': '10rem' }} value={age()} onChange={(e) => setAge(e.currentTarget.value)}>
                    <option value="0">Any time</option>
                    <option value="30">More than 30 days ago</option>
                    <option value="90">More than 90 days ago</option>
                    <option value="365">More than a year ago</option>
                    <option value="custom">Your own number of days…</option>
                  </select>
                  <Show when={age() === 'custom'}>
                    <div class="suffix">
                      <input class="input" type="number" min="1" step="1" inputmode="numeric" placeholder="14" aria-label="Days since last change"
                        value={customAge()} onInput={(e) => setCustomAge(e.currentTarget.value)} />
                      <span>days or more</span>
                    </div>
                  </Show>
                </div>
              </div>
            </div>
          </form>
        </CardContent>
        <CardFooter>
          <p class="muted">
            {canSearch() ? 'Searching a whole disk can take a minute. You can cancel at any time.' : 'Give an extension or a minimum size.'}
          </p>
          <Button type="submit" form="file-search" disabled={!canSearch() || searching()}>
            <Show when={searching()} fallback={<Search />}><Spinner /></Show>
            {searching() ? 'Searching…' : 'Search'}
          </Button>
        </CardFooter>
      </Card>

      <Show when={searching() && searchJob()}>
        {(job) => (
          <Card>
            <CardHeader
              title={job().title}
              description={<span class="num">{job().now ?? 'Starting…'} · {durationOf(job(), now())}</span>}
              action={<Button variant="outline" size="sm" onClick={() => cancel(job())}><X />Cancel</Button>}
            />
          </Card>
        )}
      </Show>

      <Show when={failure()}>
        <Alert destructive icon={<TriangleAlert />} title="The search did not run">{failure()}</Alert>
      </Show>

      <Show when={outcome()?.failed.length}>
        <Alert destructive icon={<TriangleAlert />} title={`${outcome()!.failed.length} could not be deleted`}>
          <ul>
            <For each={outcome()!.failed.slice(0, 8)}>{(entry) => <li class="break">{entry.path}: {entry.message}</li>}</For>
          </ul>
        </Alert>
      </Show>

      <Show when={result()}>
        {(res) => (
          <Card class={res().files.length ? 'tight' : ''}>
            <CardHeader
              title={`${res().count} ${res().count === 1 ? 'file' : 'files'}, ${bytes(res().total)}`}
              description={
                <>
                  In <span class="mono">{res().path}</span>.{' '}
                  {res().truncated ? `Only the ${res().files.length} largest are listed. ` : ''}
                  Files that belong to the system are shown but cannot be deleted from here.
                </>
              }
            />

            <Show when={checking() && usageJob()}>
              {(job) => (
                <CardContent class="col">
                  <div class="row" style={{ gap: '12px' }}>
                    <Spinner />
                    <p class="grow truncate">{job().now ?? 'Checking where each file is used…'}</p>
                    <Button variant="ghost" size="sm" onClick={() => cancel(job())}>Stop checking</Button>
                  </div>
                  <Progress value={usageProgress(job())} />
                </CardContent>
              )}
            </Show>

            <Show when={res().files.length}>
              <CardContent class="row wrap" >
                <Tabs
                  value={filter()}
                  onChange={setFilter}
                  items={[
                    { value: 'all', label: <>All <span class="muted num">{counts().all}</span></> },
                    { value: 'unused', label: <>Not used <span class="muted num">{counts().unused}</span></>, disabled: !checked() },
                    { value: 'maybe', label: <>Unsure <span class="muted num">{counts().maybe}</span></>, disabled: !checked() },
                    { value: 'used', label: <>In use <span class="muted num">{counts().used}</span></>, disabled: !checked() },
                  ]}
                />
                <input
                  class="input"
                  style={{ 'max-width': '20rem', 'margin-left': 'auto' }}
                  placeholder="Filter by path or use, such as releases or toscani"
                  aria-label="Filter the list"
                  value={text()}
                  onInput={(e) => setText(e.currentTarget.value)}
                />
              </CardContent>
            </Show>

            <Show
              when={visible().length}
              fallback={
                <CardContent>
                  <Empty title="Nothing found" description={res().files.length ? 'No file matches this filter.' : 'No file matches in that folder.'} />
                </CardContent>
              }
            >
              <CardContent class="flush">
                <div class="table-wrap">
                  <table>
                    <thead>
                      <tr>
                        <th style={{ width: '40px' }}>
                          <input type="checkbox" class="checkbox" checked={allChosen()} disabled={!deletable().length || deleting()} aria-label="Select all shown" onChange={toggleAll} />
                        </th>
                        <th><button type="button" class="sort" onClick={() => sort('path')}>File <SortIcon column="path" /></button></th>
                        <th>Use</th>
                        <th><button type="button" class="sort" onClick={() => sort('modified')}>Last changed <SortIcon column="modified" /></button></th>
                        <th class="right"><button type="button" class="sort" onClick={() => sort('size')}>Size <SortIcon column="size" /></button></th>
                      </tr>
                    </thead>
                    <tbody>
                      <For each={visible().slice(0, 1000)}>
                        {(file) => (
                          <tr class="click" onClick={() => show(file)}>
                            <td onClick={(e) => e.stopPropagation()}>
                              <input type="checkbox" class="checkbox" checked={!!selected[file.path]} disabled={file.locked || deleting()} aria-label={`Select ${file.path}`}
                                onChange={(e) => setSelected(file.path, e.currentTarget.checked)} />
                            </td>
                            <td class="cell-max">
                              <span class="row">
                                <FileIcon path={file.path} />
                                <span class="truncate mono" title={file.path}>{file.path}</span>
                                <Show when={file.locked}><Badge tone="idle">System</Badge></Show>
                              </span>
                            </td>
                            <td class="nowrap">
                              <Show
                                when={uses()[file.path]}
                                fallback={<Show when={checking()} fallback={<span class="muted small">Not checked</span>}><Skeleton height="20px" width="112px" /></Show>}
                              >
                                {(use) => <UseBadge use={use()} />}
                              </Show>
                            </td>
                            <td class="muted nowrap">{dateTime(file.modified)}</td>
                            <td class="right num">{bytes(file.size)}</td>
                          </tr>
                        )}
                      </For>
                    </tbody>
                  </table>
                </div>
              </CardContent>
            </Show>

            <Show when={res().files.length}>
              <CardFooter>
                <p class="muted">{chosen().length ? `${chosen().length} selected, ${bytes(chosenSize())}` : 'Click a file to see where it is used.'}</p>
                <Button variant="destructive" disabled={!chosen().length || deleting()} onClick={() => setConfirming(true)}>
                  <Show when={deleting()} fallback={<Trash2 />}><Spinner /></Show>
                  Delete selected
                </Button>
              </CardFooter>
            </Show>
          </Card>
        )}
      </Show>

      <FileDetails
        open={details()}
        file={shown()}
        use={shown() ? uses()[shown()!.path] ?? null : null}
        checking={checking()}
        onClose={() => setDetails(false)}
        onDelete={askDeleteOne}
      />

      <Confirm
        open={confirming()}
        title={`Delete ${chosen().length} ${chosen().length === 1 ? 'file' : 'files'}?`}
        description={`${bytes(chosenSize())} will be freed. The files are removed for good: there is no trash to restore them from.`}
        action="Delete"
        destructive
        onConfirm={() => void remove()}
        onClose={() => setConfirming(false)}
      >
        <Show when={risky().length}>
          <Alert destructive icon={<TriangleAlert />} title={`${risky().length} of them may still be in use`}>
            <ul>
              <For each={risky().slice(0, 5)}>{(file) => <li class="break">{baseName(file.path)}: {uses()[file.path]!.label}</li>}</For>
              <Show when={risky().length > 5}><li>and {risky().length - 5} more</li></Show>
            </ul>
          </Alert>
        </Show>
        <ul class="box break">
          <For each={chosen().slice(0, 20)}>{(file) => <li>{file.path}</li>}</For>
          <Show when={chosen().length > 20}><li class="muted" style={{ 'font-family': 'var(--font)' }}>and {chosen().length - 20} more</li></Show>
        </ul>
      </Confirm>

      <Confirm
        open={single() !== null}
        title={`Delete ${baseName(single()?.path ?? '')}?`}
        description={
          <Show when={single()}>
            {(file) => (
              <>
                {bytes(file().size)} will be freed. The file is removed for good.
                <Show when={uses()[file().path] && uses()[file().path]!.use !== 'unused'}>
                  {' '}Balai thinks it may still be in use: {uses()[file().path]!.label.toLowerCase()}.
                </Show>
              </>
            )}
          </Show>
        }
        action="Delete"
        destructive
        onConfirm={() => {
          const path = single()!.path
          setSingle(null)
          void remove([path])
        }}
        onClose={() => setSingle(null)}
      />
    </>
  )
}
