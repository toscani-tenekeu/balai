import { A, useLocation, useNavigate } from '@solidjs/router'
import { BrushCleaning, FileSearch, LayoutDashboard, LogOut, Moon, Package, PanelLeft, Settings, Sparkles, Sun } from 'lucide-solid'
import { createEffect, createSignal, For, on, onCleanup, onMount, Show, type JSX, type ParentProps } from 'solid-js'
import { post } from '../api'
import { pageNames } from '../pages'
import { loadUpdateState, setSignedIn, updateAvailable } from '../session'
import { mode, setMode } from '../theme'
import { TasksMenu } from './TasksMenu'
import { Button, Confirm } from './ui'

interface Link { to: string; label: string; icon: () => JSX.Element; tint: string }

/** The sidebar's groups. Each link's icon has its own colour, as in Classeur. */
const groups: { label: string; links: Link[] }[] = [
  {
    label: 'Server',
    links: [
      { to: '/', label: 'Overview', icon: () => <LayoutDashboard />, tint: 't-blue' },
      { to: '/packages', label: 'Packages', icon: () => <Package />, tint: 't-violet' },
    ],
  },
  {
    label: 'Storage',
    links: [
      { to: '/files', label: 'Files', icon: () => <FileSearch />, tint: 't-amber' },
      { to: '/cleanup', label: 'Cleanup', icon: () => <Sparkles />, tint: 't-green' },
    ],
  },
]

const KEY = 'balai-sidebar'
const phone = window.matchMedia('(max-width: 767px)')

function savedCollapsed() {
  try {
    return localStorage.getItem(KEY) === 'collapsed'
  } catch {
    return false
  }
}

export function Layout(props: ParentProps) {
  const location = useLocation()
  const navigate = useNavigate()
  const [confirming, setConfirming] = createSignal(false)
  const [collapsed, setCollapsed] = createSignal(savedCollapsed())
  const [isPhone, setIsPhone] = createSignal(phone.matches)
  const [drawer, setDrawer] = createSignal(false)

  function toggle() {
    if (isPhone()) return setDrawer(!drawer())
    const next = !collapsed()
    setCollapsed(next)
    try {
      localStorage.setItem(KEY, next ? 'collapsed' : 'open')
    } catch {
      // Kept for this visit only.
    }
  }

  const onMedia = (event: MediaQueryListEvent) => {
    setIsPhone(event.matches)
    setDrawer(false)
  }
  const onKey = (event: KeyboardEvent) => {
    if (event.key === 'b' && (event.metaKey || event.ctrlKey)) {
      event.preventDefault()
      toggle()
    } else if (event.key === 'Escape' && drawer()) setDrawer(false)
  }
  onMount(() => {
    phone.addEventListener('change', onMedia)
    document.addEventListener('keydown', onKey)
    void loadUpdateState()
  })
  onCleanup(() => {
    phone.removeEventListener('change', onMedia)
    document.removeEventListener('keydown', onKey)
  })
  // On a phone, opening a page closes the drawer.
  createEffect(on(() => location.pathname, () => setDrawer(false), { defer: true }))

  async function signOut() {
    setConfirming(false)
    await post('/logout').catch(() => null)
    setSignedIn(false)
    navigate('/login')
  }

  const iconsOnly = () => collapsed() && !isPhone()

  return (
    <div class="shell" data-collapsed={iconsOnly() || undefined} data-mobile-open={(isPhone() && drawer()) || undefined}>
      <aside class="sidebar" aria-label="Sidebar">
        <div class="sb-head">
          <A href="/" class="sb-item brand" activeClass="" inactiveClass="" title={iconsOnly() ? 'Balai' : undefined} end>
            <div class="logo"><BrushCleaning /></div>
            <div class="brand-text">
              <span style={{ 'font-weight': 600 }}>Balai</span>
              <span class="muted small">Server care</span>
            </div>
          </A>
        </div>

        <nav class="sb-body">
          <For each={groups}>
            {(group) => (
              <div class="sb-group">
                <p class="sb-label">{group.label}</p>
                <ul>
                  <For each={group.links}>
                    {(link) => (
                      <li>
                        <A
                          href={link.to}
                          class={`sb-item ${link.tint}`}
                          classList={{ active: location.pathname === link.to }}
                          title={iconsOnly() ? link.label : undefined}
                          aria-current={location.pathname === link.to ? 'page' : undefined}
                          end
                        >
                          {link.icon()}
                          <span>{link.label}</span>
                        </A>
                      </li>
                    )}
                  </For>
                </ul>
              </div>
            )}
          </For>
        </nav>

        <div class="sb-foot">
          <ul>
            <li>
              <A
                href="/settings"
                class="sb-item t-gray"
                classList={{ active: location.pathname === '/settings' }}
                title={iconsOnly() ? (updateAvailable() ? 'Settings: update available' : 'Settings') : undefined}
                aria-current={location.pathname === '/settings' ? 'page' : undefined}
              >
                <Settings />
                <span>Settings</span>
                <Show when={updateAvailable()}>
                  <span class="sb-badge">Update</span>
                  <span class="sb-dot" aria-label="Update available" />
                </Show>
              </A>
            </li>
            <li>
              <button type="button" class="sb-item t-gray" title={iconsOnly() ? 'Sign out' : undefined} onClick={() => setConfirming(true)}>
                <LogOut />
                <span>Sign out</span>
              </button>
            </li>
          </ul>
        </div>
      </aside>
      <div class="sb-scrim" onClick={() => setDrawer(false)} />

      <div class="inset">
        <header class="topbar">
          <Button variant="ghost" size="icon-sm" aria-label="Toggle sidebar" title="Toggle sidebar (Ctrl+B)" onClick={toggle}>
            <PanelLeft />
          </Button>
          <span class="vsep" />
          <h1>{pageNames[location.pathname] ?? ''}</h1>
          <span class="spacer" />
          <TasksMenu />
          <Button
            variant="ghost"
            size="icon"
            aria-label={mode() === 'dark' ? 'Use light theme' : 'Use dark theme'}
            onClick={() => setMode(mode() === 'dark' ? 'light' : 'dark')}
          >
            <Show when={mode() === 'dark'} fallback={<Moon />}><Sun /></Show>
          </Button>
        </header>
        <main class="main">{props.children}</main>
      </div>

      <Confirm
        open={confirming()}
        title="Sign out?"
        description="You will need the admin password to sign in again."
        action="Sign out"
        onConfirm={signOut}
        onClose={() => setConfirming(false)}
      />
    </div>
  )
}
