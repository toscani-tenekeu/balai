import { Navigate, Route, Router, useLocation, useNavigate, type RouteSectionProps } from '@solidjs/router'
import { createEffect, ErrorBoundary, lazy, Show, Suspense, type JSX } from 'solid-js'
import { render } from 'solid-js/web'
import { whenSignedOut } from './api'
import { ConnectionNotice } from './components/ConnectionNotice'
import { Layout } from './components/Layout'
import { Toaster } from './components/Toaster'
import { loadSession, setSignedIn, signedIn } from './session'
import './style.css'

const Overview = lazy(() => import('./pages/Overview'))
const Packages = lazy(() => import('./pages/Packages'))
const Files = lazy(() => import('./pages/Files'))
const Cleanup = lazy(() => import('./pages/Cleanup'))
const Settings = lazy(() => import('./pages/Settings'))
const Login = lazy(() => import('./pages/Login'))
const Setup = lazy(() => import('./pages/Setup'))

const names: Record<string, string> = {
  '/': 'Overview', '/packages': 'Packages', '/files': 'Files', '/cleanup': 'Cleanup',
  '/settings': 'Settings', '/login': 'Sign in', '/setup': 'Setup',
}

const chunkLoadError = /Failed to fetch dynamically imported module|Importing a module script failed|ChunkLoadError|Loading chunk .* failed/i
const chunkReloadKey = 'balai:chunk-reload-at'

/** After an update the old page asks for chunks that are gone: reload once to get the new ones. */
function reloadOnStaleChunk(error: unknown): boolean {
  if (!(error instanceof Error) || !chunkLoadError.test(error.message)) return false
  try {
    const now = Date.now()
    const last = Number(sessionStorage.getItem(chunkReloadKey)) || 0
    if (now - last < 30_000) return false
    sessionStorage.setItem(chunkReloadKey, String(now))
    location.reload()
    return true
  } catch {
    // Without session storage, show the error instead of risking an endless reload loop.
    return false
  }
}

function Root(props: RouteSectionProps) {
  const loc = useLocation()
  const navigate = useNavigate()
  createEffect(() => {
    const name = names[loc.pathname]
    document.title = name ? `${name} · Balai` : 'Balai'
  })
  whenSignedOut(() => {
    setSignedIn(false)
    if (!['/login', '/setup'].includes(location.pathname)) navigate('/login')
  })
  return (
    <>
      <ErrorBoundary
        fallback={(error) => {
          reloadOnStaleChunk(error)
          return <p class="main">{error instanceof Error ? error.message : 'Something went wrong.'}</p>
        }}
      >
        <Suspense>{props.children}</Suspense>
      </ErrorBoundary>
      <ConnectionNotice />
      <Toaster />
    </>
  )
}

/** Pages behind the sign-in: the session is checked once, then kept up to date by the API calls. */
function Protected(props: RouteSectionProps) {
  if (signedIn() === null) void loadSession()
  return (
    <Show when={signedIn() !== null}>
      <Show when={signedIn()} fallback={<Navigate href="/login" />}>
        <Layout>{props.children as JSX.Element}</Layout>
      </Show>
    </Show>
  )
}

render(
  () => (
    <Router root={Root}>
      <Route path="/login" component={Login} />
      <Route path="/setup" component={Setup} />
      <Route path="/" component={Protected}>
        <Route path="/" component={Overview} />
        <Route path="/packages" component={Packages} />
        <Route path="/files" component={Files} />
        <Route path="/cleanup" component={Cleanup} />
        <Route path="/settings" component={Settings} />
      </Route>
      <Route path="*" component={() => <Navigate href="/" />} />
    </Router>
  ),
  document.getElementById('app')!,
)
