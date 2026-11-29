import { lstatSync, realpathSync, statSync, unlinkSync } from 'node:fs'
import { basename, normalize } from 'node:path'
import { root } from './config.ts'
import { type Job, startJob } from './jobs.ts'
import { formatBytes, lines, readText, spawn } from './sys.ts'
import { checkUsage, USAGE_STEPS } from './usage.ts'

export interface FoundFile {
  path: string
  size: number
  modified: number
  locked: boolean
}

/** Trees that belong to the operating system or to the package manager. */
const SYSTEM = [
  '/boot', '/dev', '/proc', '/sys', '/run', '/etc', '/bin', '/sbin', '/lib', '/lib32', '/lib64', '/libx32',
  '/usr', '/snap', '/var/lib/dpkg', '/var/lib/apt', '/var/lib/systemd', '/var/lib/docker',
  '/var/lib/containerd', '/var/lib/snapd', '/var/lib/lxc', '/var/lib/lxd', '/var/lib/incus',
]

/** Never walked by a search: virtual filesystems and container storage. */
const SKIP = [
  '/proc', '/sys', '/dev', '/run', '/snap', '/var/lib/docker', '/var/lib/containerd', '/var/lib/snapd',
  '/var/lib/lxc', '/var/lib/lxd', '/var/lib/incus',
]

const within = (path: string, parent: string) =>
  parent === '/' || path === parent || path.startsWith(`${parent}/`)

/** Swap files in use: deleting one while it is active can bring the server down. */
function swapFiles(): string[] {
  return lines(readText('/proc/swaps')).slice(1).map((line) => line.split(/\s+/)[0]!).concat('/swapfile', '/swap.img')
}

/** True for files the panel refuses to delete. */
export function isSystemPath(path: string): boolean {
  if (within(path, root) || swapFiles().includes(path)) return true
  if (within(path, '/usr/local') && path !== '/usr/local') return false
  return SYSTEM.some((dir) => within(path, dir))
}

function clean(path: unknown): string | null {
  if (typeof path !== 'string' || !path.startsWith('/') || path.includes('\0') || path.length > 4096) return null
  const tidy = normalize(path)
  return tidy.length > 1 ? tidy.replace(/\/+$/, '') : tidy
}

const EXTENSION = /^[a-z0-9][a-z0-9.+_-]{0,19}$/i
const MAX_RESULTS = 1000

export interface SearchInput {
  path: string
  extensions: string[]
  minBytes: number
  olderThanDays: number
}

export type FileSearch = {
  path: string
  extensions: string[]
  count: number
  total: number
  truncated: boolean
  files: FoundFile[]
}

/** Checks a search and starts it as a task. The matches arrive as find prints them, so the count moves. */
export function startSearch(input: SearchInput): { ok: true; job: Job } | { ok: false; message: string } {
  const extensions = [...new Set(input.extensions.map((item) => item.trim().replace(/^[*.]+/, '').toLowerCase()))]
    .filter(Boolean)
  if (extensions.length > 20 || extensions.some((item) => !EXTENSION.test(item))) {
    return { ok: false, message: 'Extensions can only contain letters, digits, dots and dashes.' }
  }
  const minBytes = Math.max(0, Math.floor(input.minBytes) || 0)
  const days = Math.max(0, Math.floor(input.olderThanDays) || 0)
  if (!extensions.length && !minBytes) {
    return { ok: false, message: 'Give at least one extension or a minimum size.' }
  }

  let path: string
  try {
    path = realpathSync(clean(input.path) ?? '/')
    if (!statSync(path).isDirectory()) throw new Error('not a folder')
  } catch {
    return { ok: false, message: 'That folder does not exist.' }
  }
  if (SKIP.some((dir) => within(path, dir))) {
    return { ok: false, message: 'That folder is managed by the system and is not searched.' }
  }

  const args = ['find', path]
  const skipped = SKIP.filter((dir) => within(dir, path))
  if (skipped.length) {
    args.push('(')
    skipped.forEach((dir, index) => args.push(...(index ? ['-o'] : []), '-path', dir))
    args.push(')', '-prune', '-o')
  }
  args.push('-type', 'f')
  if (extensions.length) {
    args.push('(')
    extensions.forEach((item, index) => args.push(...(index ? ['-o'] : []), '-iname', `*.${item}`))
    args.push(')')
  }
  if (minBytes) args.push('-size', `+${minBytes - 1}c`)
  if (days) args.push('-mtime', `+${days - 1}`)
  args.push('-printf', '%s\\t%T@\\t%p\\0')

  const what = extensions.length ? extensions.map((item) => `.${item}`).join(', ') : `files over ${formatBytes(minBytes)}`
  const job = startJob(
    { kind: 'search', title: `Searching ${what} in ${path}`, link: '/files', unit: 'files' },
    async (handle) => {
      handle.job.now = `Looking through ${path}`
      const proc = spawn(args, { timeout: 600_000 })
      const files: FoundFile[] = []
      let total = 0
      let rest = ''
      const decoder = new TextDecoder()
      const take = (record: string) => {
        const first = record.indexOf('\t')
        const second = record.indexOf('\t', first + 1)
        if (first < 0 || second < 0) return
        const size = Number(record.slice(0, first))
        const file = record.slice(second + 1)
        total += size
        files.push({
          path: file,
          size,
          modified: Math.round(Number(record.slice(first + 1, second)) * 1000),
          locked: isSystemPath(file),
        })
      }
      const reading = (async () => {
        for await (const chunk of proc.stdout) {
          const parts = (rest + decoder.decode(chunk, { stream: true })).split('\0')
          rest = parts.pop() ?? ''
          for (const part of parts) take(part)
          handle.job.done = files.length
          handle.job.now = `${files.length} found so far, ${formatBytes(total)}`
        }
        if (rest) take(rest)
      })()
      const [, , code] = await Promise.all([reading, new Response(proc.stderr).text(), proc.exited])
      handle.check()
      // find exits with 1 when a folder vanished or could not be read; the rest of the output is still good.
      if (code !== 0 && !files.length) {
        throw new Error(code === -1 ? 'The search could not start.' : 'Nothing could be read in that folder.')
      }
      files.sort((a, b) => b.size - a.size)
      const result: FileSearch = {
        path,
        extensions,
        count: files.length,
        total,
        truncated: files.length > MAX_RESULTS,
        files: files.slice(0, MAX_RESULTS),
      }
      return { message: `${files.length} ${files.length === 1 ? 'file' : 'files'} found, ${formatBytes(total)}.`, result }
    },
  )
  return { ok: true, job }
}

/** Starts the check of where each file is used. */
export function startUsageCheck(input: unknown[]): Job | null {
  const paths = input.slice(0, MAX_RESULTS).map(clean).filter((path): path is string => path !== null)
  if (!paths.length) return null
  return startJob(
    {
      kind: 'usage',
      title: `Checking where ${paths.length === 1 ? basename(paths[0]!) : `${paths.length} files`} ${paths.length === 1 ? 'is' : 'are'} used`,
      link: '/files',
      steps: USAGE_STEPS.map((title) => ({ title, state: 'waiting' as const, detail: null })),
    },
    async (handle) => {
      const result = await checkUsage(paths, handle)
      const unused = result.filter((item) => item.use === 'unused').length
      return { message: `${unused} of ${result.length} not used anywhere Balai can see.`, result }
    },
  )
}

const IMAGE_TYPES: Record<string, string> = {
  png: 'image/png', jpg: 'image/jpeg', jpeg: 'image/jpeg', gif: 'image/gif', webp: 'image/webp', avif: 'image/avif',
  svg: 'image/svg+xml', ico: 'image/x-icon', bmp: 'image/bmp',
}

/** An image file, for showing a small preview next to it. */
export function imagePreview(input: unknown): { file: string; type: string } | null {
  const path = clean(input)
  if (!path) return null
  const type = IMAGE_TYPES[path.slice(path.lastIndexOf('.') + 1).toLowerCase()]
  if (!type) return null
  try {
    const stat = statSync(path)
    if (!stat.isFile() || stat.size > 20 * 1024 ** 2) return null
  } catch {
    return null
  }
  return { file: path, type }
}

export function deleteFiles(input: unknown[]) {
  const failed: { path: string; message: string }[] = []
  const deleted: string[] = []
  let freed = 0

  for (const raw of input.slice(0, 5000)) {
    const path = clean(raw)
    if (!path) continue
    try {
      const stat = lstatSync(path)
      if (!stat.isFile() && !stat.isSymbolicLink()) throw new Error('Not a file.')
      if (isSystemPath(path)) throw new Error('System file, left in place.')
      unlinkSync(path)
      deleted.push(path)
      if (stat.isFile() && stat.nlink === 1) freed += stat.blocks * 512
    } catch (error) {
      const code = (error as NodeJS.ErrnoException).code
      const message =
        code === 'ENOENT' ? 'Already gone.'
        : code === 'EACCES' || code === 'EPERM' ? 'Permission denied.'
        : error instanceof Error ? error.message : 'Could not be deleted.'
      failed.push({ path, message })
    }
  }

  return { ok: failed.length === 0, deleted: deleted.length, freed, failed: failed.slice(0, 50) }
}

