import { CircleCheck, RefreshCw, Search, TriangleAlert } from 'lucide-solid'
import { createEffect, createMemo, createSignal, For, on, onCleanup, onMount, Show } from 'solid-js'
import { api, messageOf, post } from '../api'
import { RiskBadge } from '../components/RiskBadge'
import { SortHead } from '../components/SortHead'
import { UpdatePlanSummary } from '../components/UpdatePlanSummary'
import { Alert, Badge, Button, Card, CardContent, CardHeader, Confirm, Dialog, Empty, LoadError, Skeleton, Skeletons, Spinner, Tabs } from '../components/ui'
import { bytes, duration, signedBytes } from '../format'
import { useResource } from '../resource'
import { useSorting } from '../sorting'
import { toast } from '../toast'
import type { ActionResult, InstalledPackage, PackageJob, PackageState, PlanPackage, RemovalPlan, UpdatePlan } from '../types'

type Pending =
  | { kind: 'upgrade'; name: string | null }
  | { kind: 'remove'; name: string; plan: RemovalPlan | null; error: string }

type Upgrade = PackageState['upgrades'][number]

export default function Packages() {
  const { data, error, refresh } = useResource<PackageState>('/packages')
  const { data: installed, error: installedError, refresh: refreshInstalled } = useResource<InstalledPackage[]>('/packages/installed')

  const [tab, setTab] = createSignal<'updates' | 'installed'>('updates')
  const [refreshing, setRefreshing] = createSignal(false)
  const [search, setSearch] = createSignal('')
  const [scope, setScope] = createSignal<'manual' | 'all'>('manual')
  const [pending, setPending] = createSignal<Pending | null>(null)
  const [purge, setPurge] = createSignal(false)
  const [job, setJob] = createSignal<PackageJob | null>(null)
  const [showJob, setShowJob] = createSignal(false)
  let timer: ReturnType<typeof setInterval> | undefined

  const security = () => data()?.upgrades.filter((item) => item.security).length ?? 0

  // What installing everything takes: download, disk space, time. Worked out again whenever the list changes.
  const [plan, setPlan] = createSignal<UpdatePlan | null>(null)
  const [planError, setPlanError] = createSignal('')
  async function loadPlan() {
    if (!data()?.upgrades.length) {
      setPlan(null)
      return
    }
    setPlanError('')
    try {
      setPlan(await api<UpdatePlan>('/packages/plan'))
    } catch (failure) {
      setPlanError(messageOf(failure))
    }
  }
  createEffect(on(() => data()?.checkedAt, () => void loadPlan()))
  const sizeOf = createMemo(() => new Map<string, PlanPackage>((plan()?.packages ?? []).map((item) => [item.name, item])))

  // The plan for the update being confirmed.
  const [onePlan, setOnePlan] = createSignal<UpdatePlan | null>(null)
  const [onePlanError, setOnePlanError] = createSignal('')

  const [updateFilter, setUpdateFilter] = createSignal<'all' | 'security' | 'restart' | 'risky'>('all')
  const [updateSearch, setUpdateSearch] = createSignal('')
  const shownUpdates = createMemo(() => {
    const term = updateSearch().trim().toLowerCase()
    return (data()?.upgrades ?? []).filter((item) => {
      if (updateFilter() === 'security' && !item.security) return false
      if (updateFilter() === 'restart' && !sizeOf().get(item.name)?.restart) return false
      if (updateFilter() === 'risky' && (sizeOf().get(item.name)?.risk.level ?? 'safe') === 'safe') return false
      return !term || item.name.toLowerCase().includes(term)
    })
  })
  const busy = () => job()?.running === true

  const matching = createMemo(() => {
    const term = search().trim().toLowerCase()
    return (installed() ?? []).filter((item) => {
      if (scope() === 'manual' && !item.manual) return false
      return !term || item.name.toLowerCase().includes(term) || item.summary.toLowerCase().includes(term)
    })
  })
  const installedSort = useSorting<InstalledPackage>(matching, { name: (item) => item.name, size: (item) => item.size }, { by: 'name', descending: false })
  const visible = () => installedSort.sorted().slice(0, 200)

  const updateSort = useSorting<Upgrade>(
    shownUpdates,
    {
      name: (item) => item.name,
      download: (item) => sizeOf().get(item.name)?.download,
      change: (item) => sizeOf().get(item.name)?.change,
    },
    { by: 'name', descending: false },
  )

  async function refreshLists() {
    setRefreshing(true)
    try {
      toast.success((await post<ActionResult>('/packages/refresh')).message)
    } catch (failure) {
      toast.error(messageOf(failure))
    }
    await refresh()
    setRefreshing(false)
  }

  async function askRemove(item: InstalledPackage) {
    setPurge(false)
    setPending({ kind: 'remove', name: item.name, plan: null, error: '' })
    const same = () => {
      const p = pending()
      return p?.kind === 'remove' && p.name === item.name ? p : null
    }
    try {
      const answer = await api<RemovalPlan>(`/packages/removal?name=${encodeURIComponent(item.name)}`)
      if (same()) setPending({ ...same()!, plan: answer })
    } catch (failure) {
      if (same()) setPending({ ...same()!, error: messageOf(failure) })
    }
  }

  const removal = () => {
    const p = pending()
    return p?.kind === 'remove' ? p : null
  }
  const upgrade = createMemo(() => {
    const p = pending()
    return p?.kind === 'upgrade' ? p : null
  })
  createEffect(
    on(upgrade, async (target) => {
      setOnePlan(null)
      setOnePlanError('')
      if (!target) return
      if (target.name === null && plan()) {
        setOnePlan(plan())
        return
      }
      try {
        const answer = await api<UpdatePlan>(`/packages/plan${target.name ? `?name=${encodeURIComponent(target.name)}` : ''}`)
        if (upgrade() === target) setOnePlan(answer)
      } catch (failure) {
        if (upgrade() === target) setOnePlanError(messageOf(failure))
      }
    }),
  )
  const blocked = () => (removal()?.plan?.blocked.length ?? 0) > 0
  const others = () => removal()?.plan?.removed.filter((name) => name !== removal()?.name) ?? []

  async function poll() {
    try {
      const state = await api<{ job: PackageJob | null }>('/packages/job')
      const wasRunning = busy()
      setJob(state.job)
      if (state.job?.running) {
        timer ??= setInterval(() => void poll(), 1500)
      } else {
        clearInterval(timer)
        timer = undefined
        if (wasRunning) {
          if (state.job?.ok) toast.success(`${state.job.title}: done.`)
          else toast.error(`${state.job?.title ?? 'The operation'} failed.`)
          void refresh()
          void refreshInstalled()
        }
      }
    } catch {
      // The next tick tries again.
    }
  }

  async function confirm() {
    const target = pending()
    if (!target) return
    setPending(null)
    try {
      if (target.kind === 'upgrade') await post<ActionResult>('/packages/upgrade', { name: target.name })
      else await post<ActionResult>('/packages/remove', { name: target.name, purge: purge() })
      setShowJob(true)
      await poll()
    } catch (failure) {
      toast.error(messageOf(failure))
    }
  }

  onMount(poll)
  onCleanup(() => clearInterval(timer))

  const first = () => onePlan()?.packages[0]

  return (
    <>
      <LoadError message={error() || installedError()} />

      <Show when={data()?.rebootRequired}>
        <Alert icon={<TriangleAlert />} title="A restart is needed">
          Some installed updates only take effect after the server restarts
          {data()!.rebootPackages.length ? `: ${data()!.rebootPackages.slice(0, 6).join(', ')}` : ''}.
        </Alert>
      </Show>

      <Show when={job() && (job()!.running || !showJob()) && job()}>
        {(j) => (
          <Alert
            destructive={j().ok === false}
            icon={j().running ? <Spinner /> : j().ok ? <CircleCheck /> : <TriangleAlert />}
            title={`${j().title}${j().running ? '…' : j().ok ? ': done' : ': failed'}`}
          >
            <Button variant="link" onClick={() => setShowJob(true)}>Show the output</Button>
          </Alert>
        )}
      </Show>

      <div>
        <Tabs
          value={tab()}
          onChange={setTab}
          items={[
            { value: 'updates', label: `Updates${data() ? ` ${data()!.upgrades.length}` : ''}` },
            { value: 'installed', label: 'Installed' },
          ]}
        />
      </div>

      <Show when={data() && !data()!.manager}>
        <Alert icon={<TriangleAlert />} title="Packages are not available on this system">
          Balai manages packages with apt, dnf, yum, zypper, pacman or apk, and none of them was found here.
        </Alert>
      </Show>

      <Show when={tab() === 'updates'}>
        <Card>
          <CardHeader
            title={data() ? `${data()!.upgrades.length} ${data()!.upgrades.length === 1 ? 'update' : 'updates'} available` : 'Updates'}
            description={
              <Show when={data()}>
                {(d) => (
                  <>
                    {security() ? `${security()} for security. ` : ''}
                    {d().indexAge !== null ? `Package lists refreshed ${duration(d().indexAge!)} ago. ` : ''}
                    {d().manager && !d().canUpgradeOne ? 'This system updates all packages together.' : ''}
                  </>
                )}
              </Show>
            }
            action={
              <>
                <Button variant="outline" size="sm" disabled={refreshing() || busy()} onClick={refreshLists}>
                  <Show when={refreshing()} fallback={<RefreshCw />}><Spinner /></Show>
                  Refresh lists
                </Button>
                <Show when={data()?.upgrades.length}>
                  <Button size="sm" disabled={busy()} onClick={() => setPending({ kind: 'upgrade', name: null })}>Install all</Button>
                </Show>
              </>
            }
          />
          <Show when={data()?.upgrades.length}>
            <CardContent class="col gap-4">
              <UpdatePlanSummary plan={plan()} error={planError()} />
              <div class="row wrap">
                <div class="search">
                  <Search />
                  <input class="input" placeholder="Filter updates" aria-label="Filter updates" value={updateSearch()} onInput={(e) => setUpdateSearch(e.currentTarget.value)} />
                </div>
                <Tabs
                  value={updateFilter()}
                  onChange={setUpdateFilter}
                  items={[
                    { value: 'all', label: 'All' },
                    { value: 'security', label: `Security ${security()}`, hidden: !data()!.tracksSecurity },
                    { value: 'restart', label: `Need a restart ${plan()?.restart.length ?? 0}`, hidden: !plan()?.restart.length },
                    { value: 'risky', label: `Blocked or risky ${(plan()?.blocked ?? 0) + (plan()?.risky ?? 0)}`, hidden: !plan() || !(plan()!.blocked + plan()!.risky) },
                  ]}
                />
              </div>
            </CardContent>
          </Show>
          <CardContent class={data()?.upgrades.length ? 'flush' : ''}>
            <Show when={data()} fallback={<Skeletons count={5} height="36px" />}>
              {(d) => (
                <Show
                  when={d().upgrades.length}
                  fallback={<Empty title="Everything is up to date" description="Refresh the lists to check the software sources again." />}
                >
                  <div class="table-wrap">
                    <table>
                      <thead>
                        <tr>
                          <SortHead label="Package" column="name" sortBy={updateSort.sortBy()} descending={updateSort.descending()} onSort={(c) => updateSort.toggle(c, true)} />
                          <th>Installed</th>
                          <th>Available</th>
                          <Show when={d().tracksSecurity}><th>Type</th></Show>
                          <th>Risk</th>
                          <SortHead label="Download" column="download" align="right" sortBy={updateSort.sortBy()} descending={updateSort.descending()} onSort={(c) => updateSort.toggle(c)} />
                          <SortHead label="Size change" column="change" align="right" sortBy={updateSort.sortBy()} descending={updateSort.descending()} onSort={(c) => updateSort.toggle(c)} />
                          <th style={{ width: '80px' }}><span class="sr-only">Actions</span></th>
                        </tr>
                      </thead>
                      <tbody>
                        <For each={updateSort.sorted()}>
                          {(item) => (
                            <tr>
                              <td class="medium">{item.name}</td>
                              <td class="muted mono truncate cell-mid">{item.current}</td>
                              <td class="mono truncate cell-mid">{item.next}</td>
                              <Show when={d().tracksSecurity}>
                                <td><Badge tone={item.security ? 'bad' : 'idle'}>{item.security ? 'Security' : 'Regular'}</Badge></td>
                              </Show>
                              <td>
                                <Show when={sizeOf().get(item.name)} fallback={<Show when={!plan() && !planError()}><Skeleton height="20px" width="64px" /></Show>}>
                                  {(p) => <RiskBadge risk={p().risk} />}
                                </Show>
                              </td>
                              <td class="muted right nowrap num">
                                {sizeOf().get(item.name)?.cached
                                  ? 'Downloaded'
                                  : sizeOf().get(item.name)?.download != null
                                    ? bytes(sizeOf().get(item.name)!.download)
                                    : '—'}
                              </td>
                              <td class="muted right nowrap num">{signedBytes(sizeOf().get(item.name)?.change)}</td>
                              <td class="right">
                                <Show when={d().canUpgradeOne}>
                                  <Button variant="outline" size="sm" disabled={busy()} onClick={() => setPending({ kind: 'upgrade', name: item.name })}>Update</Button>
                                </Show>
                              </td>
                            </tr>
                          )}
                        </For>
                        <Show when={!shownUpdates().length}>
                          <tr><td colSpan={9} class="empty-row">No update matches.</td></tr>
                        </Show>
                      </tbody>
                    </table>
                  </div>
                </Show>
              )}
            </Show>
          </CardContent>
        </Card>
      </Show>

      <Show when={tab() === 'installed'}>
        <div class="row wrap">
          <div class="search" style={{ 'max-width': '24rem' }}>
            <Search />
            <input class="input" placeholder="Filter packages" aria-label="Filter packages" value={search()} onInput={(e) => setSearch(e.currentTarget.value)} />
          </div>
          <Tabs value={scope()} onChange={setScope} items={[{ value: 'manual', label: 'Installed by you' }, { value: 'all', label: 'Everything' }]} />
          <Show when={installed()}>
            <p class="muted" style={{ 'margin-left': 'auto' }}>
              {matching().length} {matching().length === 1 ? 'package' : 'packages'}
              {matching().length > visible().length ? `, first ${visible().length} shown` : ''}
            </p>
          </Show>
        </div>

        <Card class="tight" >
          <CardContent class="flush">
            <Show when={installed()} fallback={<div style={{ padding: '16px' }}><Skeletons count={8} height="40px" /></div>}>
              <div class="table-wrap">
                <table>
                  <thead>
                    <tr>
                      <SortHead label="Package" column="name" sortBy={installedSort.sortBy()} descending={installedSort.descending()} onSort={(c) => installedSort.toggle(c, true)} />
                      <th>Version</th>
                      <SortHead label="Size" column="size" align="right" sortBy={installedSort.sortBy()} descending={installedSort.descending()} onSort={(c) => installedSort.toggle(c)} />
                      <th style={{ width: '112px' }}><span class="sr-only">Actions</span></th>
                    </tr>
                  </thead>
                  <tbody>
                    <For each={visible()}>
                      {(item) => (
                        <tr>
                          <td class="cell-max">
                            <p class="truncate medium">{item.name}</p>
                            <p class="truncate muted small">{item.summary}</p>
                          </td>
                          <td class="muted mono truncate" style={{ 'max-width': '10rem' }}>{item.version}</td>
                          <td class="right num">{bytes(item.size)}</td>
                          <td class="right">
                            <Show when={!item.locked} fallback={<Badge tone="idle">System</Badge>}>
                              <Button variant="outline" size="sm" disabled={busy()} onClick={() => askRemove(item)}>Uninstall</Button>
                            </Show>
                          </td>
                        </tr>
                      )}
                    </For>
                    <Show when={!visible().length}>
                      <tr><td colSpan={4} class="empty-row">No package matches.</td></tr>
                    </Show>
                  </tbody>
                </table>
              </div>
            </Show>
          </CardContent>
        </Card>
      </Show>

      <Confirm
        open={!!upgrade()}
        size="wide"
        title={upgrade()?.name ? `Update ${upgrade()!.name}?` : `Install all ${data()?.upgrades.length ?? ''} updates?`}
        description="Depending on the system, services that belong to an updated package restart during the installation and can be unavailable for a moment, or keep running the old version until they are restarted. Your configuration files are kept as they are."
        action={upgrade()?.name ? 'Update' : 'Install all'}
        onConfirm={confirm}
        onClose={() => setPending(null)}
      >
        <Show when={upgrade()?.name && first() && first()!.risk.level !== 'safe'}>
          <Alert
            destructive={first()!.risk.level === 'blocked'}
            icon={<TriangleAlert />}
            title={first()!.risk.level === 'blocked' ? 'This update is blocked' : 'Check before updating'}
          >
            <ul class="bullets"><For each={first()!.risk.reasons}>{(reason) => <li>{reason}</li>}</For></ul>
          </Alert>
        </Show>
        <Show when={!upgrade()?.name && onePlan() && onePlan()!.blocked + onePlan()!.risky}>
          <Alert icon={<TriangleAlert />} title={`${onePlan()!.blocked} blocked, ${onePlan()!.risky} to check first`}>
            Blocked updates are left out of "Install all". The ones to check first restart services, change major versions or
            need a server restart: see the Risk column.
          </Alert>
        </Show>
        <UpdatePlanSummary plan={onePlan()} error={onePlanError()} compact />
      </Confirm>

      <Confirm
        open={!!removal()}
        title={`Uninstall ${removal()?.name ?? ''}?`}
        description={
          <Show when={removal()}>
            {(r) => (
              <Show when={!r().error} fallback={r().error}>
                <Show when={r().plan} fallback="Working out what would be removed…">
                  {(p) => (
                    <Show
                      when={!blocked()}
                      fallback={`This cannot be done from here: it would also remove ${p().blocked.slice(0, 5).join(', ')}, which the system needs to run.`}
                    >
                      The program stops and is removed from the server, freeing about {bytes(p().size)}. Anything that depends on it stops working.
                    </Show>
                  )}
                </Show>
              </Show>
            )}
          </Show>
        }
        cancel={blocked() || removal()?.error ? 'Close' : 'Cancel'}
        action={removal()?.plan && !blocked() ? 'Uninstall' : undefined}
        destructive
        onConfirm={confirm}
        onClose={() => setPending(null)}
      >
        <Show when={removal()?.plan && !blocked()}>
          <For each={removal()!.plan!.warnings}>{(warning) => <Alert destructive icon={<TriangleAlert />}>{warning}</Alert>}</For>
          <Show when={others().length}>
            <div class="col">
              <p>
                {others().length} other {others().length === 1 ? 'package goes' : 'packages go'} with it, because they depend on it or were only installed for it:
              </p>
              <ul class="box" style={{ 'max-height': '128px' }}><For each={others()}>{(name) => <li>{name}</li>}</For></ul>
            </div>
          </Show>
          <Show when={data()?.canPurge}>
            <div class="field h">
              <input type="checkbox" class="checkbox" id="purge" checked={purge()} onChange={(e) => setPurge(e.currentTarget.checked)} />
              <div class="grow">
                <label class="label" for="purge">Also delete its settings</label>
                <p class="hint">Removes the configuration files too. Data it stored elsewhere is not touched.</p>
              </div>
            </div>
          </Show>
        </Show>
      </Confirm>

      <Dialog open={showJob() && !!job()} onClose={() => setShowJob(false)} size="wider">
        <Show when={job()}>
          {(j) => (
            <>
              <div class="col">
                <h2 class="dialog-title">{j().title}</h2>
                <p class="dialog-desc">
                  {j().running
                    ? 'Running. You can close this window; the work continues on the server.'
                    : j().ok
                      ? 'Finished without errors.'
                      : 'Finished with an error. The last lines say why.'}
                </p>
              </div>
              <pre class="box tall" style={{ height: '320px' }}>{j().output.join('\n') || 'Waiting for output…'}</pre>
              <div class="dialog-footer" style={{ 'align-items': 'center' }}>
                <Show when={j().running}><Spinner class="" /></Show>
                <span class="grow" />
                <Button variant="outline" onClick={() => setShowJob(false)}>Close</Button>
              </div>
            </>
          )}
        </Show>
      </Dialog>
    </>
  )
}
