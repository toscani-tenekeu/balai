import { A, useLocation, useNavigate } from '@solidjs/router'
import { BrushCleaning, HardDrive, LayoutDashboard, LogOut, Moon, Package, Settings, Sun } from 'lucide-solid'
import { createSignal, For, onMount, Show, type JSX, type ParentProps } from 'solid-js'
import { post } from '../api'
import { loadUpdateState, setSignedIn, updateAvailable } from '../session'
import { mode, setMode } from '../theme'
import { TasksMenu } from './TasksMenu'
import { Button, Confirm, Tabs } from './ui'

interface Section { id: string; label: string; icon: () => JSX.Element; tabs: { to: string; label: string }[] }

/** The top bar holds these sections; a section with more than one page shows them as tabs. */
const sections: Section[] = [
  { id: 'overview', label: 'Overview', icon: () => <LayoutDashboard />, tabs: [{ to: '/', label: 'Overview' }] },
  { id: 'packages', label: 'Packages', icon: () => <Package />, tabs: [{ to: '/packages', label: 'Packages' }] },
  {
    id: 'storage', label: 'Storage', icon: () => <HardDrive />,
    tabs: [{ to: '/files', label: 'Files' }, { to: '/cleanup', label: 'Cleanup' }],
  },
]

const sectionOf = (path: string) => sections.find((s) => s.tabs.some((t) => t.to === path))

export function Layout(props: ParentProps) {
  const location = useLocation()
  const navigate = useNavigate()
  const [confirming, setConfirming] = createSignal(false)
  const section = () => sectionOf(location.pathname)

  async function signOut() {
    setConfirming(false)
    await post('/logout').catch(() => null)
    setSignedIn(false)
    navigate('/login')
  }

  onMount(loadUpdateState)

  return (
    <div class="page">
      <header class="topbar">
        <div class="topbar-inner">
          <A href="/" class="brand">
            <div class="logo"><BrushCleaning style={{ width: '16px', height: '16px' }} /></div>
            <div class="brand-text">
              <span class="medium">Balai</span>
              <span class="muted small">Server care</span>
            </div>
          </A>

          <nav class="nav">
            <For each={sections}>
              {(item) => (
                <A href={item.tabs[0]!.to} class={section()?.id === item.id ? 'active' : ''} end>
                  {item.icon()}
                  {item.label}
                </A>
              )}
            </For>
            <A href="/settings" class={location.pathname === '/settings' ? 'active' : ''}>
              <Settings />
              Settings
              <Show when={updateAvailable()}><span class="dot" aria-label="Update available" /></Show>
            </A>
          </nav>

          <div class="actions">
            <TasksMenu />
            <Button
              variant="ghost"
              size="icon"
              aria-label={mode() === 'dark' ? 'Use light theme' : 'Use dark theme'}
              onClick={() => setMode(mode() === 'dark' ? 'light' : 'dark')}
            >
              <Show when={mode() === 'dark'} fallback={<Moon />}><Sun /></Show>
            </Button>
            <Button variant="ghost" size="icon" aria-label="Sign out" title="Sign out" onClick={() => setConfirming(true)}>
              <LogOut />
            </Button>
          </div>
        </div>
      </header>

      <Confirm
        open={confirming()}
        title="Sign out?"
        description="You will need the admin password to sign in again."
        action="Sign out"
        onConfirm={signOut}
        onClose={() => setConfirming(false)}
      />

      <main class="main">
        <Show when={section() && section()!.tabs.length > 1}>
          <div>
            <Tabs
              value={location.pathname}
              onChange={(path) => path !== location.pathname && navigate(path)}
              items={section()!.tabs.map((tab) => ({ value: tab.to, label: tab.label }))}
            />
          </div>
        </Show>
        {props.children}
      </main>
    </div>
  )
}
